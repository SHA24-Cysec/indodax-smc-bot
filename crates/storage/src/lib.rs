pub mod backtest;
pub mod db;
pub mod error;
pub mod market_cache;
pub mod mode;
pub mod models;
pub mod repo;

pub use db::{Database, SCHEMA_VERSION};
pub use error::StorageError;
pub use market_cache::MarketCache;
pub use mode::Mode;
pub use models::*;

pub fn decimal_text(value: rust_decimal::Decimal) -> String {
    value.normalize().to_string()
}

pub fn parse_decimal(text: &str) -> rust_decimal::Decimal {
    text.parse::<rust_decimal::Decimal>().unwrap_or(rust_decimal::Decimal::ZERO)
}
