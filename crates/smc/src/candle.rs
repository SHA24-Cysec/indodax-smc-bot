use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Candle {
    pub open_time: i64,
    pub open: Decimal,
    pub high: Decimal,
    pub low: Decimal,
    pub close: Decimal,
    pub volume: Decimal,
}

impl Candle {
    pub fn new(open_time: i64, open: Decimal, high: Decimal, low: Decimal, close: Decimal, volume: Decimal) -> Self {
        Candle { open_time, open, high, low, close, volume }
    }

    pub fn range(&self) -> Decimal {
        self.high - self.low
    }

    pub fn body(&self) -> Decimal {
        (self.close - self.open).abs()
    }

    pub fn upper_wick(&self) -> Decimal {
        self.high - self.open.max(self.close)
    }

    pub fn lower_wick(&self) -> Decimal {
        self.open.min(self.close) - self.low
    }

    pub fn is_bullish(&self) -> bool {
        self.close >= self.open
    }

    pub fn close_time(&self, timeframe_seconds: i64) -> i64 {
        self.open_time + timeframe_seconds
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Timeframe {
    M1,
    M15,
    M30,
    H1,
    H4,
    D1,
    D3,
    W1,
}

impl Timeframe {
    pub fn seconds(self) -> i64 {
        match self {
            Timeframe::M1 => 60,
            Timeframe::M15 => 900,
            Timeframe::M30 => 1_800,
            Timeframe::H1 => 3_600,
            Timeframe::H4 => 14_400,
            Timeframe::D1 => 86_400,
            Timeframe::D3 => 259_200,
            Timeframe::W1 => 604_800,
        }
    }

    pub fn api_value(self) -> &'static str {
        match self {
            Timeframe::M1 => "1",
            Timeframe::M15 => "15",
            Timeframe::M30 => "30",
            Timeframe::H1 => "60",
            Timeframe::H4 => "240",
            Timeframe::D1 => "1D",
            Timeframe::D3 => "3D",
            Timeframe::W1 => "1W",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Timeframe::M1 => "1m",
            Timeframe::M15 => "15m",
            Timeframe::M30 => "30m",
            Timeframe::H1 => "1h",
            Timeframe::H4 => "4h",
            Timeframe::D1 => "1D",
            Timeframe::D3 => "3D",
            Timeframe::W1 => "1W",
        }
    }

    pub fn from_api_value(value: &str) -> Option<Self> {
        match value {
            "1" => Some(Timeframe::M1),
            "15" => Some(Timeframe::M15),
            "30" => Some(Timeframe::M30),
            "60" => Some(Timeframe::H1),
            "240" => Some(Timeframe::H4),
            "1D" => Some(Timeframe::D1),
            "3D" => Some(Timeframe::D3),
            "1W" => Some(Timeframe::W1),
            _ => None,
        }
    }

    pub fn bucket_start(self, timestamp: i64) -> i64 {
        let step = self.seconds();
        timestamp - timestamp.rem_euclid(step)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candle(open: i64, high: i64, low: i64, close: i64) -> Candle {
        Candle::new(
            0,
            Decimal::from(open),
            Decimal::from(high),
            Decimal::from(low),
            Decimal::from(close),
            Decimal::ZERO,
        )
    }

    #[test]
    fn computes_body_and_wicks() {
        let value = candle(100, 120, 90, 110);
        assert_eq!(value.body(), Decimal::from(10));
        assert_eq!(value.upper_wick(), Decimal::from(10));
        assert_eq!(value.lower_wick(), Decimal::from(10));
        assert_eq!(value.range(), Decimal::from(30));
        assert!(value.is_bullish());
    }

    #[test]
    fn bearish_candle_is_detected() {
        let value = candle(110, 120, 90, 100);
        assert!(!value.is_bullish());
        assert_eq!(value.upper_wick(), Decimal::from(10));
        assert_eq!(value.lower_wick(), Decimal::from(10));
    }

    #[test]
    fn timeframe_maps_to_documented_api_values() {
        assert_eq!(Timeframe::M15.api_value(), "15");
        assert_eq!(Timeframe::H4.api_value(), "240");
        assert_eq!(Timeframe::D1.api_value(), "1D");
        assert_eq!(Timeframe::from_api_value("1W"), Some(Timeframe::W1));
        assert_eq!(Timeframe::from_api_value("7"), None);
    }

    #[test]
    fn timeframe_bucket_aligns_to_period() {
        assert_eq!(Timeframe::M15.bucket_start(1_700_000_123), 1_700_000_100);
        assert_eq!(Timeframe::H4.bucket_start(1_700_000_123), 1_699_992_000);
    }
}
