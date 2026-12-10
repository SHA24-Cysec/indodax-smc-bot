pub mod error;
pub mod meter;
pub mod models;
pub mod private_rest;
pub mod public_rest;
pub mod ratelimit;
pub mod signing;
pub mod time_sync;
pub mod ws_market;
pub mod ws_private;

pub use error::{ApiError, ExchangeCode};
pub use meter::{Meter, MeterSnapshot};
pub use models::*;
pub use private_rest::{PrivateClient, PrivateConfig};
pub use public_rest::{PublicClient, PublicConfig};
pub use ratelimit::{Quota, RateLimiter};
pub use signing::{hmac_sha256_hex, hmac_sha512_hex, Secret};
pub use time_sync::TimeSync;
pub use ws_market::{MarketEvent, MarketStream, MarketStreamConfig};
pub use ws_private::{OrderUpdate, PrivateEvent, PrivateStream, PrivateStreamConfig, PrivateTokenClient};

pub const ATTRIBUTION_EXCHANGE: &str =
    "Data dan endpoint milik Indodax. Dokumentasi resmi: https://github.com/btcid/indodax-official-api-docs";
