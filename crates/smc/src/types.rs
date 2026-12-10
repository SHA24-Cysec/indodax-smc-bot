use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Bias {
    Bullish,
    Bearish,
    #[default]
    Neutral,
}

impl Bias {
    pub fn code(self) -> i32 {
        match self {
            Bias::Bullish => 1,
            Bias::Bearish => -1,
            Bias::Neutral => 0,
        }
    }

    pub fn from_code(code: i32) -> Self {
        match code {
            1 => Bias::Bullish,
            -1 => Bias::Bearish,
            _ => Bias::Neutral,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Bias::Bullish => "Bullish",
            Bias::Bearish => "Bearish",
            Bias::Neutral => "Netral",
        }
    }

    pub fn is_bullish(self) -> bool {
        matches!(self, Bias::Bullish)
    }

    pub fn is_bearish(self) -> bool {
        matches!(self, Bias::Bearish)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum StructureKind {
    Bos,
    Choch,
}

impl StructureKind {
    pub fn label(self) -> &'static str {
        match self {
            StructureKind::Bos => "BOS",
            StructureKind::Choch => "CHoCH",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StructureEvent {
    pub kind: StructureKind,
    pub direction: Bias,
    pub level: Decimal,
    pub pivot_time: i64,
    pub pivot_index: usize,
    pub break_time: i64,
    pub break_index: usize,
    pub internal: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OrderBlock {
    pub raw_high: Decimal,
    pub raw_low: Decimal,
    pub top: Decimal,
    pub bottom: Decimal,
    pub bar_time: i64,
    pub bar_index: usize,
    pub bias: Bias,
    pub internal: bool,
    pub confirmed_time: i64,
}

impl OrderBlock {
    pub fn mid(&self) -> Decimal {
        (self.top + self.bottom) / Decimal::from(2)
    }

    pub fn height(&self) -> Decimal {
        self.top - self.bottom
    }

    pub fn contains(&self, price: Decimal) -> bool {
        price <= self.top && price >= self.bottom
    }

    pub fn distance_to(&self, price: Decimal) -> Decimal {
        if price > self.top {
            price - self.top
        } else if price < self.bottom {
            self.bottom - price
        } else {
            Decimal::ZERO
        }
    }

    pub fn key(&self) -> String {
        format!("{}-{}-{}", self.bias.label(), self.bar_time, self.bar_index)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MitigatedOrderBlock {
    pub order_block: OrderBlock,
    pub price: Decimal,
    pub time: i64,
    pub by_close: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EqualLevel {
    pub level: Decimal,
    pub previous_level: Decimal,
    pub previous_time: i64,
    pub current_time: i64,
    pub internal: bool,
    pub is_high: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZoneKind {
    Premium,
    Equilibrium,
    Discount,
}

impl ZoneKind {
    pub fn label(self) -> &'static str {
        match self {
            ZoneKind::Premium => "Premium",
            ZoneKind::Equilibrium => "Equilibrium",
            ZoneKind::Discount => "Discount",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PremiumDiscountZones {
    pub top: Decimal,
    pub bottom: Decimal,
    pub premium_bottom: Decimal,
    pub equilibrium_top: Decimal,
    pub equilibrium_bottom: Decimal,
    pub discount_top: Decimal,
}

impl PremiumDiscountZones {
    pub fn equilibrium(&self) -> Decimal {
        (self.top + self.bottom) / Decimal::from(2)
    }

    pub fn classify(&self, price: Decimal) -> ZoneKind {
        if price >= self.premium_bottom {
            ZoneKind::Premium
        } else if price <= self.discount_top {
            ZoneKind::Discount
        } else {
            ZoneKind::Equilibrium
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct BarEvents {
    pub swing_structures: Vec<StructureEvent>,
    pub internal_structures: Vec<StructureEvent>,
    pub new_swing_order_blocks: Vec<OrderBlock>,
    pub new_internal_order_blocks: Vec<OrderBlock>,
    pub mitigated_swing_order_blocks: Vec<MitigatedOrderBlock>,
    pub mitigated_internal_order_blocks: Vec<MitigatedOrderBlock>,
    pub equal_highs: Vec<EqualLevel>,
    pub equal_lows: Vec<EqualLevel>,
    pub swing_bias: Bias,
    pub internal_bias: Bias,
    pub trailing_high: Option<Decimal>,
    pub trailing_low: Option<Decimal>,
    pub atr: Option<Decimal>,
    pub high_volatility_bar: bool,
    pub close: Decimal,
    pub open_time: i64,
    pub index: usize,
}

impl BarEvents {
    pub fn has_bullish_swing_break(&self) -> bool {
        self.swing_structures.iter().any(|event| event.direction.is_bullish())
    }

    pub fn has_bearish_swing_break(&self) -> bool {
        self.swing_structures.iter().any(|event| event.direction.is_bearish())
    }

    pub fn has_bullish_choch(&self) -> bool {
        self.swing_structures.iter().any(|event| event.direction.is_bullish() && event.kind == StructureKind::Choch)
    }

    pub fn has_bearish_choch(&self) -> bool {
        self.swing_structures.iter().any(|event| event.direction.is_bearish() && event.kind == StructureKind::Choch)
    }

    pub fn new_bullish_swing_order_blocks(&self) -> Vec<&OrderBlock> {
        self.new_swing_order_blocks.iter().filter(|block| block.bias.is_bullish()).collect()
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SmcSnapshot {
    pub bar_time: i64,
    pub close: Decimal,
    pub swing_bias: Bias,
    pub internal_bias: Bias,
    pub trailing_high: Option<Decimal>,
    pub trailing_low: Option<Decimal>,
    pub atr: Option<Decimal>,
    pub zones: Option<PremiumDiscountZones>,
    pub swing_order_blocks: Vec<OrderBlock>,
    pub internal_order_blocks: Vec<OrderBlock>,
    pub last_swing_break: Option<StructureEvent>,
    pub high_volatility_bar: bool,
}

impl SmcSnapshot {
    pub fn nearest_bullish_order_block(&self, price: Decimal) -> Option<&OrderBlock> {
        self.swing_order_blocks
            .iter()
            .filter(|block| block.bias.is_bullish())
            .min_by(|left, right| left.distance_to(price).cmp(&right.distance_to(price)))
    }

    pub fn premium_discount(&self) -> Option<&PremiumDiscountZones> {
        self.zones.as_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(top: i64, bottom: i64) -> OrderBlock {
        OrderBlock {
            raw_high: Decimal::from(top),
            raw_low: Decimal::from(bottom),
            top: Decimal::from(top),
            bottom: Decimal::from(bottom),
            bar_time: 0,
            bar_index: 0,
            bias: Bias::Bullish,
            internal: false,
            confirmed_time: 0,
        }
    }

    #[test]
    fn order_block_geometry_is_consistent() {
        let value = block(120, 100);
        assert_eq!(value.mid(), Decimal::from(110));
        assert_eq!(value.height(), Decimal::from(20));
        assert!(value.contains(Decimal::from(110)));
        assert!(!value.contains(Decimal::from(130)));
        assert_eq!(value.distance_to(Decimal::from(130)), Decimal::from(10));
        assert_eq!(value.distance_to(Decimal::from(90)), Decimal::from(10));
        assert_eq!(value.distance_to(Decimal::from(105)), Decimal::ZERO);
    }

    #[test]
    fn zone_classification_follows_pine_boundaries() {
        let zones = PremiumDiscountZones {
            top: Decimal::from(100),
            bottom: Decimal::from(0),
            premium_bottom: Decimal::from(95),
            equilibrium_top: Decimal::from(52),
            equilibrium_bottom: Decimal::from(48),
            discount_top: Decimal::from(5),
        };
        assert_eq!(zones.classify(Decimal::from(97)), ZoneKind::Premium);
        assert_eq!(zones.classify(Decimal::from(50)), ZoneKind::Equilibrium);
        assert_eq!(zones.classify(Decimal::from(3)), ZoneKind::Discount);
        assert_eq!(zones.equilibrium(), Decimal::from(50));
    }

    #[test]
    fn bias_round_trips_through_code() {
        for bias in [Bias::Bullish, Bias::Bearish, Bias::Neutral] {
            assert_eq!(Bias::from_code(bias.code()), bias);
        }
    }
}
