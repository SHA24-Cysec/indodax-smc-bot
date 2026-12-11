use std::collections::HashMap;
use std::path::{Path, PathBuf};

use indodax_api::{MarketStreamConfig, PrivateConfig, PrivateStreamConfig, PublicConfig};
use indodax_engine::{EngineConfig, ExecutionConfig, MarketCacheConfig, ScannerConfig};
use indodax_risk::RiskConfig;
use indodax_smc::Timeframe;
use indodax_storage::Mode;
use indodax_strategy::{EntryMode, PartialTakeProfit, StrategyConfig, TrailingConfig};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::error::AppError;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileConfig {
    pub mode: String,
    pub data_dir: String,
    pub api: ApiSection,
    pub websocket: WebsocketSection,
    pub strategy: StrategySection,
    pub risk: RiskSection,
    pub execution: ExecutionSection,
    pub scanner: ScannerSection,
    pub market_cache: CacheSection,
    pub backtest: BacktestSection,
    pub dashboard: DashboardSection,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiSection {
    pub public_base_url: String,
    pub private_base_url: String,
    pub public_requests_per_minute: u32,
    pub private_requests_per_minute: u32,
    pub timeout_ms: u64,
    pub max_retries: u32,
    pub recv_window_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebsocketSection {
    pub market_enabled: bool,
    pub private_enabled: bool,
    pub market_urls: Vec<String>,
    pub private_url: String,
    pub token_url: String,
    pub ping_interval_ms: u64,
    pub reconnect_min_ms: u64,
    pub reconnect_max_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StrategySection {
    pub entry_mode: String,
    pub timeframe: String,
    pub risk_reward: String,
    pub stop_buffer_atr: String,
    pub max_order_block_age_bars: usize,
    pub limit_order_ttl_bars: usize,
    pub require_discount_zone: bool,
    pub require_bullish_swing: bool,
    pub exit_on_bearish_choch: bool,
    pub exit_on_order_block_mitigation: bool,
    pub cooldown_bars_after_exit: usize,
    pub partial_tp: OptionSection,
    pub trailing: OptionSection,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OptionSection {
    pub enabled: bool,
    pub r_multiple: String,
    pub fraction: String,
    pub activate_at_r: String,
    pub distance_atr: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RiskSection {
    pub risk_percent: String,
    pub warn_risk_percent: String,
    pub max_total_open_risk_percent: String,
    pub block_above_max_total_risk: bool,
    pub fallback_fee_taker_percent: String,
    pub fallback_fee_maker_percent: String,
    pub per_coin: HashMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExecutionSection {
    pub initial_equity_idr: String,
    pub tick_interval_ms: u64,
    pub snapshot_interval_ms: u64,
    pub max_open_positions: usize,
    pub entry_order_ttl_bars: usize,
    pub exit_use_market_orders: bool,
    pub paper_slippage_percent: String,
    pub reconcile_on_start: bool,
    pub candle_lookback: usize,
}

fn default_exclude_stablecoins() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScannerSection {
    pub enabled: bool,
    pub max_pairs: usize,
    pub min_volume_idr_24h: String,
    pub summary_refresh_ms: u64,
    pub summary_fallback_ms: u64,
    pub watch_open_positions: bool,
    pub exclude_pairs: Vec<String>,
    #[serde(default = "default_exclude_stablecoins")]
    pub exclude_stablecoins: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CacheSection {
    pub enabled: bool,
    pub path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BacktestSection {
    pub symbols: Vec<String>,
    pub initial_equity_idr: String,
    pub from: String,
    pub to: String,
    pub export_dir: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DashboardSection {
    pub refresh_ms: u64,
    pub risk_step: String,
}

pub fn parse_decimal(value: &str, field: &str) -> Result<Decimal, AppError> {
    value
        .trim()
        .parse::<Decimal>()
        .map_err(|_| AppError::Config(format!("nilai {field} bukan angka desimal yang valid: {value}")))
}

fn parse_timeframe(value: &str, field: &str) -> Result<Timeframe, AppError> {
    let label = value.trim().to_ascii_lowercase();
    match label.as_str() {
        "15m" => Ok(Timeframe::M15),
        "30m" => Ok(Timeframe::M30),
        "1h" => Ok(Timeframe::H1),
        "4h" => Ok(Timeframe::H4),
        "1d" => Ok(Timeframe::D1),
        _ => Err(AppError::Config(format!(
            "timeframe {field} tidak didukung: {value}. Nilai yang didukung: 15m, 30m, 1h, 4h, 1d"
        ))),
    }
}

const LEGACY_STRATEGY_KEYS: [&str; 7] = [
    "bias_timeframe",
    "entry_timeframe",
    "candle_lookback_entry",
    "candle_lookback_bias",
    "smc_bias",
    "smc_entry",
    "require_bullish_bias",
];

fn find_legacy_keys(value: &toml::Value, path: &str, found: &mut Vec<String>) {
    match value {
        toml::Value::Table(table) => {
            for (key, child) in table {
                let child_path = if path.is_empty() { key.clone() } else { format!("{path}.{key}") };
                if LEGACY_STRATEGY_KEYS.contains(&key.as_str()) {
                    found.push(child_path.clone());
                }
                find_legacy_keys(child, &child_path, found);
            }
        }
        toml::Value::Array(items) => {
            for item in items {
                find_legacy_keys(item, path, found);
            }
        }
        _ => {}
    }
}

impl FileConfig {
    pub fn load(path: &Path) -> Result<Self, AppError> {
        let text = std::fs::read_to_string(path)
            .map_err(|error| AppError::Config(format!("gagal membaca {}: {error}", path.display())))?;
        Self::from_toml(&text)
    }

    pub fn from_toml(text: &str) -> Result<Self, AppError> {
        let document: toml::Value =
            toml::from_str(text).map_err(|error| AppError::Config(format!("config.toml tidak valid: {error}")))?;
        let mut legacy = Vec::new();
        find_legacy_keys(&document, "", &mut legacy);
        if !legacy.is_empty() {
            return Err(AppError::Config(format!(
                "config.toml memuat kunci lama yang sudah tidak didukung: {}. Migrasi: bias_timeframe dan entry_timeframe menjadi timeframe, candle_lookback_entry dan candle_lookback_bias menjadi candle_lookback, smc_bias dan smc_entry menjadi smc, require_bullish_bias menjadi require_bullish_swing",
                legacy.join(", ")
            )));
        }
        document.try_into().map_err(|error| AppError::Config(format!("config.toml tidak valid: {error}")))
    }

    pub fn default_text() -> String {
        toml::to_string_pretty(&FileConfig::default()).unwrap_or_default()
    }

    pub fn mode(&self) -> Result<Mode, AppError> {
        self.mode.parse::<Mode>().map_err(|error| AppError::Config(error.to_string()))
    }

    pub fn to_engine_config(&self) -> Result<EngineConfig, AppError> {
        let mode = self.mode()?;
        let timeframe = parse_timeframe(&self.strategy.timeframe, "strategy.timeframe")?;
        let entry_mode = EntryMode::from_label(&self.strategy.entry_mode)
            .ok_or_else(|| AppError::Config(format!("mode entry tidak dikenal: {}", self.strategy.entry_mode)))?;
        let partial_take_profit = if self.strategy.partial_tp.enabled {
            Some(PartialTakeProfit {
                r_multiple: parse_decimal(&self.strategy.partial_tp.r_multiple, "partial_tp.r_multiple")?,
                fraction: parse_decimal(&self.strategy.partial_tp.fraction, "partial_tp.fraction")?,
            })
        } else {
            None
        };
        let trailing = if self.strategy.trailing.enabled {
            Some(TrailingConfig {
                activate_at_r: parse_decimal(&self.strategy.trailing.activate_at_r, "trailing.activate_at_r")?,
                distance_atr: parse_decimal(&self.strategy.trailing.distance_atr, "trailing.distance_atr")?,
            })
        } else {
            None
        };
        let mut per_coin_risk_percent = HashMap::new();
        for (pair, value) in &self.risk.per_coin {
            per_coin_risk_percent.insert(pair.to_ascii_lowercase(), parse_decimal(value, "risk.per_coin")?);
        }
        let strategy = StrategyConfig {
            timeframe,
            smc: indodax_smc::SmcConfig::default(),
            entry_mode,
            stop_buffer_atr: parse_decimal(&self.strategy.stop_buffer_atr, "strategy.stop_buffer_atr")?,
            risk_reward: parse_decimal(&self.strategy.risk_reward, "strategy.risk_reward")?,
            partial_take_profit,
            trailing,
            require_discount_zone: self.strategy.require_discount_zone,
            require_bullish_swing: self.strategy.require_bullish_swing,
            max_order_block_age_bars: self.strategy.max_order_block_age_bars,
            limit_order_ttl_bars: self.strategy.limit_order_ttl_bars,
            exit_on_bearish_choch: self.strategy.exit_on_bearish_choch,
            exit_on_order_block_mitigation: self.strategy.exit_on_order_block_mitigation,
            cooldown_bars_after_exit: self.strategy.cooldown_bars_after_exit,
        };
        strategy.validate().map_err(AppError::Config)?;
        let risk = RiskConfig {
            risk_percent: parse_decimal(&self.risk.risk_percent, "risk.risk_percent")?,
            per_coin_risk_percent,
            fallback_fee_taker_percent: parse_decimal(
                &self.risk.fallback_fee_taker_percent,
                "risk.fallback_fee_taker_percent",
            )?,
            fallback_fee_maker_percent: parse_decimal(
                &self.risk.fallback_fee_maker_percent,
                "risk.fallback_fee_maker_percent",
            )?,
            min_risk_percent: Decimal::new(1, 2),
            warn_risk_percent: parse_decimal(&self.risk.warn_risk_percent, "risk.warn_risk_percent")?,
            max_total_open_risk_percent: parse_decimal(
                &self.risk.max_total_open_risk_percent,
                "risk.max_total_open_risk_percent",
            )?,
            block_above_max_total_risk: self.risk.block_above_max_total_risk,
        };
        let execution = ExecutionConfig {
            candle_lookback: self.execution.candle_lookback,
            initial_equity_idr: parse_decimal(&self.execution.initial_equity_idr, "execution.initial_equity_idr")?,
            tick_interval_ms: self.execution.tick_interval_ms,
            snapshot_interval_ms: self.execution.snapshot_interval_ms,
            max_open_positions: self.execution.max_open_positions,
            entry_order_ttl_bars: self.execution.entry_order_ttl_bars,
            exit_use_market_orders: self.execution.exit_use_market_orders,
            slippage_percent: Decimal::new(1, 1),
            reconcile_on_start: self.execution.reconcile_on_start,
            paper_slippage_percent: parse_decimal(
                &self.execution.paper_slippage_percent,
                "execution.paper_slippage_percent",
            )?,
            kill_switch_on_auth_error: true,
        };
        let scanner = ScannerConfig {
            enabled: self.scanner.enabled,
            max_pairs: self.scanner.max_pairs,
            min_volume_idr_24h: parse_decimal(&self.scanner.min_volume_idr_24h, "scanner.min_volume_idr_24h")?,
            exclude_pairs: self.scanner.exclude_pairs.iter().map(|value| value.to_ascii_lowercase()).collect(),
            exclude_stablecoins: self.scanner.exclude_stablecoins,
            summary_refresh_ms: self.scanner.summary_refresh_ms,
            summary_fallback_ms: self.scanner.summary_fallback_ms,
            candle_refresh_ms: 30_000,
            watch_open_positions: self.scanner.watch_open_positions,
        };
        let public = PublicConfig {
            base_url: self.api.public_base_url.clone(),
            timeout_ms: self.api.timeout_ms,
            max_retries: self.api.max_retries,
            requests_per_minute: self.api.public_requests_per_minute,
        };
        let private = PrivateConfig {
            base_url: self.api.private_base_url.clone(),
            timeout_ms: self.api.timeout_ms,
            max_retries: self.api.max_retries,
            recv_window_ms: self.api.recv_window_ms,
            ..PrivateConfig::default()
        };
        let market_stream = MarketStreamConfig {
            urls: self.websocket.market_urls.clone(),
            static_token: indodax_api::ws_market::STATIC_MARKET_TOKEN.to_string(),
            ping_interval_ms: self.websocket.ping_interval_ms,
            reconnect_min_ms: self.websocket.reconnect_min_ms,
            reconnect_max_ms: self.websocket.reconnect_max_ms,
            connect_timeout_ms: 10_000,
        };
        let private_stream = PrivateStreamConfig {
            token_url: self.websocket.token_url.clone(),
            ws_url: self.websocket.private_url.clone(),
            ping_interval_ms: self.websocket.ping_interval_ms,
            reconnect_min_ms: self.websocket.reconnect_min_ms,
            reconnect_max_ms: self.websocket.reconnect_max_ms,
            connect_timeout_ms: 10_000,
        };
        let config = EngineConfig {
            mode,
            data_dir: PathBuf::from(&self.data_dir),
            public,
            private,
            market_stream,
            private_stream,
            strategy,
            risk,
            execution,
            scanner,
            market_cache: MarketCacheConfig {
                enabled: self.market_cache.enabled,
                path: PathBuf::from(&self.market_cache.path),
                requested_range_seconds: 86_400 * 30,
            },
            static_market_token: indodax_api::ws_market::STATIC_MARKET_TOKEN.to_string(),
        };
        config.validate().map_err(AppError::Config)?;
        Ok(config)
    }

    pub fn backtest_window(&self) -> Result<(i64, i64), AppError> {
        let from = chrono::NaiveDate::parse_from_str(&self.backtest.from, "%Y-%m-%d")
            .map_err(|_| AppError::Config(format!("tanggal mulai tidak valid: {}", self.backtest.from)))?;
        let to = chrono::NaiveDate::parse_from_str(&self.backtest.to, "%Y-%m-%d")
            .map_err(|_| AppError::Config(format!("tanggal selesai tidak valid: {}", self.backtest.to)))?;
        let from_ms = from.and_hms_opt(0, 0, 0).map(|value| value.and_utc().timestamp_millis()).unwrap_or(0);
        let to_ms = to.and_hms_opt(23, 59, 59).map(|value| value.and_utc().timestamp_millis()).unwrap_or(0);
        Ok((from_ms / 1000, to_ms / 1000))
    }
}

impl Default for FileConfig {
    fn default() -> Self {
        FileConfig {
            mode: "paper".to_string(),
            data_dir: "data".to_string(),
            api: ApiSection {
                public_base_url: "https://indodax.com".to_string(),
                private_base_url: "https://api.indodax.com".to_string(),
                public_requests_per_minute: 150,
                private_requests_per_minute: 300,
                timeout_ms: 15_000,
                max_retries: 3,
                recv_window_ms: 5_000,
            },
            websocket: WebsocketSection {
                market_enabled: true,
                private_enabled: true,
                market_urls: vec!["wss://ws3.indodax.com/ws/".to_string(), "wss://indodax.com/ws/".to_string()],
                private_url: "wss://pws.indodax.com/ws/?cf_ws_frame_ping_pong=true".to_string(),
                token_url: "https://indodax.com/api/private_ws/v1/generate_token".to_string(),
                ping_interval_ms: 20_000,
                reconnect_min_ms: 1_000,
                reconnect_max_ms: 30_000,
            },
            strategy: StrategySection {
                entry_mode: "OB_MID".to_string(),
                timeframe: "15m".to_string(),
                risk_reward: "2".to_string(),
                stop_buffer_atr: "0.25".to_string(),
                max_order_block_age_bars: 96,
                limit_order_ttl_bars: 8,
                require_discount_zone: false,
                require_bullish_swing: true,
                exit_on_bearish_choch: true,
                exit_on_order_block_mitigation: true,
                cooldown_bars_after_exit: 4,
                partial_tp: OptionSection {
                    enabled: false,
                    r_multiple: "1".to_string(),
                    fraction: "0.5".to_string(),
                    activate_at_r: "1".to_string(),
                    distance_atr: "1".to_string(),
                },
                trailing: OptionSection {
                    enabled: false,
                    r_multiple: "1".to_string(),
                    fraction: "0.5".to_string(),
                    activate_at_r: "1".to_string(),
                    distance_atr: "1.5".to_string(),
                },
            },
            risk: RiskSection {
                risk_percent: "1".to_string(),
                warn_risk_percent: "2".to_string(),
                max_total_open_risk_percent: "6".to_string(),
                block_above_max_total_risk: false,
                fallback_fee_taker_percent: "0.3".to_string(),
                fallback_fee_maker_percent: "0.1".to_string(),
                per_coin: HashMap::new(),
            },
            execution: ExecutionSection {
                initial_equity_idr: "10000000".to_string(),
                tick_interval_ms: 2_000,
                snapshot_interval_ms: 60_000,
                max_open_positions: 0,
                entry_order_ttl_bars: 8,
                exit_use_market_orders: true,
                paper_slippage_percent: "0.05".to_string(),
                reconcile_on_start: true,
                candle_lookback: 600,
            },
            scanner: ScannerSection {
                enabled: true,
                max_pairs: 20,
                min_volume_idr_24h: "500000000".to_string(),
                summary_refresh_ms: 15_000,
                summary_fallback_ms: 60_000,
                watch_open_positions: true,
                exclude_pairs: Vec::new(),
                exclude_stablecoins: true,
            },
            market_cache: CacheSection { enabled: true, path: "data/market_cache.db".to_string() },
            backtest: BacktestSection {
                symbols: vec!["btcidr".to_string(), "ethidr".to_string()],
                initial_equity_idr: "10000000".to_string(),
                from: "2024-01-01".to_string(),
                to: "2024-03-31".to_string(),
                export_dir: "exports".to_string(),
            },
            dashboard: DashboardSection { refresh_ms: 250, risk_step: "0.25".to_string() },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_configuration_round_trips_through_toml() {
        let config = FileConfig::default();
        let text = toml::to_string_pretty(&config).expect("serialisasi");
        let parsed = FileConfig::from_toml(&text).expect("deserialisasi");
        assert_eq!(parsed.mode, "paper");
        assert_eq!(parsed.strategy.entry_mode, "OB_MID");
        let engine = parsed.to_engine_config().expect("konfigurasi engine");
        assert_eq!(engine.mode, Mode::Paper);
        assert_eq!(engine.risk.risk_percent, Decimal::ONE);
        assert_eq!(engine.strategy.risk_reward, Decimal::from(2));
        assert_eq!(engine.strategy.timeframe, Timeframe::M15);
    }

    #[test]
    fn legacy_keys_are_rejected_with_migration_message() {
        for key in [
            "bias_timeframe",
            "entry_timeframe",
            "candle_lookback_entry",
            "candle_lookback_bias",
            "smc_bias",
            "smc_entry",
            "require_bullish_bias",
        ] {
            let mut document: toml::Value =
                toml::from_str(&toml::to_string_pretty(&FileConfig::default()).expect("serialisasi")).expect("toml");
            let section = document["strategy"].as_table_mut().expect("tabel strategy");
            section.insert(key.to_string(), toml::Value::String("15m".to_string()));
            let text = toml::to_string(&document).expect("toml");
            let error = FileConfig::from_toml(&text).expect_err("kunci lama harus ditolak");
            let message = error.to_string();
            assert!(message.contains(key), "pesan harus menyebut {key}: {message}");
            assert!(message.contains("Migrasi"), "pesan harus memuat panduan migrasi: {message}");
        }
    }

    #[test]
    fn all_supported_timeframes_are_accepted() {
        let expected = [
            ("15m", Timeframe::M15),
            ("30m", Timeframe::M30),
            ("1h", Timeframe::H1),
            ("4h", Timeframe::H4),
            ("1d", Timeframe::D1),
        ];
        for (label, timeframe) in expected {
            let mut config = FileConfig::default();
            config.strategy.timeframe = label.to_string();
            let engine = config.to_engine_config().expect("timeframe didukung");
            assert_eq!(engine.strategy.timeframe, timeframe);
        }
    }

    #[test]
    fn unsupported_timeframe_is_rejected_with_clear_message() {
        for label in ["5m", "1w", "240", "1440", ""] {
            let mut config = FileConfig::default();
            config.strategy.timeframe = label.to_string();
            let error = config.to_engine_config().expect_err("timeframe harus ditolak");
            assert!(error.to_string().contains("tidak didukung"), "pesan tidak jelas untuk {label}: {error}");
        }
    }

    #[test]
    fn candle_lookback_must_exceed_engine_warmup() {
        let mut config = FileConfig::default();
        config.execution.candle_lookback = 55;
        let error = config.to_engine_config().expect_err("lookback harus ditolak");
        assert!(error.to_string().contains("candle_lookback"), "pesan tidak jelas: {error}");
    }

    #[test]
    fn invalid_entry_mode_is_reported() {
        let mut config = FileConfig::default();
        config.strategy.entry_mode = "SALAH".to_string();
        let error = config.to_engine_config().expect_err("harus gagal");
        assert!(error.to_string().contains("mode entry"));
    }

    #[test]
    fn invalid_decimal_is_reported() {
        let mut config = FileConfig::default();
        config.risk.risk_percent = "satu".to_string();
        assert!(config.to_engine_config().is_err());
    }

    #[test]
    fn mode_parsing_supports_all_modes() {
        let backtest = FileConfig { mode: "backtest".to_string(), ..FileConfig::default() };
        assert_eq!(backtest.mode().expect("mode"), Mode::Backtest);
        let live = FileConfig { mode: "live".to_string(), ..FileConfig::default() };
        assert_eq!(live.mode().expect("mode"), Mode::Live);
        let unknown = FileConfig { mode: "lain".to_string(), ..FileConfig::default() };
        assert!(unknown.mode().is_err());
    }

    #[test]
    fn backtest_window_is_inclusive_of_end_day() {
        let config = FileConfig::default();
        let (from, to) = config.backtest_window().expect("rentang");
        assert!(to > from);
        assert_eq!(from, 1_704_067_200);
    }

    #[test]
    fn per_coin_risk_is_lowercased() {
        let mut config = FileConfig::default();
        config.risk.per_coin.insert("BTCIDR".to_string(), "0.5".to_string());
        let engine = config.to_engine_config().expect("konfigurasi");
        assert_eq!(engine.risk.risk_percent_for("btcidr"), Decimal::new(5, 1));
    }

    #[test]
    fn default_text_is_not_empty_and_contains_sections() {
        let text = FileConfig::default_text();
        assert!(text.contains("[strategy]"));
        assert!(text.contains("[risk]"));
        assert!(text.contains("entry_mode"));
    }
}
