pub mod config;
pub mod portfolio;
pub mod sizing;

pub use config::{Instrument, RiskConfig};
pub use portfolio::{OpenRisk, PortfolioState, RiskGuard};
pub use sizing::{PositionSize, SizingInput, SizingOutcome};

use thiserror::Error;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum RiskError {
    #[error("harga entry harus lebih besar dari stop loss")]
    InvalidStopDistance,
    #[error("ekuitas tidak positif")]
    InvalidEquity,
    #[error("persentase risiko tidak valid: {0}")]
    InvalidRiskPercent(String),
    #[error("nilai order di bawah minimum bursa: {value} < {minimum}")]
    BelowMinimum { value: String, minimum: String },
    #[error("saldo IDR bebas tidak cukup: butuh {required}, tersedia {available}")]
    InsufficientBalance { required: String, available: String },
    #[error("kuantitas menjadi nol setelah pembulatan presisi")]
    QuantityTooSmall,
    #[error("spesifikasi instrumen tidak lengkap: {0}")]
    InvalidInstrument(String),
}

pub const HIGH_RISK_WARNING_PERCENT: &str = "2.0";
