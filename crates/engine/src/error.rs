use thiserror::Error;

#[derive(Debug, Error)]
pub enum EngineError {
    #[error("kesalahan API: {0}")]
    Api(#[from] indodax_api::ApiError),
    #[error("kesalahan penyimpanan: {0}")]
    Storage(#[from] indodax_storage::StorageError),
    #[error("kesalahan strategi: {0}")]
    Strategy(#[from] indodax_strategy::StrategyError),
    #[error("kesalahan risiko: {0}")]
    Risk(#[from] indodax_risk::RiskError),
    #[error("kesalahan SMC: {0}")]
    Smc(#[from] indodax_smc::SmcError),
    #[error("konfigurasi tidak valid: {0}")]
    Config(String),
    #[error("instrumen belum dimuat untuk pair {0}")]
    UnknownPair(String),
    #[error("kuantitas tidak valid untuk pair {0}")]
    InvalidQuantity(String),
    #[error("kunci API tidak tersedia untuk mode live")]
    MissingCredentials,
    #[error("bot dihentikan oleh kill switch")]
    KillSwitch,
    #[error("data pasar untuk pair {0} belum tersedia")]
    NoMarketData(String),
    #[error("kesalahan format waktu: {0}")]
    Time(String),
}
