use std::collections::HashMap;

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Instrument {
    pub pair: String,
    pub quantity_step: Decimal,
    pub price_step: Decimal,
    pub min_quantity: Decimal,
    pub min_notional_idr: Decimal,
    pub fee_taker_percent: Decimal,
    pub fee_maker_percent: Decimal,
}

impl Instrument {
    pub fn fee_taker(&self) -> Decimal {
        self.fee_taker_percent / Decimal::from(100)
    }

    pub fn fee_maker(&self) -> Decimal {
        self.fee_maker_percent / Decimal::from(100)
    }

    pub fn validate(&self) -> bool {
        self.quantity_step > Decimal::ZERO && self.price_step > Decimal::ZERO
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RiskConfig {
    pub risk_percent: Decimal,
    pub per_coin_risk_percent: HashMap<String, Decimal>,
    pub fallback_fee_taker_percent: Decimal,
    pub fallback_fee_maker_percent: Decimal,
    pub min_risk_percent: Decimal,
    pub warn_risk_percent: Decimal,
    pub max_total_open_risk_percent: Decimal,
    pub block_above_max_total_risk: bool,
}

impl Default for RiskConfig {
    fn default() -> Self {
        RiskConfig {
            risk_percent: Decimal::new(1, 0),
            per_coin_risk_percent: HashMap::new(),
            fallback_fee_taker_percent: Decimal::new(3, 1),
            fallback_fee_maker_percent: Decimal::new(2, 1),
            min_risk_percent: Decimal::new(1, 2),
            warn_risk_percent: Decimal::new(2, 0),
            max_total_open_risk_percent: Decimal::new(10, 0),
            block_above_max_total_risk: false,
        }
    }
}

impl RiskConfig {
    pub fn risk_percent_for(&self, pair: &str) -> Decimal {
        let normalized = pair.to_ascii_lowercase();
        self.per_coin_risk_percent
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(&normalized))
            .map(|(_, value)| *value)
            .unwrap_or(self.risk_percent)
    }

    pub fn set_global_risk(&mut self, value: Decimal) -> Result<(), crate::RiskError> {
        if value < self.min_risk_percent {
            return Err(crate::RiskError::InvalidRiskPercent(format!("{value} di bawah minimum")));
        }
        self.risk_percent = value;
        Ok(())
    }

    pub fn set_coin_risk(&mut self, pair: &str, value: Decimal) -> Result<(), crate::RiskError> {
        if value < self.min_risk_percent {
            return Err(crate::RiskError::InvalidRiskPercent(format!("{value} di bawah minimum")));
        }
        self.per_coin_risk_percent.insert(pair.to_ascii_lowercase(), value);
        Ok(())
    }

    pub fn is_high_risk(&self, pair: &str) -> bool {
        self.risk_percent_for(pair) > self.warn_risk_percent
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn per_coin_risk_overrides_global_value() {
        let mut config = RiskConfig::default();
        config.set_global_risk(Decimal::new(15, 1)).expect("global");
        config.set_coin_risk("BTCIDR", Decimal::new(5, 1)).expect("koin");
        assert_eq!(config.risk_percent_for("btcidr"), Decimal::new(5, 1));
        assert_eq!(config.risk_percent_for("ETHIDR"), Decimal::new(15, 1));
    }

    #[test]
    fn risk_below_minimum_is_rejected() {
        let mut config = RiskConfig::default();
        assert!(config.set_global_risk(Decimal::ZERO).is_err());
    }

    #[test]
    fn high_risk_flag_uses_warning_threshold() {
        let mut config = RiskConfig::default();
        config.set_global_risk(Decimal::new(25, 1)).expect("global");
        assert!(config.is_high_risk("btcidr"));
        config.set_global_risk(Decimal::new(5, 1)).expect("global");
        assert!(!config.is_high_risk("btcidr"));
    }

    #[test]
    fn fee_percentages_convert_to_fractions() {
        let instrument = Instrument {
            pair: "btcidr".to_string(),
            quantity_step: Decimal::new(1, 8),
            price_step: Decimal::from(1000),
            min_quantity: Decimal::new(1, 4),
            min_notional_idr: Decimal::from(50_000),
            fee_taker_percent: Decimal::new(2, 1),
            fee_maker_percent: Decimal::new(1, 1),
        };
        assert_eq!(instrument.fee_taker(), Decimal::new(2, 3));
        assert_eq!(instrument.fee_maker(), Decimal::new(1, 3));
        assert!(instrument.validate());
    }
}
