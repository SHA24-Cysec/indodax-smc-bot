use std::collections::BTreeMap;

use indodax_api::MeterSnapshot;
use indodax_smc::{Bias, OrderBlock};
use indodax_storage::{Mode, RealizedSummary};
use rust_decimal::Decimal;

use crate::stats::PerformanceStats;

#[derive(Debug, Clone, Default)]
pub struct PositionView {
    pub pair: String,
    pub quantity: Decimal,
    pub entry_price: Decimal,
    pub last_price: Decimal,
    pub stop_price: Decimal,
    pub take_profit: Decimal,
    pub pnl_idr: Decimal,
    pub pnl_percent: Decimal,
    pub r_multiple: Decimal,
    pub opened_at: i64,
    pub risk_idr: Decimal,
    pub trailing_active: bool,
    pub partial_taken: bool,
}

#[derive(Debug, Clone, Default)]
pub struct ScannerRow {
    pub pair: String,
    pub rank: usize,
    pub volume_idr_24h: Decimal,
    pub last_price: Decimal,
    pub bias: Bias,
    pub bias_ready: bool,
    pub internal_bias: Bias,
    pub structure: String,
    pub nearest_order_block: Option<OrderBlock>,
    pub distance_percent: Option<Decimal>,
    pub status: String,
    pub has_position: bool,
}

#[derive(Debug, Clone, Default)]
pub struct OrderView {
    pub pair: String,
    pub client_order_id: String,
    pub side: String,
    pub order_type: String,
    pub price: Option<Decimal>,
    pub quantity: Option<Decimal>,
    pub status: String,
    pub purpose: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, Default)]
pub struct TradeView {
    pub pair: String,
    pub price: Decimal,
    pub quantity: Decimal,
    pub quote_quantity: Decimal,
    pub fee_idr: Decimal,
    pub is_maker: bool,
    pub at: i64,
    pub reason: String,
}

#[derive(Debug, Clone, Default)]
pub struct JournalView {
    pub at: i64,
    pub level: String,
    pub category: String,
    pub pair: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, Default)]
pub struct AccountView {
    pub equity_idr: Decimal,
    pub free_idr: Decimal,
    pub locked_idr: Decimal,
    pub position_value_idr: Decimal,
    pub unrealized_pnl_idr: Decimal,
    pub realized: RealizedSummary,
    pub total_fees_idr: Decimal,
    pub open_risk_idr: Decimal,
    pub open_risk_percent: Decimal,
}

#[derive(Debug, Clone, Default)]
pub struct SystemView {
    pub mode: Option<Mode>,
    pub started_at: i64,
    pub api_latency_ms: u64,
    pub rate_limit_usage: f64,
    pub market_stream: String,
    pub private_stream: String,
    pub meter: MeterSnapshot,
    pub paused: bool,
    pub kill_switch: bool,
    pub risk_percent: Decimal,
    pub warnings: Vec<String>,
    pub last_error: Option<String>,
    pub scanning: bool,
    pub candle_cache_enabled: bool,
}

#[derive(Debug, Clone, Default)]
pub struct SharedState {
    pub account: AccountView,
    pub system: SystemView,
    pub positions: Vec<PositionView>,
    pub scanner: Vec<ScannerRow>,
    pub orders: Vec<OrderView>,
    pub trades: Vec<TradeView>,
    pub stats: PerformanceStats,
    pub per_pair: BTreeMap<String, PerformanceStats>,
    pub monthly: BTreeMap<String, Decimal>,
    pub equity_curve: Vec<(i64, Decimal)>,
    pub drawdown_curve: Vec<(i64, Decimal)>,
    pub journal: Vec<JournalView>,
    pub backtest: Option<crate::backtest::BacktestReport>,
    pub config_snapshot: BTreeMap<String, String>,
}

impl SharedState {
    pub fn uptime_seconds(&self, now_ms: i64) -> i64 {
        if self.system.started_at == 0 {
            return 0;
        }
        ((now_ms - self.system.started_at) / 1000).max(0)
    }

    pub fn is_high_risk(&self) -> bool {
        self.system.risk_percent > Decimal::new(2, 0)
    }
}

#[derive(Debug, Clone)]
pub enum EngineCommand {
    SetGlobalRisk(Decimal),
    SetCoinRisk { pair: String, risk_percent: Decimal },
    TogglePause,
    EngageKillSwitch,
    ReleaseKillSwitch,
    RefreshNow,
    Shutdown,
}

#[derive(Debug, Clone)]
pub enum EngineEvent {
    Started { mode: Mode },
    Stopped,
    Signal { pair: String, kind: String, message: String },
    OrderPlaced { pair: String, client_order_id: String },
    PositionOpened { pair: String, quantity: Decimal, entry_price: Decimal },
    PositionClosed { pair: String, pnl_idr: Decimal, reason: String },
    Warning(String),
    Error(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uptime_is_computed_from_start_timestamp() {
        let mut state = SharedState::default();
        assert_eq!(state.uptime_seconds(1_000_000), 0);
        state.system.started_at = 1_000_000;
        assert_eq!(state.uptime_seconds(1_060_000), 60);
    }

    #[test]
    fn high_risk_flag_threshold_is_two_perfect() {
        let mut state = SharedState::default();
        state.system.risk_percent = Decimal::new(25, 1);
        assert!(state.is_high_risk());
        state.system.risk_percent = Decimal::new(15, 1);
        assert!(!state.is_high_risk());
    }
}
