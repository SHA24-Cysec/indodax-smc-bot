use rust_decimal::Decimal;
use thiserror::Error;

use crate::candle::Candle;
use crate::config::{OrderBlockFilter, OrderBlockMitigation, SmcConfig};
use crate::indicators::{true_range, CumulativeRange, LegTracker, Rma};
use crate::types::{
    BarEvents, Bias, EqualLevel, MitigatedOrderBlock, OrderBlock, PremiumDiscountZones, SmcSnapshot, StructureEvent,
    StructureKind,
};

#[derive(Debug, Error, PartialEq, Eq)]
pub enum SmcError {
    #[error("waktu candle tidak menaik: {previous} lalu {incoming}")]
    NonMonotonicTime { previous: i64, incoming: i64 },
    #[error("konfigurasi SMC tidak valid: {0}")]
    InvalidConfig(String),
    #[error("riwayat melebihi batas yang dikonfigurasi ({0} candle)")]
    HistoryLimit(usize),
}

#[derive(Debug, Clone, Default)]
struct Pivot {
    current_level: Option<Decimal>,
    last_level: Option<Decimal>,
    crossed: bool,
    bar_time: i64,
    bar_index: usize,
}

#[derive(Debug, Clone, Copy, Default)]
struct PivotLevels {
    swing_high: Option<Decimal>,
    swing_low: Option<Decimal>,
    internal_high: Option<Decimal>,
    internal_low: Option<Decimal>,
}

#[derive(Debug, Clone)]
pub struct SmcEngine {
    config: SmcConfig,
    bars: Vec<Candle>,
    parsed_highs: Vec<Decimal>,
    parsed_lows: Vec<Decimal>,
    atr: Rma,
    cumulative_range: CumulativeRange,
    swing_leg: LegTracker,
    internal_leg: LegTracker,
    equal_leg: LegTracker,
    swing_high: Pivot,
    swing_low: Pivot,
    internal_high: Pivot,
    internal_low: Pivot,
    equal_high: Pivot,
    equal_low: Pivot,
    swing_bias: Bias,
    internal_bias: Bias,
    trailing_top: Option<Decimal>,
    trailing_bottom: Option<Decimal>,
    trailing_bar_time: i64,
    trailing_bar_index: usize,
    swing_order_blocks: Vec<OrderBlock>,
    internal_order_blocks: Vec<OrderBlock>,
    previous_levels: PivotLevels,
    last_swing_break: Option<StructureEvent>,
    last_atr: Option<Decimal>,
    last_high_volatility: bool,
}

impl SmcEngine {
    pub fn new(config: SmcConfig) -> Result<Self, SmcError> {
        config.validate().map_err(SmcError::InvalidConfig)?;
        Ok(SmcEngine {
            swing_leg: LegTracker::new(config.swing_length),
            internal_leg: LegTracker::new(config.internal_length),
            equal_leg: LegTracker::new(config.equal_length),
            atr: Rma::new(config.atr_length),
            config,
            bars: Vec::new(),
            parsed_highs: Vec::new(),
            parsed_lows: Vec::new(),
            cumulative_range: CumulativeRange::default(),
            swing_high: Pivot::default(),
            swing_low: Pivot::default(),
            internal_high: Pivot::default(),
            internal_low: Pivot::default(),
            equal_high: Pivot::default(),
            equal_low: Pivot::default(),
            swing_bias: Bias::Neutral,
            internal_bias: Bias::Neutral,
            trailing_top: None,
            trailing_bottom: None,
            trailing_bar_time: 0,
            trailing_bar_index: 0,
            swing_order_blocks: Vec::new(),
            internal_order_blocks: Vec::new(),
            previous_levels: PivotLevels::default(),
            last_swing_break: None,
            last_atr: None,
            last_high_volatility: false,
        })
    }

    pub fn config(&self) -> &SmcConfig {
        &self.config
    }

    pub fn bars(&self) -> &[Candle] {
        &self.bars
    }

    pub fn bar_count(&self) -> usize {
        self.bars.len()
    }

    pub fn swing_bias(&self) -> Bias {
        self.swing_bias
    }

