use rust_decimal::Decimal;

use crate::candle::Candle;

pub fn true_range(current: &Candle, previous_close: Option<Decimal>) -> Decimal {
    match previous_close {
        None => current.range(),
        Some(close) => {
            let high_gap = (current.high - close).abs();
            let low_gap = (current.low - close).abs();
            current.range().max(high_gap).max(low_gap)
        }
    }
}

#[derive(Debug, Clone)]
pub struct Rma {
    length: usize,
    seed_sum: Decimal,
    seed_count: usize,
    value: Option<Decimal>,
}

impl Rma {
    pub fn new(length: usize) -> Self {
        Rma { length: length.max(1), seed_sum: Decimal::ZERO, seed_count: 0, value: None }
    }

    pub fn update(&mut self, input: Decimal) -> Option<Decimal> {
        if self.value.is_none() {
            self.seed_sum += input;
            self.seed_count += 1;
            if self.seed_count >= self.length {
                let seed = self.seed_sum / Decimal::from(self.length as u64);
                self.value = Some(seed);
            }
            return self.value;
        }
        let previous = self.value.unwrap_or(Decimal::ZERO);
        let alpha = Decimal::ONE / Decimal::from(self.length as u64);
        let next = previous + (input - previous) * alpha;
        self.value = Some(next);
        Some(next)
    }

    pub fn value(&self) -> Option<Decimal> {
        self.value
    }

    pub fn is_ready(&self) -> bool {
        self.value.is_some()
    }
}

#[derive(Debug, Clone, Default)]
pub struct CumulativeRange {
    total: Decimal,
    count: u64,
}

impl CumulativeRange {
    pub fn push(&mut self, input: Decimal) -> Option<Decimal> {
        self.total += input;
        let index = self.count;
        self.count += 1;
        if index == 0 {
            return None;
        }
        Some(self.total / Decimal::from(index))
    }

    pub fn total(&self) -> Decimal {
        self.total
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Leg {
    Bearish,
    Bullish,
}

impl Leg {
    pub fn code(self) -> i32 {
        match self {
            Leg::Bearish => 0,
            Leg::Bullish => 1,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LegUpdate {
    pub leg: Leg,
    pub started_new_leg: bool,
    pub started_bullish_leg: bool,
    pub started_bearish_leg: bool,
}

#[derive(Debug, Clone)]
pub struct LegTracker {
    size: usize,
    current: Leg,
}

impl LegTracker {
    pub fn new(size: usize) -> Self {
        LegTracker { size: size.max(1), current: Leg::Bearish }
    }

    pub fn size(&self) -> usize {
        self.size
    }

    pub fn current(&self) -> Leg {
        self.current
    }

    pub fn update(&mut self, bars: &[Candle]) -> LegUpdate {
        let index = bars.len().saturating_sub(1);
        let size = self.size;
        if bars.len() <= size {
            return LegUpdate {
                leg: self.current,
                started_new_leg: false,
                started_bullish_leg: false,
                started_bearish_leg: false,
            };
        }
        let window_start = index + 1 - size;
        let mut window_high = bars[window_start].high;
        let mut window_low = bars[window_start].low;
        for bar in &bars[window_start..=index] {
            if bar.high > window_high {
                window_high = bar.high;
            }
            if bar.low < window_low {
                window_low = bar.low;
            }
        }
        let candidate = &bars[index - size];
        let new_leg_high = candidate.high > window_high;
        let new_leg_low = candidate.low < window_low;

        let previous = self.current;
        if new_leg_high {
            self.current = Leg::Bearish;
        } else if new_leg_low {
            self.current = Leg::Bullish;
        }
        let started_bullish_leg = previous == Leg::Bearish && self.current == Leg::Bullish;
        let started_bearish_leg = previous == Leg::Bullish && self.current == Leg::Bearish;
        LegUpdate {
            leg: self.current,
            started_new_leg: started_bullish_leg || started_bearish_leg,
            started_bullish_leg,
            started_bearish_leg,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candle(high: i64, low: i64) -> Candle {
        Candle::new(0, Decimal::from(low), Decimal::from(high), Decimal::from(low), Decimal::from(low), Decimal::ZERO)
    }

    #[test]
    fn true_range_uses_previous_close_when_available() {
        let current = candle(120, 100);
        assert_eq!(true_range(&current, None), Decimal::from(20));
        assert_eq!(true_range(&current, Some(Decimal::from(80))), Decimal::from(40));
        assert_eq!(true_range(&current, Some(Decimal::from(115))), Decimal::from(20));
    }

    #[test]
    fn rma_seeds_with_simple_average_then_smooths() {
        let mut rma = Rma::new(4);
        assert_eq!(rma.update(Decimal::from(10)), None);
        assert_eq!(rma.update(Decimal::from(20)), None);
        assert_eq!(rma.update(Decimal::from(30)), None);
        assert_eq!(rma.update(Decimal::from(40)), Some(Decimal::from(25)));
        let next = rma.update(Decimal::from(40)).expect("nilai");
        assert_eq!(next, Decimal::from(25) + (Decimal::from(40) - Decimal::from(25)) / Decimal::from(4));
    }

    #[test]
    fn cumulative_range_divides_by_bar_index() {
        let mut range = CumulativeRange::default();
        assert_eq!(range.push(Decimal::from(10)), None);
        assert_eq!(range.push(Decimal::from(20)), Some(Decimal::from(30)));
        assert_eq!(range.push(Decimal::from(30)), Some(Decimal::from(30)));
    }

    #[test]
    fn leg_tracker_flips_between_legs_on_new_extremes() {
        let highs = [10_i64, 12, 14, 9, 8];
        let lows = [8_i64, 9, 10, 7, 6];
        let mut tracker = LegTracker::new(2);
        let mut history: Vec<Candle> = Vec::new();
        let mut results = Vec::new();
        for index in 0..highs.len() {
            history.push(candle(highs[index], lows[index]));
            results.push(tracker.update(&history));
        }
        assert!(!results[0].started_new_leg);
        assert!(!results[1].started_new_leg);
        assert!(results[2].started_bullish_leg);
        assert_eq!(results[2].leg, Leg::Bullish);
        assert!(!results[3].started_new_leg);
        assert!(results[4].started_bearish_leg);
        assert_eq!(results[4].leg, Leg::Bearish);
    }

    #[test]
    fn leg_tracker_requires_full_window() {
        let mut tracker = LegTracker::new(5);
        let mut history = Vec::new();
        for _ in 0..4 {
            history.push(candle(10, 5));
            let update = tracker.update(&history);
            assert!(!update.started_new_leg);
        }
    }
}
