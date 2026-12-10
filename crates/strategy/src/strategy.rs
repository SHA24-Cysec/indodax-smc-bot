use indodax_smc::{
    BarEvents, Bias, Candle, OrderBlock, PremiumDiscountZones, SmcEngine, SmcError, StructureEvent, ZoneKind,
};
use rust_decimal::Decimal;
use thiserror::Error;

use crate::config::{EntryMode, StrategyConfig};

#[derive(Debug, Error)]
pub enum StrategyError {
    #[error("konfigurasi strategi tidak valid: {0}")]
    InvalidConfig(String),
    #[error("kesalahan modul SMC: {0}")]
    Smc(#[from] SmcError),
}

#[derive(Debug, Clone, PartialEq)]
pub struct BiasUpdate {
    pub bias: Bias,
    pub ready: bool,
    pub bar_open_time: i64,
    pub bar_close_time: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BullishSetup {
    pub order_block: OrderBlock,
    pub entry_price: Decimal,
    pub stop_price: Decimal,
    pub take_profit: Decimal,
    pub risk_per_unit: Decimal,
    pub risk_reward: Decimal,
    pub signal_time: i64,
    pub created_index: usize,
    pub zone: Option<ZoneKind>,
    pub structure: StructureEvent,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ExitSignal {
    BearishChoch { time: i64, level: Decimal },
    OrderBlockMitigated { time: i64, price: Decimal },
}

impl ExitSignal {
    pub fn label(&self) -> String {
        match self {
            ExitSignal::BearishChoch { .. } => "CHoCH bearish 15m".to_string(),
            ExitSignal::OrderBlockMitigated { .. } => "Order block termitigasi".to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct EntryIntent {
    pub setup: BullishSetup,
    pub fill_price: Decimal,
    pub trigger_time: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum StrategyStatus {
    Warmup,
    BiasBearish,
    NoSetup,
    WaitingPullback,
    NearZone,
    ReadyToEnter,
    Cooldown,
}

impl StrategyStatus {
    pub fn label(&self) -> &'static str {
        match self {
            StrategyStatus::Warmup => "Pemanasan",
            StrategyStatus::BiasBearish => "Bias bearish",
            StrategyStatus::NoSetup => "Tanpa setup",
            StrategyStatus::WaitingPullback => "Menunggu pullback",
            StrategyStatus::NearZone => "Dekat zona OB",
            StrategyStatus::ReadyToEnter => "Siap masuk",
            StrategyStatus::Cooldown => "Jeda",
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct EntryUpdate {
    pub events: BarEvents,
    pub new_setup: Option<BullishSetup>,
    pub entry: Option<EntryIntent>,
    pub exits: Vec<ExitSignal>,
    pub bias: Bias,
    pub bias_ready: bool,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct StrategySnapshot {
    pub bias: Bias,
    pub bias_ready: bool,
    pub entry_bias: Bias,
    pub internal_bias: Bias,
    pub active_setup: Option<BullishSetup>,
    pub nearest_order_block: Option<OrderBlock>,
    pub last_price: Option<Decimal>,
    pub distance_percent: Option<Decimal>,
    pub zones: Option<PremiumDiscountZones>,
    pub last_structure: Option<StructureEvent>,
    pub status: Option<StrategyStatus>,
    pub bar_count_bias: usize,
    pub bar_count_entry: usize,
}

pub struct SmcStrategy {
    config: StrategyConfig,
    bias_engine: SmcEngine,
    entry_engine: SmcEngine,
    bias: Bias,
    bias_ready: bool,
    bias_open_time: i64,
    bias_close_time: i64,
    active_setup: Option<BullishSetup>,
    last_exit_index: Option<usize>,
    entry_index: usize,
}

impl SmcStrategy {
    pub fn new(config: StrategyConfig) -> Result<Self, StrategyError> {
        config.validate().map_err(StrategyError::InvalidConfig)?;
        let bias_engine = SmcEngine::new(config.smc_bias.clone())?;
        let entry_engine = SmcEngine::new(config.smc_entry.clone())?;
        Ok(SmcStrategy {
            config,
            bias_engine,
            entry_engine,
            bias: Bias::Neutral,
            bias_ready: false,
            bias_open_time: 0,
            bias_close_time: 0,
            active_setup: None,
            last_exit_index: None,
            entry_index: 0,
        })
    }

    pub fn config(&self) -> &StrategyConfig {
        &self.config
    }

    pub fn bias(&self) -> Bias {
        self.bias
    }

    pub fn bias_ready(&self) -> bool {
        self.bias_ready
    }

    pub fn active_setup(&self) -> Option<&BullishSetup> {
        self.active_setup.as_ref()
    }

    pub fn entry_engine(&self) -> &SmcEngine {
        &self.entry_engine
    }

    pub fn bias_engine(&self) -> &SmcEngine {
        &self.bias_engine
    }

    pub fn clear_setup(&mut self) {
        self.active_setup = None;
    }

    pub fn on_bias_candle(&mut self, candle: Candle) -> Result<BiasUpdate, StrategyError> {
        self.bias_engine.update(candle)?;
        let ready = self.bias_engine.is_warm();
        self.bias_ready = ready;
        if ready {
            self.bias = self.bias_engine.swing_bias();
        }
        self.bias_open_time = candle.open_time;
        self.bias_close_time = candle.open_time + self.config.bias_timeframe.seconds();
        Ok(BiasUpdate {
            bias: self.bias,
            ready,
            bar_open_time: self.bias_open_time,
            bar_close_time: self.bias_close_time,
        })
    }

    pub fn bias_eligible_for(&self, entry_open_time: i64) -> bool {
        self.bias_ready && self.bias_close_time <= entry_open_time
    }

    pub fn on_entry_candle(&mut self, candle: Candle) -> Result<EntryUpdate, StrategyError> {
        let events = self.entry_engine.update(candle)?;
        self.entry_index = events.index;
        let mut update = EntryUpdate {
            bias: self.bias,
            bias_ready: self.bias_eligible_for(candle.open_time),
            ..EntryUpdate::default()
        };

        for mitigated in &events.mitigated_swing_order_blocks {
            if let Some(setup) = &self.active_setup {
                if setup.order_block.key() == mitigated.order_block.key() {
                    update.exits.push(ExitSignal::OrderBlockMitigated { time: mitigated.time, price: mitigated.price });
                    self.active_setup = None;
                }
            }
        }

        let bearish_choch = events
            .swing_structures
            .iter()
            .find(|event| event.direction.is_bearish() && event.kind == indodax_smc::StructureKind::Choch)
            .cloned();
        if let Some(event) = &bearish_choch {
            if self.config.exit_on_bearish_choch {
                update.exits.push(ExitSignal::BearishChoch { time: event.break_time, level: event.level });
            }
            if self.active_setup.is_some() {
                self.active_setup = None;
                update.note = Some("setup dibatalkan oleh CHoCH bearish".to_string());
            }
        }

        let bullish_break = events.swing_structures.iter().find(|event| event.direction.is_bullish()).cloned();
        if let Some(structure) = bullish_break {
            if let Some(block) = events.new_swing_order_blocks.iter().find(|block| block.bias.is_bullish()) {
                if let Some(setup) = self.build_setup(block, &structure, &events) {
                    self.active_setup = Some(setup.clone());
                    update.new_setup = Some(setup);
                }
            }
        }

        self.expire_setup(&events, &mut update);
        self.maybe_trigger(&events, &mut update);
        update.events = events;
        Ok(update)
    }

    fn build_setup(&self, block: &OrderBlock, structure: &StructureEvent, events: &BarEvents) -> Option<BullishSetup> {
        if block.bottom <= Decimal::ZERO {
            return None;
        }
        let entry_price = match self.config.entry_mode {
            EntryMode::ObTop => block.top,
            EntryMode::ObMid => block.mid(),
            EntryMode::ObBottom => block.bottom,
        };
        let atr = events.atr.unwrap_or(Decimal::ZERO);
        let stop_price = block.bottom - atr * self.config.stop_buffer_atr;
        if stop_price <= Decimal::ZERO || entry_price <= stop_price {
            return None;
        }
        let risk_per_unit = entry_price - stop_price;
        let take_profit = entry_price + risk_per_unit * self.config.risk_reward;
        let zones = self.entry_engine.zones();
        let zone = zones.as_ref().map(|value| value.classify(entry_price));
        Some(BullishSetup {
            order_block: block.clone(),
            entry_price,
            stop_price,
            take_profit,
            risk_per_unit,
            risk_reward: self.config.risk_reward,
            signal_time: events.open_time,
            created_index: events.index,
            zone,
            structure: structure.clone(),
        })
    }

    fn expire_setup(&mut self, events: &BarEvents, update: &mut EntryUpdate) {
        let Some(setup) = self.active_setup.clone() else {
            return;
        };
        let age = events.index.saturating_sub(setup.created_index);
        if age > self.config.max_order_block_age_bars {
            self.active_setup = None;
            update.note = Some(format!("setup kedaluwarsa setelah {age} candle"));
            return;
        }
        if let Some(close) = Some(events.close) {
            if close <= setup.stop_price {
                self.active_setup = None;
                update.note = Some("harga sudah menembus level stop".to_string());
            }
        }
    }

    fn maybe_trigger(&mut self, events: &BarEvents, update: &mut EntryUpdate) {
        let Some(setup) = self.active_setup.clone() else {
            return;
        };
        if events.index <= setup.created_index {
            return;
        }
        if self.config.require_bullish_bias && !self.bias_eligible_for(events.open_time) {
            return;
        }
        if self.config.require_bullish_bias && !self.bias.is_bullish() {
            update.note = Some("bias 4h belum bullish".to_string());
            return;
        }
        if let Some(index) = self.last_exit_index {
            if events.index.saturating_sub(index) < self.config.cooldown_bars_after_exit {
                return;
            }
        }
        if self.config.require_discount_zone {
            let zones = self.entry_engine.zones();
            let in_discount =
                zones.map(|value| value.classify(setup.entry_price) == ZoneKind::Discount).unwrap_or(false);
            if !in_discount {
                update.note = Some("entri ditolak karena zona bukan discount".to_string());
                return;
            }
        }
        let candle_low = self.entry_engine.bars().last().map(|bar| bar.low).unwrap_or(Decimal::ZERO);
        if candle_low <= setup.stop_price {
            self.active_setup = None;
            update.note = Some("harga melewati stop sebelum limit terisi".to_string());
            return;
        }
        if candle_low <= setup.entry_price {
            update.entry = Some(EntryIntent {
                setup: setup.clone(),
                fill_price: setup.entry_price,
                trigger_time: events.open_time,
            });
            self.active_setup = None;
            self.last_exit_index = None;
        }
    }

    pub fn register_exit(&mut self, index: usize) {
        self.last_exit_index = Some(index);
    }

    pub fn snapshot(&self) -> StrategySnapshot {
        let entry_snapshot = self.entry_engine.snapshot();
        let last_price = self.entry_engine.bars().last().map(|bar| bar.close);
        let nearest = last_price.and_then(|price| entry_snapshot.nearest_bullish_order_block(price).cloned());
        let distance_percent = match (last_price, &nearest) {
            (Some(price), Some(block)) if price > Decimal::ZERO => {
                Some(block.distance_to(price) / price * Decimal::from(100))
            }
            _ => None,
        };
        let status = self.classify_status(last_price, &nearest);
        StrategySnapshot {
            bias: self.bias,
            bias_ready: self.bias_ready,
            entry_bias: entry_snapshot.swing_bias,
            internal_bias: entry_snapshot.internal_bias,
            active_setup: self.active_setup.clone(),
            nearest_order_block: nearest,
            last_price,
            distance_percent,
            zones: entry_snapshot.zones,
            last_structure: entry_snapshot.last_swing_break,
            status: Some(status),
            bar_count_bias: self.bias_engine.bar_count(),
            bar_count_entry: self.entry_engine.bar_count(),
        }
    }

    fn classify_status(&self, last_price: Option<Decimal>, nearest: &Option<OrderBlock>) -> StrategyStatus {
        if !self.entry_engine.is_warm() || !self.bias_ready {
            return StrategyStatus::Warmup;
        }
        if self.config.require_bullish_bias && !self.bias.is_bullish() {
            return StrategyStatus::BiasBearish;
        }
        if let Some(index) = self.last_exit_index {
            if self.entry_index.saturating_sub(index) < self.config.cooldown_bars_after_exit {
                return StrategyStatus::Cooldown;
            }
        }
        match (&self.active_setup, last_price, nearest) {
            (Some(setup), Some(price), _) => {
                if price <= setup.entry_price {
                    StrategyStatus::ReadyToEnter
                } else {
                    let threshold = setup.order_block.height();
                    if setup.order_block.distance_to(price) <= threshold {
                        StrategyStatus::NearZone
                    } else {
                        StrategyStatus::WaitingPullback
                    }
                }
            }
            (None, Some(price), Some(block)) => {
                if block.contains(price) {
                    StrategyStatus::NearZone
                } else {
                    StrategyStatus::NoSetup
                }
            }
            _ => StrategyStatus::NoSetup,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use indodax_smc::{OrderBlockFilter, OrderBlockMitigation, SmcConfig, Timeframe};

    fn small_smc() -> SmcConfig {
        SmcConfig {
            swing_length: 3,
            internal_length: 2,
            equal_length: 2,
            equal_threshold: Decimal::new(1, 1),
            atr_length: 3,
            order_block_filter: OrderBlockFilter::Atr,
            order_block_mitigation: OrderBlockMitigation::HighLow,
            confluence_filter: false,
            max_order_blocks: 20,
            detect_equal_highs_lows: false,
            history_limit: 5_000,
        }
    }

    fn test_config() -> StrategyConfig {
        StrategyConfig {
            bias_timeframe: Timeframe::H4,
            entry_timeframe: Timeframe::M15,
            smc_bias: small_smc(),
            smc_entry: small_smc(),
            ..StrategyConfig::default()
        }
    }

    fn bar(open_time: i64, open: i64, high: i64, low: i64, close: i64) -> Candle {
        Candle::new(
            open_time,
            Decimal::from(open),
            Decimal::from(high),
            Decimal::from(low),
            Decimal::from(close),
            Decimal::from(1),
        )
    }

    fn bullish_series(start: i64, step: i64) -> Vec<Candle> {
        let raw = [
            (100, 101, 99, 100),
            (100, 102, 100, 101),
            (101, 103, 101, 102),
            (102, 104, 102, 103),
            (103, 105, 103, 104),
            (104, 103, 101, 102),
            (102, 102, 100, 101),
            (101, 101, 99, 100),
            (100, 106, 100, 106),
        ];
        raw.iter()
            .enumerate()
            .map(|(index, values)| bar(start + index as i64 * step, values.0, values.1, values.2, values.3))
            .collect()
    }

    fn strategy_with_bullish_bias() -> SmcStrategy {
        let mut strategy = SmcStrategy::new(test_config()).expect("strategi");
        for candle in bullish_series(-144_000, 14_400) {
            strategy.on_bias_candle(candle).expect("bias");
        }
        assert!(strategy.bias_ready());
        assert_eq!(strategy.bias(), Bias::Bullish);
        strategy
    }

    #[test]
    fn bias_is_not_ready_before_warmup() {
        let mut strategy = SmcStrategy::new(test_config()).expect("strategi");
        let update = strategy.on_bias_candle(bar(0, 100, 101, 99, 100)).expect("bias");
        assert!(!update.ready);
        assert!(!strategy.bias_eligible_for(100));
    }

    #[test]
    fn setup_is_created_after_bullish_break() {
        let mut strategy = strategy_with_bullish_bias();
        let mut last = None;
        for candle in bullish_series(0, 900) {
            last = Some(strategy.on_entry_candle(candle).expect("entri"));
        }
        let update = last.expect("update");
        let setup = update.new_setup.expect("setup");
        assert_eq!(setup.order_block.bias, Bias::Bullish);
        assert_eq!(setup.entry_price, Decimal::from(100));
        assert!(setup.stop_price < setup.order_block.bottom);
        assert!(setup.take_profit > setup.entry_price);
        assert!(strategy.active_setup().is_some());
    }

    #[test]
    fn entry_triggers_when_price_returns_to_zone() {
        let mut strategy = strategy_with_bullish_bias();
        for candle in bullish_series(0, 900) {
            strategy.on_entry_candle(candle).expect("entri");
        }
        let trigger = strategy.on_entry_candle(bar(9 * 900, 106, 106, 100, 101)).expect("entri");
        let intent = trigger.entry.expect("entri terpicu");
        assert_eq!(intent.fill_price, Decimal::from(100));
        assert!(intent.setup.take_profit > intent.fill_price);
        assert!(strategy.active_setup().is_none());
    }

    #[test]
    fn bearish_choch_cancels_setup_and_emits_exit() {
        let mut strategy = strategy_with_bullish_bias();
        for candle in bullish_series(0, 900) {
            strategy.on_entry_candle(candle).expect("entri");
        }
        let update = strategy.on_entry_candle(bar(10 * 900, 106, 106, 97, 98)).expect("entri");
        assert!(update.exits.iter().any(|exit| matches!(exit, ExitSignal::OrderBlockMitigated { .. })));
        assert!(update.exits.iter().any(|exit| matches!(exit, ExitSignal::BearishChoch { .. })));
        assert!(strategy.active_setup().is_none());
    }

    #[test]
    fn entry_requires_bullish_bias() {
        let mut config = test_config();
        config.require_bullish_bias = true;
        let mut strategy = SmcStrategy::new(config).expect("strategi");
        for candle in bullish_series(0, 900) {
            strategy.on_entry_candle(candle).expect("entri");
        }
        let update = strategy.on_entry_candle(bar(9 * 900, 106, 106, 100, 101)).expect("entri");
        assert!(update.entry.is_none());
    }

    #[test]
    fn snapshot_reports_status_and_distance() {
        let mut strategy = strategy_with_bullish_bias();
        for candle in bullish_series(0, 900) {
            strategy.on_entry_candle(candle).expect("entri");
        }
        let snapshot = strategy.snapshot();
        assert_eq!(snapshot.bias, Bias::Bullish);
        assert!(snapshot.nearest_order_block.is_some());
        assert!(snapshot.distance_percent.is_some());
        assert!(snapshot.status.is_some());
    }

    #[test]
    fn invalid_config_is_rejected() {
        let mut config = test_config();
        config.risk_reward = Decimal::ZERO;
        assert!(SmcStrategy::new(config).is_err());
    }
}