    pub fn internal_bias(&self) -> Bias {
        self.internal_bias
    }

    pub fn atr(&self) -> Option<Decimal> {
        self.last_atr
    }

    pub fn last_bar_time(&self) -> Option<i64> {
        self.bars.last().map(|bar| bar.open_time)
    }

    pub fn warmup_bars(&self) -> usize {
        self.config.swing_length + self.config.atr_length
    }

    pub fn is_warm(&self) -> bool {
        self.bars.len() > self.warmup_bars()
    }

    pub fn swing_order_blocks(&self) -> &[OrderBlock] {
        &self.swing_order_blocks
    }

    pub fn internal_order_blocks(&self) -> &[OrderBlock] {
        &self.internal_order_blocks
    }

    pub fn feed(&mut self, candles: &[Candle]) -> Result<Vec<BarEvents>, SmcError> {
        let mut result = Vec::with_capacity(candles.len());
        for candle in candles {
            result.push(self.update(*candle)?);
        }
        Ok(result)
    }

    pub fn update(&mut self, candle: Candle) -> Result<BarEvents, SmcError> {
        if let Some(previous) = self.bars.last() {
            if candle.open_time <= previous.open_time {
                return Err(SmcError::NonMonotonicTime { previous: previous.open_time, incoming: candle.open_time });
            }
        }
        if self.bars.len() >= self.config.history_limit {
            return Err(SmcError::HistoryLimit(self.config.history_limit));
        }

        let previous_close = self.bars.last().map(|bar| bar.close);
        let range = true_range(&candle, previous_close);
        let atr_value = self.atr.update(range);
        let cumulative_value = self.cumulative_range.push(range);
        self.last_atr = atr_value;

        let volatility = match self.config.order_block_filter {
            OrderBlockFilter::Atr => atr_value,
            OrderBlockFilter::CumulativeMeanRange => cumulative_value,
        };
        let high_volatility = volatility.map(|value| candle.range() >= value * Decimal::from(2)).unwrap_or(false);
        self.last_high_volatility = high_volatility;
        let parsed_high = if high_volatility { candle.low } else { candle.high };
        let parsed_low = if high_volatility { candle.high } else { candle.low };

        self.bars.push(candle);
        self.parsed_highs.push(parsed_high);
        self.parsed_lows.push(parsed_low);
        let index = self.bars.len() - 1;

        let mut events = BarEvents {
            close: candle.close,
            open_time: candle.open_time,
            index,
            atr: atr_value,
            high_volatility_bar: high_volatility,
            ..BarEvents::default()
        };

        self.update_trailing(&candle);
        self.update_swing_pivots(index, &mut events);
        self.update_internal_pivots(index);
        if self.config.detect_equal_highs_lows {
            self.update_equal_pivots(index, atr_value, &mut events);
        }

        self.display_structure(true, index, &mut events);
        self.display_structure(false, index, &mut events);

        self.delete_order_blocks(true, index, &mut events);
        self.delete_order_blocks(false, index, &mut events);

        self.previous_levels = PivotLevels {
            swing_high: self.swing_high.current_level,
            swing_low: self.swing_low.current_level,
            internal_high: self.internal_high.current_level,
            internal_low: self.internal_low.current_level,
        };

        events.swing_bias = self.swing_bias;
        events.internal_bias = self.internal_bias;
        events.trailing_high = self.trailing_top;
        events.trailing_low = self.trailing_bottom;
        Ok(events)
    }

    fn update_trailing(&mut self, candle: &Candle) {
        if let Some(top) = self.trailing_top {
            if candle.high > top {
                self.trailing_top = Some(candle.high);
                self.trailing_bar_time = candle.open_time;
                self.trailing_bar_index = self.bars.len() - 1;
            }
        }
        if let Some(bottom) = self.trailing_bottom {
            if candle.low < bottom {
                self.trailing_bottom = Some(candle.low);
                self.trailing_bar_time = candle.open_time;
                self.trailing_bar_index = self.bars.len() - 1;
            }
        }
    }

