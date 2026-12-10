use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExchangeCode {
    InvalidTimestamp,
    InvalidSignature,
    TooManyRequests,
    MarketSuspended,
    OrderRejected,
    AccessDenied,
    ParameterInvalid,
    TradingRule,
    QuantityInvalid,
    OrderNotFound,
    InvalidSymbol,
    InternalError,
    Other(i64),
}

impl ExchangeCode {
    pub fn from_i64(code: i64) -> Self {
        match code {
            -1021 => Self::InvalidTimestamp,
            -1022 => Self::InvalidSignature,
            -1003 => Self::TooManyRequests,
            -1016 => Self::MarketSuspended,
            -2010 => Self::OrderRejected,
            -2015 => Self::AccessDenied,
            -1102 => Self::ParameterInvalid,
            -1111 => Self::QuantityInvalid,
            -1130 => Self::TradingRule,
            -2013 | 1112 => Self::OrderNotFound,
            -1121 => Self::InvalidSymbol,
            -1001 => Self::InternalError,
            other => Self::Other(other),
        }
    }

    pub fn is_retryable(self) -> bool {
        matches!(self, Self::TooManyRequests | Self::InternalError | Self::Other(-1000))
    }

    pub fn is_fatal_for_coin(self) -> bool {
        matches!(self, Self::MarketSuspended | Self::InvalidSymbol)
    }

    pub fn is_credential_problem(self) -> bool {
        matches!(self, Self::InvalidSignature | Self::AccessDenied)
    }
}

#[derive(Debug, Error)]
pub enum ApiError {
    #[error("kesalahan jaringan: {0}")]
    Http(#[from] reqwest::Error),
    #[error("kesalahan websocket: {0}")]
    WebSocket(String),
    #[error("kesalahan penguraian JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("bursa menolak permintaan dengan kode {code}: {message}")]
    Exchange { code: i64, message: String },
    #[error("batas laju untuk {scope} tidak terpenuhi dalam batas waktu tunggu")]
    RateLimited { scope: String },
    #[error("konfigurasi tidak valid: {0}")]
    Config(String),
    #[error("kredensial API tidak tersedia pada mode ini")]
    MissingCredentials,
    #[error("kesalahan berkas: {0}")]
    Io(#[from] std::io::Error),
    #[error("data bursa tidak lengkap: {0}")]
    Data(String),
    #[error("koneksi websocket terputus: {0}")]
    Disconnected(String),
}

impl ApiError {
    pub fn exchange_code(&self) -> Option<ExchangeCode> {
        match self {
            ApiError::Exchange { code, .. } => Some(ExchangeCode::from_i64(*code)),
            _ => None,
        }
    }

    pub fn is_retryable(&self) -> bool {
        match self {
            ApiError::Http(err) => err.is_timeout() || err.is_connect() || err.is_request(),
            ApiError::Disconnected(_) => true,
            other => other.exchange_code().map(ExchangeCode::is_retryable).unwrap_or(false),
        }
    }
}

impl From<(i64, String)> for ApiError {
    fn from(value: (i64, String)) -> Self {
        ApiError::Exchange { code: value.0, message: value.1 }
    }
}
