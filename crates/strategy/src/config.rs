use indodax_smc::{SmcConfig, Timeframe};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EntryMode {
    ObTop,
    ObMid,
    ObBottom,
}

impl EntryMode {
    pub fn label(self) -> &'static str {
        match self {
            EntryMode::ObTop => "OB_TOP",
            EntryMode::ObMid => "OB_MID",
            EntryMode::ObBottom => "OB_BOTTOM",
        }
    }

    pub fn from_label(value: &str) -> Option<Self> {
        match value.to_ascii_uppercase().as_str() {
            "OB_TOP" | "TOP" => Some(EntryMode::ObTop),
            "OB_MID" | "OBMID" | "MID" | "MIDDLE" => Some(EntryMode::ObMid),
            "OB_BOTTOM" | "BOTTOM" => Some(EntryMode::ObBottom),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PartialTakeProfit {
    pub r_multiple: Decimal,
    pub fraction: Decimal,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TrailingConfig {
    pub activate_at_r: Decimal,
    pub distance_atr: Decimal,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StrategyConfig {
    pub bias_timeframe: Timeframe,
    pub entry_timeframe: Timeframe,
    pub smc_bias: SmcConfig,
    pub smc_entry: SmcConfig,
    pub entry_mode: EntryMode,
    pub stop_buffer_atr: Decimal,
    pub risk_reward: Decimal,
    pub partial_take_profit: Option<PartialTakeProfit>,
    pub trailing: Option<TrailingConfig>,
    pub require_discount_zone: bool,
    pub require_bullish_bias: bool,
    pub max_order_block_age_bars: usize,
    pub limit_order_ttl_bars: usize,
    pub exit_on_bearish_choch: bool,
    pub exit_on_order_block_mitigation: bool,
    pub cooldown_bars_after_exit: usize,
}

impl Default for StrategyConfig {
    fn default() -> Self {
        StrategyConfig {
            bias_timeframe: Timeframe::H4,
            entry_timeframe: Timeframe::M15,
            smc_bias: SmcConfig::default(),
            smc_entry: SmcConfig::default(),
            entry_mode: EntryMode::ObMid,
            stop_buffer_atr: Decimal::new(25, 2),
            risk_reward: Decimal::from(2),
            partial_take_profit: None,
            trailing: None,
            require_discount_zone: false,
            require_bullish_bias: true,
            max_order_block_age_bars: 96,
            limit_order_ttl_bars: 8,
            exit_on_bearish_choch: true,
            exit_on_order_block_mitigation: true,
            cooldown_bars_after_exit: 0,
        }
    }
}

impl StrategyConfig {
    pub fn validate(&self) -> Result<(), String> {
        self.smc_bias.validate()?;
        self.smc_entry.validate()?;
        if self.risk_reward <= Decimal::ZERO {
            return Err("risk reward harus lebih besar dari nol".to_string());
        }
        if self.stop_buffer_atr < Decimal::ZERO {
            return Err("buffer stop loss tidak boleh negatif".to_string());
        }
        if let Some(partial) = self.partial_take_profit {
            if partial.fraction <= Decimal::ZERO || partial.fraction > Decimal::ONE {
                return Err("fraksi partial take profit harus pada rentang 0 sampai 1".to_string());
            }
            if partial.r_multiple <= Decimal::ZERO {
                return Err("kelipatan R partial take profit harus positif".to_string());
            }
        }
        if self.bias_timeframe.seconds() <= self.entry_timeframe.seconds() {
            return Err("timeframe bias harus lebih tinggi dari timeframe entry".to_string());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_configuration_is_valid_and_conservative() {
        let config = StrategyConfig::default();
        assert!(config.validate().is_ok());
        assert_eq!(config.bias_timeframe, Timeframe::H4);
        assert_eq!(config.entry_timeframe, Timeframe::M15);
        assert_eq!(config.entry_mode, EntryMode::ObMid);
        assert_eq!(config.risk_reward, Decimal::from(2));
        assert!(config.require_bullish_bias);
    }

    #[test]
    fn entry_mode_parses_from_config_label() {
        assert_eq!(EntryMode::from_label("OB_TOP"), Some(EntryMode::ObTop));
        assert_eq!(EntryMode::from_label("ob_bottom"), Some(EntryMode::ObBottom));
        assert_eq!(EntryMode::from_label("obmid"), Some(EntryMode::ObMid));
        assert_eq!(EntryMode::from_label("lainnya"), None);
    }

    #[test]
    fn invalid_partial_fraction_is_rejected() {
        let config = StrategyConfig {
            partial_take_profit: Some(PartialTakeProfit { r_multiple: Decimal::ONE, fraction: Decimal::from(2) }),
            ..StrategyConfig::default()
        };
        assert!(config.validate().is_err());
    }

    #[test]
    fn bias_timeframe_must_exceed_entry_timeframe() {
        let config = StrategyConfig { bias_timeframe: Timeframe::M15, ..StrategyConfig::default() };
        assert!(config.validate().is_err());
    }
}