    fn update_swing_pivots(&mut self, index: usize, events: &mut BarEvents) {
        let update = self.swing_leg.update(&self.bars);
        if !update.started_new_leg {
            return;
        }
        let size = self.config.swing_length;
        if update.started_bullish_leg {
            let swing = self.bars[index - size];
            self.swing_low.last_level = self.swing_low.current_level;
            self.swing_low.current_level = Some(swing.low);
            self.swing_low.crossed = false;
            self.swing_low.bar_time = swing.open_time;
            self.swing_low.bar_index = index - size;
            self.trailing_bottom = Some(swing.low);
            self.trailing_bar_time = swing.open_time;
            self.trailing_bar_index = index - size;
        } else {
            let swing = self.bars[index - size];
            self.swing_high.last_level = self.swing_high.current_level;
            self.swing_high.current_level = Some(swing.high);
            self.swing_high.crossed = false;
            self.swing_high.bar_time = swing.open_time;
            self.swing_high.bar_index = index - size;
            self.trailing_top = Some(swing.high);
            self.trailing_bar_time = swing.open_time;
            self.trailing_bar_index = index - size;
        }
        events.trailing_high = self.trailing_top;
        events.trailing_low = self.trailing_bottom;
    }

    fn update_internal_pivots(&mut self, index: usize) {
        let update = self.internal_leg.update(&self.bars);
        if !update.started_new_leg {
            return;
        }
        let size = self.config.internal_length;
        let swing = self.bars[index - size];
        if update.started_bullish_leg {
            self.internal_low.last_level = self.internal_low.current_level;
            self.internal_low.current_level = Some(swing.low);
            self.internal_low.crossed = false;
            self.internal_low.bar_time = swing.open_time;
            self.internal_low.bar_index = index - size;
        } else {
            self.internal_high.last_level = self.internal_high.current_level;
            self.internal_high.current_level = Some(swing.high);
            self.internal_high.crossed = false;
            self.internal_high.bar_time = swing.open_time;
            self.internal_high.bar_index = index - size;
        }
    }

    fn update_equal_pivots(&mut self, index: usize, atr: Option<Decimal>, events: &mut BarEvents) {
        let update = self.equal_leg.update(&self.bars);
        if !update.started_new_leg {
            return;
        }
        let size = self.config.equal_length;
        let swing = self.bars[index - size];
        let threshold = atr.map(|value| value * self.config.equal_threshold);
        if update.started_bullish_leg {
            if let (Some(threshold), Some(previous)) = (threshold, self.equal_low.current_level) {
                if (previous - swing.low).abs() < threshold {
                    events.equal_lows.push(EqualLevel {
                        level: swing.low,
                        previous_level: previous,
                        previous_time: self.equal_low.bar_time,
                        current_time: swing.open_time,
                        internal: false,
                        is_high: false,
                    });
                }
            }
            self.equal_low.last_level = self.equal_low.current_level;
            self.equal_low.current_level = Some(swing.low);
            self.equal_low.crossed = false;
            self.equal_low.bar_time = swing.open_time;
            self.equal_low.bar_index = index - size;
        } else {
            if let (Some(threshold), Some(previous)) = (threshold, self.equal_high.current_level) {
                if (previous - swing.high).abs() < threshold {
                    events.equal_highs.push(EqualLevel {
                        level: swing.high,
                        previous_level: previous,
                        previous_time: self.equal_high.bar_time,
                        current_time: swing.open_time,
                        internal: false,
                        is_high: true,
                    });
                }
            }
            self.equal_high.last_level = self.equal_high.current_level;
            self.equal_high.current_level = Some(swing.high);
            self.equal_high.crossed = false;
            self.equal_high.bar_time = swing.open_time;
            self.equal_high.bar_index = index - size;
        }
    }

    fn confluence_flags(&self, candle: &Candle) -> (bool, bool) {
        if !self.config.confluence_filter {
            return (true, true);
        }
        let upper = candle.high - candle.close.max(candle.open);
        let lower = candle.close.min(candle.open - candle.low);
        let bullish = upper > lower;
        let bearish = upper < lower;
        (bullish, bearish)
    }

