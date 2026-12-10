use thiserror::Error;

#[derive(Debug, Error)]
pub enum StorageError {
    #[error("kesalahan basis data: {0}")]
    Sql(#[from] rusqlite::Error),
    #[error("kesalahan berkas: {0}")]
    Io(#[from] std::io::Error),
    #[error("berkas basis data milik mode {owner}, bukan mode {requested}")]
    ModeMismatch { owner: String, requested: String },
    #[error("berkas basis data tidak memiliki penanda mode, tolak dibuka")]
    MissingMode,
    #[error("data tidak ditemukan: {0}")]
    NotFound(String),
    #[error("data rusak: {0}")]
    Corrupt(String),
    #[error("operasi tidak diizinkan pada mode {0}")]
    Forbidden(String),
}
