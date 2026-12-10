use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OrderBlockFilter {
    Atr,
    CumulativeMeanRange,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OrderBlockMitigation {
    Close,
    HighLow,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SmcConfig {
    pub swing_length: usize,
    pub internal_length: usize,
    pub equal_length: usize,
    pub equal_threshold: Decimal,
    pub atr_length: usize,
    pub order_block_filter: OrderBlockFilter,
    pub order_block_mitigation: OrderBlockMitigation,
    pub confluence_filter: bool,
    pub max_order_blocks: usize,
    pub detect_equal_highs_lows: bool,
    pub history_limit: usize,
}

impl Default for SmcConfig {
    fn default() -> Self {
        SmcConfig {
            swing_length: 50,
            internal_length: 5,
            equal_length: 3,
            equal_threshold: Decimal::new(1, 1),
            atr_length: 200,
            order_block_filter: OrderBlockFilter::Atr,
            order_block_mitigation: OrderBlockMitigation::HighLow,
            confluence_filter: false,
            max_order_blocks: 100,
            detect_equal_highs_lows: true,
            history_limit: 20_000,
        }
    }
}

impl SmcConfig {
    pub fn validate(&self) -> Result<(), String> {
        if self.swing_length < 1 || self.internal_length < 1 || self.equal_length < 1 {
            return Err("panjang struktur minimal 1".to_string());
        }
        if self.atr_length < 1 {
            return Err("panjang ATR minimal 1".to_string());
        }
        if self.max_order_blocks < 1 {
            return Err("jumlah order block minimal 1".to_string());
        }
        if self.equal_threshold < Decimal::ZERO || self.equal_threshold > Decimal::new(5, 1) {
            return Err("ambang EQH/EQL harus pada rentang 0 sampai 0.5".to_string());
        }
        Ok(())
    }

    pub fn for_strategy(swing_length: usize, internal_length: usize) -> Self {
        SmcConfig { swing_length, internal_length, ..SmcConfig::default() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_configuration_matches_pine_inputs() {
        let config = SmcConfig::default();
        assert_eq!(config.swing_length, 50);
        assert_eq!(config.internal_length, 5);
        assert_eq!(config.equal_length, 3);
        assert_eq!(config.equal_threshold, Decimal::new(1, 1));
        assert_eq!(config.atr_length, 200);
        assert_eq!(config.order_block_filter, OrderBlockFilter::Atr);
        assert_eq!(config.order_block_mitigation, OrderBlockMitigation::HighLow);
        assert!(!config.confluence_filter);
        assert!(config.validate().is_ok());
    }

    #[test]
    fn invalid_threshold_is_rejected() {
        let config = SmcConfig { equal_threshold: Decimal::new(9, 1), ..SmcConfig::default() };
        assert!(config.validate().is_err());
    }
}