    fn display_structure(&mut self, internal: bool, index: usize, events: &mut BarEvents) {
        if index == 0 {
            return;
        }
        let candle = self.bars[index];
        let previous_close = self.bars[index - 1].close;
        let (bullish_bar, bearish_bar) = self.confluence_flags(&candle);

        let high_pivot_level = if internal { self.internal_high.current_level } else { self.swing_high.current_level };
        let high_pivot_crossed = if internal { self.internal_high.crossed } else { self.swing_high.crossed };
        let high_previous_level =
            if internal { self.previous_levels.internal_high } else { self.previous_levels.swing_high };
        let high_pivot_bar_index = if internal { self.internal_high.bar_index } else { self.swing_high.bar_index };
        let high_pivot_bar_time = if internal { self.internal_high.bar_time } else { self.swing_high.bar_time };

        let extra_bullish = if internal {
            self.internal_high.current_level != self.swing_high.current_level && bullish_bar
        } else {
            true
        };

        if let (Some(level), Some(previous_level)) = (high_pivot_level, high_previous_level) {
            if candle.close > level && previous_close <= previous_level && !high_pivot_crossed && extra_bullish {
                let kind = if self.current_bias(internal) == Bias::Bearish {
                    StructureKind::Choch
                } else {
                    StructureKind::Bos
                };
                let event = StructureEvent {
                    kind,
                    direction: Bias::Bullish,
                    level,
                    pivot_time: high_pivot_bar_time,
                    pivot_index: high_pivot_bar_index,
                    break_time: candle.open_time,
                    break_index: index,
                    internal,
                };
                self.set_bias(internal, Bias::Bullish);
                if internal {
                    self.internal_high.crossed = true;
                    events.internal_structures.push(event.clone());
                } else {
                    self.swing_high.crossed = true;
                    self.last_swing_break = Some(event.clone());
                    events.swing_structures.push(event.clone());
                }
                self.store_order_block(high_pivot_bar_index, internal, Bias::Bullish, index, &candle, events);
            }
        }

        let low_pivot_level = if internal { self.internal_low.current_level } else { self.swing_low.current_level };
        let low_pivot_crossed = if internal { self.internal_low.crossed } else { self.swing_low.crossed };
        let low_previous_level =
            if internal { self.previous_levels.internal_low } else { self.previous_levels.swing_low };
        let low_pivot_bar_index = if internal { self.internal_low.bar_index } else { self.swing_low.bar_index };
        let low_pivot_bar_time = if internal { self.internal_low.bar_time } else { self.swing_low.bar_time };

        let extra_bearish = if internal {
            self.internal_low.current_level != self.swing_low.current_level && bearish_bar
        } else {
            true
        };

        if let (Some(level), Some(previous_level)) = (low_pivot_level, low_previous_level) {
            if candle.close < level && previous_close >= previous_level && !low_pivot_crossed && extra_bearish {
                let kind = if self.current_bias(internal) == Bias::Bullish {
                    StructureKind::Choch
                } else {
                    StructureKind::Bos
                };
                let event = StructureEvent {
                    kind,
                    direction: Bias::Bearish,
                    level,
                    pivot_time: low_pivot_bar_time,
                    pivot_index: low_pivot_bar_index,
                    break_time: candle.open_time,
                    break_index: index,
                    internal,
                };
                self.set_bias(internal, Bias::Bearish);
                if internal {
                    self.internal_low.crossed = true;
                    events.internal_structures.push(event);
                } else {
                    self.swing_low.crossed = true;
                    self.last_swing_break = Some(event.clone());
                    events.swing_structures.push(event);
                }
                self.store_order_block(low_pivot_bar_index, internal, Bias::Bearish, index, &candle, events);
            }
        }
    }

    fn current_bias(&self, internal: bool) -> Bias {
        if internal {
            self.internal_bias
        } else {
            self.swing_bias
        }
    }

    fn set_bias(&mut self, internal: bool, bias: Bias) {
        if internal {
            self.internal_bias = bias;
        } else {
            self.swing_bias = bias;
        }
    }

