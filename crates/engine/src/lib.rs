pub mod backtest;
pub mod broker;
pub mod config;
pub mod error;
pub mod instrument;
pub mod market;
pub mod monitor;
pub mod runner;
pub mod state;
pub mod stats;

pub use backtest::{export_csv, run_backtest, BacktestReport, BacktestRequest, BacktestTrade};
pub use broker::{Broker, FillEvent, LiveBroker, PaperBroker, PlacedOrder};
pub use config::{EngineConfig, ExecutionConfig, MarketCacheConfig, ScannerConfig};
pub use error::EngineError;
pub use market::{MarketData, PairMeta};
pub use monitor::{ExitAction, MonitorConfig, MonitoredPosition};
pub use runner::{now_ms, EngineDependencies, TradingEngine};
pub use state::{
    AccountView, EngineCommand, EngineEvent, JournalView, OrderView, PositionView, ScannerRow, SharedState, SystemView,
    TradeView,
};
pub use stats::{compute_stats, CompletedTrade, PerformanceStats};
