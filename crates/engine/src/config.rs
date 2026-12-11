use std::path::PathBuf;

use indodax_api::{MarketStreamConfig, PrivateConfig, PrivateStreamConfig, PublicConfig};
use indodax_risk::RiskConfig;
use indodax_storage::Mode;
use indodax_strategy::StrategyConfig;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExecutionConfig {
    pub candle_lookback: usize,
    pub initial_equity_idr: Decimal,
    pub tick_interval_ms: u64,
    pub snapshot_interval_ms: u64,
    pub max_open_positions: usize,
    pub entry_order_ttl_bars: usize,
    pub exit_use_market_orders: bool,
    pub slippage_percent: Decimal,
    pub reconcile_on_start: bool,
    pub paper_slippage_percent: Decimal,
    pub kill_switch_on_auth_error: bool,
}

impl Default for ExecutionConfig {
    fn default() -> Self {
        ExecutionConfig {
            candle_lookback: 600,
            initial_equity_idr: Decimal::from(10_000_000),
            tick_interval_ms: 2_000,
            snapshot_interval_ms: 60_000,
            max_open_positions: 0,
            entry_order_ttl_bars: 8,
            exit_use_market_orders: true,
            slippage_percent: Decimal::new(1, 1),
            reconcile_on_start: true,
            paper_slippage_percent: Decimal::new(5, 2),
            kill_switch_on_auth_error: true,
        }
    }
}

fn default_exclude_stablecoins() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScannerConfig {
    pub enabled: bool,
    pub max_pairs: usize,
    pub min_volume_idr_24h: Decimal,
    pub exclude_pairs: Vec<String>,
    #[serde(default = "default_exclude_stablecoins")]
    pub exclude_stablecoins: bool,
    pub summary_refresh_ms: u64,
    pub summary_fallback_ms: u64,
    pub candle_refresh_ms: u64,
    pub watch_open_positions: bool,
}

impl Default for ScannerConfig {
    fn default() -> Self {
        ScannerConfig {
            enabled: true,
            max_pairs: 25,
            min_volume_idr_24h: Decimal::from(500_000_000_i64),
            exclude_pairs: Vec::new(),
            exclude_stablecoins: true,
            summary_refresh_ms: 15_000,
            summary_fallback_ms: 60_000,
            candle_refresh_ms: 30_000,
            watch_open_positions: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MarketCacheConfig {
    pub enabled: bool,
    pub path: PathBuf,
    pub requested_range_seconds: i64,
}

impl Default for MarketCacheConfig {
    fn default() -> Self {
        MarketCacheConfig {
            enabled: true,
            path: PathBuf::from("data/market_cache.db"),
            requested_range_seconds: 86_400 * 30,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct EngineConfig {
    pub mode: Mode,
    pub data_dir: PathBuf,
    pub public: PublicConfig,
    pub private: PrivateConfig,
    pub market_stream: MarketStreamConfig,
    pub private_stream: PrivateStreamConfig,
    pub strategy: StrategyConfig,
    pub risk: RiskConfig,
    pub execution: ExecutionConfig,
    pub scanner: ScannerConfig,
    pub market_cache: MarketCacheConfig,
    pub static_market_token: String,
}

impl Default for EngineConfig {
    fn default() -> Self {
        EngineConfig {
            mode: Mode::Paper,
            data_dir: PathBuf::from("data"),
            public: PublicConfig::default(),
            private: PrivateConfig::default(),
            market_stream: MarketStreamConfig::default(),
            private_stream: PrivateStreamConfig::default(),
            strategy: StrategyConfig::default(),
            risk: RiskConfig::default(),
            execution: ExecutionConfig::default(),
            scanner: ScannerConfig::default(),
            market_cache: MarketCacheConfig::default(),
            static_market_token: indodax_api::ws_market::STATIC_MARKET_TOKEN.to_string(),
        }
    }
}

impl EngineConfig {
    pub fn database_path(&self) -> PathBuf {
        self.mode.path_in(&self.data_dir)
    }

    pub fn validate(&self) -> Result<(), String> {
        self.strategy.validate()?;
        let warmup = self.strategy.smc.swing_length + self.strategy.smc.atr_length;
        if self.execution.candle_lookback <= warmup {
            return Err(format!("candle_lookback harus lebih besar dari kebutuhan pemanasan engine ({warmup} candle)"));
        }
        if self.execution.tick_interval_ms < 500 {
            return Err("interval tick minimal 500 ms".to_string());
        }
        if self.scanner.max_pairs == 0 && self.scanner.enabled {
            return Err("jumlah pair pemindai harus lebih dari nol".to_string());
        }
        if self.public.requests_per_minute > 180 {
            return Err("batas permintaan publik tidak boleh melebihi 180 per menit".to_string());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_engine_configuration_is_valid() {
        let config = EngineConfig::default();
        assert!(config.validate().is_ok());
        assert_eq!(config.database_path(), PathBuf::from("data/paper.db"));
        assert_eq!(config.mode, Mode::Paper);
    }

    #[test]
    fn excessive_public_rate_is_rejected() {
        let mut config = EngineConfig::default();
        config.public.requests_per_minute = 300;
        assert!(config.validate().is_err());
    }

    #[test]
    fn candle_lookback_must_exceed_strategy_warmup() {
        let mut config = EngineConfig::default();
        config.execution.candle_lookback = 250;
        assert!(config.validate().is_err());
        config.execution.candle_lookback = 251;
        assert!(config.validate().is_ok());
    }

    #[test]
    fn live_mode_uses_separate_database_file() {
        let config = EngineConfig { mode: Mode::Live, ..EngineConfig::default() };
        assert_eq!(config.database_path(), PathBuf::from("data/live.db"));
    }
}
