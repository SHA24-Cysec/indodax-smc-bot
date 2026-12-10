use std::sync::Arc;
use std::time::{Duration, Instant};

use reqwest::Client;
use serde::de::DeserializeOwned;

use crate::error::ApiError;
use crate::meter::Meter;
use crate::models::{DepthSnapshot, HistoryRow, PairInfo, PriceIncrements, ServerTime, Summaries, TickerAll};
use crate::ratelimit::{Quota, RateLimiter};

#[derive(Debug, Clone, PartialEq)]
pub struct PublicConfig {
    pub base_url: String,
    pub timeout_ms: u64,
    pub max_retries: u32,
    pub requests_per_minute: u32,
}

impl Default for PublicConfig {
    fn default() -> Self {
        PublicConfig {
            base_url: "https://indodax.com".to_string(),
            timeout_ms: 15_000,
            max_retries: 3,
            requests_per_minute: 150,
        }
    }
}

#[derive(Debug)]
pub struct PublicClient {
    http: Client,
    config: PublicConfig,
    limiter: Arc<RateLimiter>,
    meter: Arc<Meter>,
    quota: Quota,
}

impl PublicClient {
    pub fn new(config: PublicConfig, limiter: Arc<RateLimiter>, meter: Arc<Meter>) -> Result<Self, ApiError> {
        let http = Client::builder()
            .timeout(Duration::from_millis(config.timeout_ms))
            .user_agent("indodax-smc-bot/1.0")
            .build()?;
        let quota = Quota::per_minute(config.requests_per_minute.min(180));
        Ok(PublicClient { http, config, limiter, meter, quota })
    }

    pub fn meter(&self) -> Arc<Meter> {
        Arc::clone(&self.meter)
    }

    pub fn limiter(&self) -> Arc<RateLimiter> {
        Arc::clone(&self.limiter)
    }

    pub fn base_url(&self) -> &str {
        &self.config.base_url
    }

    async fn get_json<T: DeserializeOwned>(
        &self,
        path: &str,
        query: &[(&str, String)],
        scope: &str,
    ) -> Result<T, ApiError> {
        let mut attempt = 0_u32;
        loop {
            self.limiter.acquire(scope, self.quota).await?;
            let started = Instant::now();
            let mut request = self.http.get(format!("{}{}", self.config.base_url, path));
            if !query.is_empty() {
                let pairs: Vec<(&str, &str)> = query.iter().map(|(key, value)| (*key, value.as_str())).collect();
                request = request.query(&pairs);
            }
            let result = request.send().await;
            match result {
                Ok(response) => {
                    let status = response.status();
                    let bytes = response.bytes().await?;
                    let elapsed = started.elapsed();
                    self.meter.record_request(bytes.len() as u64, 0, elapsed);
                    if !status.is_success() {
                        if let Some(error) = parse_exchange_error(&bytes) {
                            let retryable = crate::error::ExchangeCode::from_i64(error.0).is_retryable();
                            if retryable && attempt < self.config.max_retries {
                                attempt += 1;
                                retry_delay(attempt).await;
                                continue;
                            }
                            return Err(ApiError::Exchange { code: error.0, message: error.1 });
                        }
                        return Err(ApiError::Data(format!("status HTTP {status} pada {path}")));
                    }
                    let parsed: T = serde_json::from_slice(&bytes)?;
                    return Ok(parsed);
                }
                Err(error) => {
                    self.meter.record_request(0, 0, started.elapsed());
                    if attempt < self.config.max_retries && (error.is_timeout() || error.is_connect()) {
                        attempt += 1;
                        retry_delay(attempt).await;
                        continue;
                    }
                    return Err(ApiError::Http(error));
                }
            }
        }
    }

    pub async fn server_time(&self) -> Result<ServerTime, ApiError> {
        self.get_json("/api/server_time", &[], "public:server_time").await
    }

    pub async fn pairs(&self) -> Result<Vec<PairInfo>, ApiError> {
        self.get_json("/api/pairs", &[], "public:pairs").await
    }

    pub async fn price_increments(&self) -> Result<PriceIncrements, ApiError> {
        self.get_json("/api/price_increments", &[], "public:increments").await
    }

    pub async fn summaries(&self) -> Result<Summaries, ApiError> {
        self.get_json("/api/summaries", &[], "public:summaries").await
    }

    pub async fn ticker_all(&self) -> Result<TickerAll, ApiError> {
        self.get_json("/api/ticker_all", &[], "public:ticker_all").await
    }

    pub async fn depth(&self, pair: &str) -> Result<DepthSnapshot, ApiError> {
        let path = format!("/api/depth/{}", pair.to_ascii_lowercase());
        self.get_json(&path, &[], "public:depth").await
    }

    pub async fn history_v2(
        &self,
        symbol: &str,
        timeframe: &str,
        from: i64,
        to: i64,
    ) -> Result<Vec<HistoryRow>, ApiError> {
        let query = vec![
            ("from", from.to_string()),
            ("to", to.to_string()),
            ("tf", timeframe.to_string()),
            ("symbol", symbol.to_ascii_uppercase()),
        ];
        self.get_json("/tradingview/history_v2", &query, "public:history").await
    }
}

pub fn parse_exchange_error(bytes: &[u8]) -> Option<(i64, String)> {
    let value: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    let code = value.get("code")?.as_i64()?;
    let message = value
        .get("msg")
        .or_else(|| value.get("message"))
        .and_then(|item| item.as_str())
        .unwrap_or("tanpa pesan")
        .to_string();
    Some((code, message))
}

pub async fn retry_delay(attempt: u32) {
    let factor = 2_u64.pow(attempt.min(6));
    tokio::time::sleep(Duration::from_millis(250 * factor)).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_documented_error_body() {
        let body = br#"{"code": -1121, "msg": "Invalid Symbol"}"#;
        assert_eq!(parse_exchange_error(body), Some((-1121, "Invalid Symbol".to_string())));
    }

    #[test]
    fn returns_none_for_non_error_payload() {
        assert!(parse_exchange_error(br#"[{"id": "btcidr"}]"#).is_none());
    }

    #[test]
    fn default_configuration_is_conservative() {
        let config = PublicConfig::default();
        assert!(config.requests_per_minute <= 180);
        assert_eq!(config.base_url, "https://indodax.com");
    }
}
