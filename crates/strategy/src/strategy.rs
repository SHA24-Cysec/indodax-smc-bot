use indodax_smc::{
    BarEvents, Bias, Candle, OrderBlock, PremiumDiscountZones, SmcEngine, SmcError, StructureEvent, Timeframe, ZoneKind,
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
    OrderBlockMitigated { time: i64, price: Decimal, key: String },
}

impl ExitSignal {
    pub fn label(&self, timeframe: Timeframe) -> String {
        match self {
            ExitSignal::BearishChoch { .. } => format!("CHoCH bearish {}", timeframe.label()),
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
    pub internal_bias: Bias,
    pub active_setup: Option<BullishSetup>,
    pub nearest_order_block: Option<OrderBlock>,
    pub last_price: Option<Decimal>,
    pub distance_percent: Option<Decimal>,
    pub zones: Option<PremiumDiscountZones>,
    pub last_structure: Option<StructureEvent>,
    pub status: Option<StrategyStatus>,
    pub bar_count: usize,
}

pub struct SmcStrategy {
    config: StrategyConfig,
    engine: SmcEngine,
    active_setup: Option<BullishSetup>,
    position_block_key: Option<String>,
    last_exit_index: Option<usize>,
    entry_index: usize,
}

impl SmcStrategy {
    pub fn new(config: StrategyConfig) -> Result<Self, StrategyError> {
        config.validate().map_err(StrategyError::InvalidConfig)?;
        let engine = SmcEngine::new(config.smc.clone())?;
        Ok(SmcStrategy {
            config,
            engine,
            active_setup: None,
            position_block_key: None,
            last_exit_index: None,
            entry_index: 0,
        })
    }

    pub fn config(&self) -> &StrategyConfig {
        &self.config
    }

    pub fn bias(&self) -> Bias {
        self.engine.swing_bias()
    }

    pub fn bias_ready(&self) -> bool {
        self.engine.is_warm()
    }

    pub fn active_setup(&self) -> Option<&BullishSetup> {
        self.active_setup.as_ref()
    }

    pub fn position_block_key(&self) -> Option<&str> {
        self.position_block_key.as_deref()
    }

    pub fn engine(&self) -> &SmcEngine {
        &self.engine
    }

    pub fn bar_count(&self) -> usize {
        self.engine.bar_count()
    }

    pub fn clear_setup(&mut self) {
        self.active_setup = None;
    }

    pub fn on_entry_candle(&mut self, candle: Candle) -> Result<EntryUpdate, StrategyError> {
        let events = self.engine.update(candle)?;
        self.entry_index = events.index;
        let mut update =
            EntryUpdate { bias: events.swing_bias, bias_ready: self.engine.is_warm(), ..EntryUpdate::default() };

        let bearish_swing_break = events.swing_structures.iter().find(|event| event.direction.is_bearish()).cloned();
        if let Some(event) = &bearish_swing_break {
            if self.active_setup.is_some() {
                self.active_setup = None;
                update.note = Some("setup dibatalkan oleh break swing bearish".to_string());
            }
            if event.kind == indodax_smc::StructureKind::Choch && self.config.exit_on_bearish_choch {
                update.exits.push(ExitSignal::BearishChoch { time: event.break_time, level: event.level });
            }
        }

        let bearish_internal_choch = events
            .internal_structures
            .iter()
            .find(|event| event.direction.is_bearish() && event.kind == indodax_smc::StructureKind::Choch)
            .cloned();
        if bearish_internal_choch.is_some() && self.active_setup.is_some() {
            self.active_setup = None;
            update.note = Some("setup dibatalkan oleh CHoCH internal bearish".to_string());
        }

        for mitigated in &events.mitigated_internal_order_blocks {
            let key = mitigated.order_block.key();
            if self.active_setup.as_ref().map(|setup| setup.order_block.key()).as_deref() == Some(key.as_str()) {
                self.active_setup = None;
                update.note = Some("setup dibatalkan oleh mitigasi order block".to_string());
            }
            if self.position_block_key.as_deref() == Some(key.as_str())
                && self.config.exit_on_order_block_mitigation
            {
                self.position_block_key = None;
                update.exits.push(ExitSignal::OrderBlockMitigated {
                    time: mitigated.time,
                    price: mitigated.price,
                    key,
                });
            }
        }

        let bullish_internal_break =
            events.internal_structures.iter().find(|event| event.direction.is_bullish()).cloned();
        if let Some(structure) = bullish_internal_break {
            if events.swing_bias.is_bullish() {
                if let Some(block) = events.new_internal_order_blocks.iter().find(|block| block.bias.is_bullish()) {
                    if let Some(setup) = self.build_setup(block, &structure, &events) {
                        self.active_setup = Some(setup.clone());
                        update.new_setup = Some(setup);
                    }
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
        let zones = self.engine.zones();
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
        if events.close <= setup.stop_price {
            self.active_setup = None;
            update.note = Some("harga sudah menembus level stop".to_string());
        }
    }

    fn maybe_trigger(&mut self, events: &BarEvents, update: &mut EntryUpdate) {
        let Some(setup) = self.active_setup.clone() else {
            return;
        };
        if events.index <= setup.created_index {
            return;
        }
        if self.config.require_bullish_swing && !events.swing_bias.is_bullish() {
            update.note = Some(format!("tren swing {} belum bullish", self.config.timeframe.label()));
            return;
        }
        if let Some(index) = self.last_exit_index {
            if events.index.saturating_sub(index) < self.config.cooldown_bars_after_exit {
                return;
            }
        }
        if self.config.require_discount_zone {
            let zones = self.engine.zones();
            let in_discount =
                zones.map(|value| value.classify(setup.entry_price) == ZoneKind::Discount).unwrap_or(false);
            if !in_discount {
                update.note = Some("entri ditolak karena zona bukan discount".to_string());
                return;
            }
        }
        let candle_low = self.engine.bars().last().map(|bar| bar.low).unwrap_or(Decimal::ZERO);
        if candle_low <= setup.stop_price {
            self.active_setup = None;
            update.note = Some("harga melewati stop sebelum limit terisi".to_string());
            return;
        }
        if candle_low <= setup.entry_price {
            self.position_block_key = Some(setup.order_block.key());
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
        self.position_block_key = None;
    }

    pub fn snapshot(&self) -> StrategySnapshot {
        let engine_snapshot = self.engine.snapshot();
        let last_price = self.engine.bars().last().map(|bar| bar.close);
        let nearest = last_price.and_then(|price| engine_snapshot.nearest_bullish_order_block(price).cloned());
        let distance_percent = match (last_price, &nearest) {
            (Some(price), Some(block)) if price > Decimal::ZERO => {
                Some(block.distance_to(price) / price * Decimal::from(100))
            }
            _ => None,
        };
        let status = self.classify_status(last_price, &nearest);
        StrategySnapshot {
            bias: engine_snapshot.swing_bias,
            bias_ready: self.engine.is_warm(),
            internal_bias: engine_snapshot.internal_bias,
            active_setup: self.active_setup.clone(),
            nearest_order_block: nearest,
            last_price,
            distance_percent,
            zones: engine_snapshot.zones,
            last_structure: engine_snapshot.last_swing_break,
            status: Some(status),
            bar_count: self.engine.bar_count(),
        }
    }

    fn classify_status(&self, last_price: Option<Decimal>, nearest: &Option<OrderBlock>) -> StrategyStatus {
        if !self.engine.is_warm() {
            return StrategyStatus::Warmup;
        }
        if self.config.require_bullish_swing && !self.bias().is_bullish() {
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
        StrategyConfig { timeframe: Timeframe::M15, smc: small_smc(), ..StrategyConfig::default() }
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

    fn series(raw: &[(i64, i64, i64, i64)], start: i64, step: i64) -> Vec<Candle> {
        raw.iter()
            .enumerate()
            .map(|(index, values)| bar(start + index as i64 * step, values.0, values.1, values.2, values.3))
            .collect()
    }

    fn core_raw() -> Vec<(i64, i64, i64, i64)> {
        vec![
            (100, 101, 99, 100),
            (100, 102, 100, 101),
            (101, 103, 101, 102),
            (102, 104, 102, 103),
            (103, 105, 103, 104),
            (104, 103, 101, 102),
            (102, 102, 100, 101),
            (101, 101, 99, 100),
            (100, 106, 100, 106),
            (105, 105, 100, 101),
            (101, 106, 98, 105),
            (105, 107, 102, 106),
            (106, 108, 105, 107),
            (107, 107, 104, 105),
            (105, 106, 103, 104),
            (105, 111, 105, 109),
        ]
    }

    fn core_series() -> Vec<Candle> {
        series(&core_raw(), 1_700_000_000, 900)
    }

    fn setup_time() -> i64 {
        1_700_000_000 + 14 * 900
    }

    fn setup_key() -> String {
        format!("Bullish-{}-14", setup_time())
    }

    fn feed(strategy: &mut SmcStrategy, candles: &[Candle]) -> Vec<EntryUpdate> {
        candles.iter().map(|candle| strategy.on_entry_candle(*candle).expect("candle")).collect()
    }

    fn strategy_with_setup() -> (SmcStrategy, Vec<EntryUpdate>) {
        let mut strategy = SmcStrategy::new(test_config()).expect("strategi");
        let updates = feed(&mut strategy, &core_series());
        (strategy, updates)
    }

    #[test]
    fn setup_is_created_from_internal_order_block_when_swing_bullish() {
        let (strategy, updates) = strategy_with_setup();
        let setup_update = &updates[15];
        let setup = setup_update.new_setup.as_ref().expect("setup pada candle ke-15");
        assert!(setup.order_block.internal);
        assert!(setup.structure.internal);
        assert_eq!(setup.structure.kind, indodax_smc::StructureKind::Bos);
        assert_eq!(setup.structure.direction, Bias::Bullish);
        assert_eq!(setup.order_block.key(), setup_key());
        assert_eq!(setup.order_block.bottom, Decimal::from(103));
        assert_eq!(setup.order_block.top, Decimal::from(106));
        assert_eq!(setup.entry_price, Decimal::from(1045) / Decimal::from(10));
        assert!(setup.stop_price < setup.order_block.bottom);
        assert_eq!(strategy.bias(), Bias::Bullish);
    }

    #[test]
    fn entry_is_triggered_when_low_touches_entry() {
        let (mut strategy, _) = strategy_with_setup();
        let update =
            strategy.on_entry_candle(bar(1_700_000_000 + 16 * 900, 107, 108, 104, 105)).expect("candle");
        let intent = update.entry.as_ref().expect("entry");
        assert_eq!(intent.fill_price, Decimal::from(1045) / Decimal::from(10));
        assert!(strategy.active_setup().is_none());
        assert_eq!(strategy.position_block_key(), Some(setup_key().as_str()));
    }

    #[test]
    fn neutral_swing_produces_no_setup_and_no_entry() {
        let raw = core_raw();
        let mut neutral_raw = raw.clone();
        neutral_raw[7] = (101, 105, 99, 100);
        let mut strategy = SmcStrategy::new(test_config()).expect("strategi");
        let updates = feed(&mut strategy, &series(&neutral_raw, 1_700_000_000, 900));
        assert!(updates.iter().all(|update| update.new_setup.is_none()));
        assert!(updates.iter().all(|update| update.entry.is_none()));
        assert_eq!(strategy.bias(), Bias::Neutral);
    }

    #[test]
    fn bearish_swing_produces_no_setup_and_no_entry() {
        let raw = core_raw();
        let mut bearish = SmcStrategy::new(test_config()).expect("strategi");
        let mirrored: Vec<(i64, i64, i64, i64)> =
            raw.iter().map(|values| (200 - values.0, 200 - values.2, 200 - values.1, 200 - values.3)).collect();
        let mut updates = feed(&mut bearish, &series(&mirrored, 1_700_000_000, 900));
        updates.push(bearish.on_entry_candle(bar(1_700_000_000 + 16 * 900, 93, 94, 91, 92)).expect("candle"));
        for (index, update) in updates.iter().enumerate() {
            if update.new_setup.is_some() || !update.events.internal_structures.is_empty() {
                println!(
                    "bearish bar {index}: swing={:?} structs={:?}/{:?} setup={:?}",
                    update.events.swing_bias,
                    update
                        .events
                        .swing_structures
                        .iter()
                        .map(|event| (event.kind, event.direction, event.level))
                        .collect::<Vec<_>>(),
                    update
                        .events
                        .internal_structures
                        .iter()
                        .map(|event| (event.kind, event.direction, event.level))
                        .collect::<Vec<_>>(),
                    update.new_setup.as_ref().map(|setup| (setup.entry_price, setup.order_block.key())),
                );
            }
        }
        assert!(updates.iter().all(|update| update.new_setup.is_none()));
        assert!(updates.iter().all(|update| update.entry.is_none()));
        assert_eq!(bearish.bias(), Bias::Bearish);
    }

    #[test]
    fn swing_bearish_break_cancels_setup_and_emits_choch_exit() {
        let (mut strategy, _) = strategy_with_setup();
        let cancel_bar = bar(1_700_000_000 + 16 * 900, 100, 101, 96, 97);
        let update = strategy.on_entry_candle(cancel_bar).expect("candle");
        assert!(strategy.active_setup().is_none());
        assert_eq!(update.note.as_deref(), Some("setup dibatalkan oleh break swing bearish"));
        assert!(update.exits.iter().any(|exit| matches!(exit, ExitSignal::BearishChoch { .. })));
    }

    #[test]
    fn internal_bearish_choch_cancels_setup() {
        let (mut strategy, _) = strategy_with_setup();
        let cancel_bar = bar(1_700_000_000 + 16 * 900, 100, 101, 97, 98);
        let update = strategy.on_entry_candle(cancel_bar).expect("candle");
        assert!(update
            .events
            .internal_structures
            .iter()
            .any(|event| { event.direction.is_bearish() && event.kind == indodax_smc::StructureKind::Choch }));
        assert!(strategy.active_setup().is_none());
        assert_eq!(update.note.as_deref(), Some("setup dibatalkan oleh CHoCH internal bearish"));
    }

    #[test]
    fn mitigated_internal_order_block_cancels_setup_without_position_exit() {
        let (mut strategy, _) = strategy_with_setup();
        let cancel_bar = bar(1_700_000_000 + 17 * 900, 104, 105, 102, 103);
        let update = strategy.on_entry_candle(cancel_bar).expect("candle");
        assert!(strategy.active_setup().is_none());
        assert_eq!(update.note.as_deref(), Some("setup dibatalkan oleh mitigasi order block"));
        assert!(update.exits.is_empty());
    }

    #[test]
    fn expired_setup_is_cancelled() {
        let mut config = test_config();
        config.max_order_block_age_bars = 0;
        let mut strategy = SmcStrategy::new(config).expect("strategi");
        feed(&mut strategy, &core_series());
        assert!(strategy.active_setup().is_some());
        let update = strategy.on_entry_candle(bar(1_700_000_000 + 16 * 900, 106, 107, 105, 106)).expect("candle");
        assert!(strategy.active_setup().is_none());
        assert_eq!(update.note.as_deref(), Some("setup kedaluwarsa setelah 1 candle"));
    }

    #[test]
    fn close_at_or_below_stop_cancels_setup() {
        let mut config = test_config();
        config.stop_buffer_atr = Decimal::ZERO;
        let mut strategy = SmcStrategy::new(config).expect("strategi");
        feed(&mut strategy, &core_series());
        let setup = strategy.active_setup().expect("setup");
        assert_eq!(setup.stop_price, Decimal::from(103));
        let update = strategy.on_entry_candle(bar(1_700_000_000 + 16 * 900, 104, 104, 103, 103)).expect("candle");
        assert!(strategy.active_setup().is_none());
        assert_eq!(update.note.as_deref(), Some("harga sudah menembus level stop"));
        assert!(update.exits.is_empty());
    }

    #[test]
    fn position_order_block_mitigation_emits_exit_signal_after_entry() {
        let (mut strategy, _) = strategy_with_setup();
        strategy.on_entry_candle(bar(1_700_000_000 + 16 * 900, 107, 108, 104, 105)).expect("entri");
        assert_eq!(strategy.position_block_key(), Some(setup_key().as_str()));
        let update = strategy.on_entry_candle(bar(1_700_000_000 + 17 * 900, 104, 105, 102, 103)).expect("candle");
        let signal = update
            .exits
            .iter()
            .find_map(|exit| match exit {
                ExitSignal::OrderBlockMitigated { key, price, time } => Some((key.clone(), *price, *time)),
                _ => None,
            })
            .expect("sinyal mitigasi posisi");
        assert_eq!(signal.0, setup_key());
        assert_eq!(strategy.position_block_key(), None);
    }

    #[test]
    fn mitigation_of_other_setup_block_does_not_emit_position_exit() {
        let (mut strategy, _) = strategy_with_setup();
        strategy.on_entry_candle(bar(1_700_000_000 + 16 * 900, 107, 108, 104, 105)).expect("entri");
        assert!(strategy.position_block_key().is_some());
        let updates = vec![
            strategy.on_entry_candle(bar(1_700_000_000 + 17 * 900, 105, 106, 104, 105)).expect("candle"),
            strategy.on_entry_candle(bar(1_700_000_000 + 18 * 900, 105, 112, 104, 105)).expect("candle"),
            strategy.on_entry_candle(bar(1_700_000_000 + 19 * 900, 105, 114, 104, 112)).expect("candle"),
        ];
        let new_setup = updates.last().expect("update").new_setup.as_ref().expect("setup baru");
        assert_ne!(new_setup.order_block.key(), setup_key());
        assert_eq!(new_setup.order_block.top, Decimal::from(108));
        assert_eq!(new_setup.order_block.bottom, Decimal::from(104));
        let final_update = strategy.on_entry_candle(bar(1_700_000_000 + 20 * 900, 104, 105, 103, 104)).expect("candle");
        assert!(strategy.active_setup().is_none());
        assert_eq!(final_update.note.as_deref(), Some("setup dibatalkan oleh mitigasi order block"));
        assert!(final_update.exits.is_empty());
        assert_eq!(strategy.position_block_key(), Some(setup_key().as_str()));
    }

    #[test]
    fn swing_bearish_choch_emits_exit_signal() {
        let (mut strategy, _) = strategy_with_setup();
        strategy.on_entry_candle(bar(1_700_000_000 + 16 * 900, 107, 108, 104, 105)).expect("entri");
        let update = strategy.on_entry_candle(bar(1_700_000_000 + 17 * 900, 100, 101, 96, 97)).expect("candle");
        assert!(update.exits.iter().any(|exit| matches!(exit, ExitSignal::BearishChoch { .. })));
    }

    #[test]
    fn entry_requires_bullish_swing_even_with_setup() {
        let mut config = test_config();
        config.require_bullish_swing = true;
        let mut strategy = SmcStrategy::new(config).expect("strategi");
        let mut raw = core_raw();
        raw[7] = (101, 105, 99, 100);
        let updates = feed(&mut strategy, &series(&raw, 1_700_000_000, 900));
        assert!(updates.iter().all(|update| update.entry.is_none()));
    }

    #[test]
    fn snapshot_reports_status_and_distance() {
        let mut strategy = SmcStrategy::new(test_config()).expect("strategi");
        for (index, raw) in core_raw().iter().take(10).enumerate() {
            strategy
                .on_entry_candle(bar(1_700_000_000 + index as i64 * 900, raw.0, raw.1, raw.2, raw.3))
                .expect("candle");
        }
        let snapshot = strategy.snapshot();
        assert_eq!(snapshot.bias, Bias::Bullish);
        assert_eq!(snapshot.bar_count, 10);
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
