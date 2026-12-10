use thiserror::Error;

#[derive(Debug, Error)]
pub enum AppError {
    #[error("kesalahan konfigurasi: {0}")]
    Config(String),
    #[error("kesalahan API: {0}")]
    Api(#[from] indodax_api::ApiError),
    #[error("kesalahan penyimpanan: {0}")]
    Storage(#[from] indodax_storage::StorageError),
    #[error("kesalahan engine: {0}")]
    Engine(#[from] indodax_engine::EngineError),
    #[error("kunci API belum tersedia untuk mode live")]
    LiveCredentialsMissing,
    #[error("mode live belum dikonfirmasi")]
    LiveNotConfirmed,
}