    fn store_order_block(
        &mut self,
        pivot_index: usize,
        internal: bool,
        bias: Bias,
        index: usize,
        candle: &Candle,
        events: &mut BarEvents,
    ) {
        if pivot_index >= index {
            return;
        }
        let source = if bias.is_bearish() { &self.parsed_highs } else { &self.parsed_lows };
        if index > source.len() {
            return;
        }
        let window = &source[pivot_index..index];
        if window.is_empty() {
            return;
        }
        let mut offset = 0_usize;
        let mut extreme = window[0];
        for (position, value) in window.iter().enumerate() {
            let better = if bias.is_bearish() { *value > extreme } else { *value < extreme };
            if better {
                extreme = *value;
                offset = position;
            }
        }
        let parsed_index = pivot_index + offset;
        let raw_high = self.parsed_highs[parsed_index];
        let raw_low = self.parsed_lows[parsed_index];
        let block = OrderBlock {
            raw_high,
            raw_low,
            top: raw_high.max(raw_low),
            bottom: raw_high.min(raw_low),
            bar_time: self.bars[parsed_index].open_time,
            bar_index: parsed_index,
            bias,
            internal,
            confirmed_time: candle.open_time,
        };
        let list = if internal { &mut self.internal_order_blocks } else { &mut self.swing_order_blocks };
        if list.len() >= self.config.max_order_blocks {
            list.pop();
        }
        list.insert(0, block.clone());
        if internal {
            events.new_internal_order_blocks.push(block);
        } else {
            events.new_swing_order_blocks.push(block);
        }
    }

    fn delete_order_blocks(&mut self, internal: bool, index: usize, events: &mut BarEvents) {
        let candle = self.bars[index];
        let by_close = matches!(self.config.order_block_mitigation, OrderBlockMitigation::Close);
        let (bearish_source, bullish_source) =
            if by_close { (candle.close, candle.close) } else { (candle.high, candle.low) };
        let list = if internal { &mut self.internal_order_blocks } else { &mut self.swing_order_blocks };
        let mut removed: Vec<MitigatedOrderBlock> = Vec::new();
        list.retain(|block| {
            let violated =
                if block.bias.is_bearish() { bearish_source > block.raw_high } else { bullish_source < block.raw_low };
            if violated {
                removed.push(MitigatedOrderBlock {
                    order_block: block.clone(),
                    price: if block.bias.is_bearish() { bearish_source } else { bullish_source },
                    time: candle.open_time,
                    by_close,
                });
            }
            !violated
        });
        if internal {
            events.mitigated_internal_order_blocks.extend(removed);
        } else {
            events.mitigated_swing_order_blocks.extend(removed);
        }
    }

    pub fn zones(&self) -> Option<PremiumDiscountZones> {
        let top = self.trailing_top?;
        let bottom = self.trailing_bottom?;
        if top <= bottom {
            return None;
        }
        Some(PremiumDiscountZones {
            top,
            bottom,
            premium_bottom: top * Decimal::new(95, 2) + bottom * Decimal::new(5, 2),
            equilibrium_top: top * Decimal::new(525, 3) + bottom * Decimal::new(475, 3),
            equilibrium_bottom: bottom * Decimal::new(525, 3) + top * Decimal::new(475, 3),
            discount_top: bottom * Decimal::new(95, 2) + top * Decimal::new(5, 2),
        })
    }

    pub fn snapshot(&self) -> SmcSnapshot {
        SmcSnapshot {
            bar_time: self.bars.last().map(|bar| bar.open_time).unwrap_or(0),
            close: self.bars.last().map(|bar| bar.close).unwrap_or(Decimal::ZERO),
            swing_bias: self.swing_bias,
            internal_bias: self.internal_bias,
            trailing_high: self.trailing_top,
            trailing_low: self.trailing_bottom,
            atr: self.last_atr,
            zones: self.zones(),
            swing_order_blocks: self.swing_order_blocks.clone(),
            internal_order_blocks: self.internal_order_blocks.clone(),
            last_swing_break: self.last_swing_break.clone(),
            high_volatility_bar: self.last_high_volatility,
        }
    }

    pub fn active_bullish_swing_order_blocks(&self) -> Vec<&OrderBlock> {
        self.swing_order_blocks.iter().filter(|block| block.bias.is_bullish()).collect()
    }
}
