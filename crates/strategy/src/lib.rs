pub mod config;
pub mod strategy;

pub use config::{EntryMode, PartialTakeProfit, StrategyConfig, TrailingConfig};
pub use strategy::{
    BullishSetup, EntryIntent, EntryUpdate, ExitSignal, SmcStrategy, StrategyError, StrategySnapshot, StrategyStatus,
};
