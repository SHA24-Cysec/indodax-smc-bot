use std::fmt::Write as _;
use std::sync::Arc;
use std::time::{Duration, Instant};

use reqwest::{Client, Method};
use rust_decimal::Decimal;
use serde::de::DeserializeOwned;

use crate::error::ApiError;
use crate::meter::Meter;
use crate::models::{
    normalize, AccountInfo, CreateOrderRequest, MyTradesResponse, OpenOrder, OrderHistoryResponse, OrderResponse,
};
use crate::public_rest::parse_exchange_error;
use crate::ratelimit::{Quota, RateLimiter};
use crate::signing::Secret;
use crate::time_sync::TimeSync;

#[derive(Debug, Clone, PartialEq)]
pub struct PrivateConfig {
    pub base_url: String,
    pub timeout_ms: u64,
    pub max_retries: u32,
    pub recv_window_ms: i64,
    pub general_requests_per_minute: u32,
    pub orders_per_second_per_pair: u32,
    pub cancels_per_second: u32,
}

impl Default for PrivateConfig {
    fn default() -> Self {
        PrivateConfig {
            base_url: "https://api.indodax.com".to_string(),
            timeout_ms: 10_000,
            max_retries: 2,
            recv_window_ms: 5_000,
            general_requests_per_minute: 300,
            orders_per_second_per_pair: 20,
            cancels_per_second: 30,
        }
    }
}

pub struct PrivateClient {
    http: Client,
    config: PrivateConfig,
    api_key: Secret,
    api_secret: Secret,
    limiter: Arc<RateLimiter>,
    meter: Arc<Meter>,
    time: Arc<TimeSync>,
}

impl std::fmt::Debug for PrivateClient {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PrivateClient")
            .field("base_url", &self.config.base_url)
            .field("api_key", &"***")
            .field("recv_window_ms", &self.config.recv_window_ms)
            .finish()
    }
}

impl PrivateClient {
    pub fn new(
        config: PrivateConfig,
        api_key: Secret,
        api_secret: Secret,
        limiter: Arc<RateLimiter>,
        meter: Arc<Meter>,
        time: Arc<TimeSync>,
    ) -> Result<Self, ApiError> {
        if api_key.is_empty() || api_secret.is_empty() {
            return Err(ApiError::MissingCredentials);
        }
        let http = Client::builder()
            .timeout(Duration::from_millis(config.timeout_ms))
            .user_agent("indodax-smc-bot/1.0")
            .build()?;
        Ok(PrivateClient { http, config, api_key, api_secret, limiter, meter, time })
    }

    pub fn api_key_hint(&self) -> String {
        let raw = String::from_utf8_lossy(self.api_key.expose()).to_string();
        if raw.len() <= 8 {
            return "***".to_string();
        }
        format!("{}***", &raw[..4])
    }

    pub fn time(&self) -> &Arc<TimeSync> {
        &self.time
    }

    pub fn meter(&self) -> Arc<Meter> {
        Arc::clone(&self.meter)
    }

    pub async fn create_order(&self, request: &CreateOrderRequest) -> Result<OrderResponse, ApiError> {
        request.validate()?;
        let scope = format!("private:order:{}", request.symbol.to_ascii_lowercase());
        let quota = Quota::per_second(self.config.orders_per_second_per_pair);
        let params = Vec::new();
        let body = request.to_form_body();
        self.send(Method::POST, "/api/v2/order", &params, Some(body), &scope, quota, false).await
    }

    pub async fn cancel_order(
        &self,
        symbol: &str,
        order_id: Option<&str>,
        orig_client_order_id: Option<&str>,
    ) -> Result<OrderResponse, ApiError> {
        if order_id.is_none() && orig_client_order_id.is_none() {
            return Err(ApiError::Config("cancel order membutuhkan orderId atau origClientOrderId".to_string()));
        }
        let mut params = vec![("symbol".to_string(), symbol.to_string())];
        if let Some(value) = order_id {
            params.push(("orderId".to_string(), value.to_string()));
        }
        if let Some(value) = orig_client_order_id {
            params.push(("origClientOrderId".to_string(), value.to_string()));
        }
        let scope = format!("private:cancel:{}", symbol.to_ascii_lowercase());
        let quota = Quota::per_second(self.config.cancels_per_second);
        self.send(Method::DELETE, "/api/v2/order", &params, None, &scope, quota, false).await
    }

    pub async fn get_order(
        &self,
        symbol: &str,
        order_id: Option<&str>,
        orig_client_order_id: Option<&str>,
    ) -> Result<OrderResponse, ApiError> {
        if order_id.is_none() && orig_client_order_id.is_none() {
            return Err(ApiError::Config("get order membutuhkan orderId atau origClientOrderId".to_string()));
        }
        let mut params = vec![("symbol".to_string(), symbol.to_string())];
        if let Some(value) = order_id {
            params.push(("orderId".to_string(), value.to_string()));
        }
        if let Some(value) = orig_client_order_id {
            params.push(("origClientOrderId".to_string(), value.to_string()));
        }
        self.send(Method::GET, "/api/v2/order", &params, None, "private:order_query", self.general_quota(), true).await
    }

    pub async fn open_orders(&self, symbol: Option<&str>) -> Result<Vec<OpenOrder>, ApiError> {
        let mut params = Vec::new();
        if let Some(value) = symbol {
            params.push(("symbol".to_string(), value.to_string()));
        }
        self.send(Method::GET, "/api/v2/openOrders", &params, None, "private:open_orders", self.general_quota(), true)
            .await
    }

    pub async fn account(&self, omit_zero_balances: bool) -> Result<AccountInfo, ApiError> {
        let params = vec![("omitZeroBalances".to_string(), omit_zero_balances.to_string())];
        self.send(Method::GET, "/api/v2/account", &params, None, "private:account", self.general_quota(), true).await
    }

    pub async fn order_histories(
        &self,
        symbol: &str,
        start_time: Option<i64>,
        end_time: Option<i64>,
        limit: Option<u32>,
    ) -> Result<OrderHistoryResponse, ApiError> {
        let mut params = vec![("symbol".to_string(), symbol.to_string())];
        if let Some(value) = start_time {
            params.push(("startTime".to_string(), value.to_string()));
        }
        if let Some(value) = end_time {
            params.push(("endTime".to_string(), value.to_string()));
        }
        if let Some(value) = limit {
            params.push(("limit".to_string(), value.clamp(10, 1000).to_string()));
        }
        self.send(
            Method::GET,
            "/api/v2/order/histories",
            &params,
            None,
            "private:order_histories",
            self.general_quota(),
            true,
        )
        .await
    }

    pub async fn my_trades(
        &self,
        symbol: &str,
        start_time: Option<i64>,
        end_time: Option<i64>,
        limit: Option<u32>,
    ) -> Result<MyTradesResponse, ApiError> {
        let mut params = vec![("symbol".to_string(), symbol.to_string())];
        if let Some(value) = start_time {
            params.push(("startTime".to_string(), value.to_string()));
        }
        if let Some(value) = end_time {
            params.push(("endTime".to_string(), value.to_string()));
        }
        if let Some(value) = limit {
            params.push(("limit".to_string(), value.clamp(10, 1000).to_string()));
        }
        self.send(Method::GET, "/api/v2/myTrades", &params, None, "private:my_trades", self.general_quota(), true).await
    }

    fn general_quota(&self) -> Quota {
        Quota::per_minute(self.config.general_requests_per_minute.min(300))
    }

    #[allow(clippy::too_many_arguments)]
    async fn send<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        params: &[(String, String)],
        body: Option<String>,
        scope: &str,
        quota: Quota,
        retry: bool,
    ) -> Result<T, ApiError> {
        let mut attempt = 0_u32;
        loop {
            self.limiter.acquire(scope, quota).await?;
            let timestamp = self.time.now_ms().to_string();
            let recv_window = self.config.recv_window_ms.to_string();
            let mut signed_params = params.to_vec();
            signed_params.push(("timestamp".to_string(), timestamp));
            signed_params.push(("recvWindow".to_string(), recv_window));

            let (query, payload) = match method {
                Method::POST => (String::new(), body.clone().unwrap_or_default()),
                _ => (encode_pairs(&signed_params), String::new()),
            };
            let signed_payload = format!("{query}{payload}");
            let signature = self.api_secret.hmac_sha256_hex(signed_payload.as_bytes());
            if signature.is_empty() {
                return Err(ApiError::Config("secret key tidak dapat dipakai untuk HMAC".to_string()));
            }

            let url = if query.is_empty() {
                format!("{}{}", self.config.base_url, path)
            } else {
                format!("{}{}?{}", self.config.base_url, path, query)
            };

            let mut request = self
                .http
                .request(method.clone(), url)
                .header("Accept", "application/json")
                .header("X-APIKEY", String::from_utf8_lossy(self.api_key.expose()).to_string())
                .header("Sign", signature);

            if method == Method::POST {
                request = request.header("Content-Type", "application/x-www-form-urlencoded").body(payload.clone());
            }

            let started = Instant::now();
            let outcome = request.send().await;
            match outcome {
                Ok(response) => {
                    let status = response.status();
                    let bytes = response.bytes().await?;
                    self.meter.record_request(bytes.len() as u64, signed_payload.len() as u64, started.elapsed());
                    if !status.is_success() {
                        if let Some((code, message)) = parse_exchange_error(&bytes) {
                            let kind = crate::error::ExchangeCode::from_i64(code);
                            if kind.is_retryable() && retry && attempt < self.config.max_retries {
                                attempt += 1;
                                crate::public_rest::retry_delay(attempt).await;
                                continue;
                            }
                            return Err(ApiError::Exchange { code, message });
                        }
                        return Err(ApiError::Data(format!("status HTTP {status} pada {path}")));
                    }
                    return serde_json::from_slice(&bytes).map_err(ApiError::Json);
                }
                Err(error) => {
                    self.meter.record_request(0, signed_payload.len() as u64, started.elapsed());
                    if retry && attempt < self.config.max_retries && (error.is_timeout() || error.is_connect()) {
                        attempt += 1;
                        crate::public_rest::retry_delay(attempt).await;
                        continue;
                    }
                    return Err(ApiError::Http(error));
                }
            }
        }
    }

    pub async fn cancel_by_client_id(&self, symbol: &str, client_order_id: &str) -> Result<OrderResponse, ApiError> {
        self.cancel_order(symbol, None, Some(client_order_id)).await
    }

    pub fn quantize_quantity(quantity: Decimal, step: Decimal) -> Decimal {
        quantize_floor(quantity, step)
    }

    pub fn quantize_price(price: Decimal, step: Decimal) -> Decimal {
        quantize_nearest(price, step)
    }
}

pub fn quantize_floor(value: Decimal, step: Decimal) -> Decimal {
    if step <= Decimal::ZERO {
        return value;
    }
    let steps = (value / step).floor();
    steps * step
}

pub fn quantize_nearest(value: Decimal, step: Decimal) -> Decimal {
    if step <= Decimal::ZERO {
        return value;
    }
    let ratio = value / step;
    let rounded = ratio.round_dp_with_strategy(0, rust_decimal::RoundingStrategy::MidpointAwayFromZero);
    rounded * step
}

pub fn encode_pairs(pairs: &[(String, String)]) -> String {
    let mut output = String::new();
    for (index, (key, value)) in pairs.iter().enumerate() {
        if index > 0 {
            output.push('&');
        }
        let _ = write!(output, "{key}={value}");
    }
    output
}

pub fn format_decimal(value: Decimal) -> String {
    normalize(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quantizes_quantity_downwards_to_step() {
        let step = Decimal::new(1, 8);
        let value = Decimal::new(1_234_567_891, 9);
        assert_eq!(quantize_floor(value, step), Decimal::new(123_456_789, 8));
    }

    #[test]
    fn quantizes_integer_step() {
        let step = Decimal::ONE;
        assert_eq!(quantize_floor(Decimal::new(9_999, 1), step), Decimal::from(999));
    }

    #[test]
    fn quantizes_price_to_nearest_tick() {
        let step = Decimal::from(1000);
        assert_eq!(quantize_nearest(Decimal::from(1_234_600), step), Decimal::from(1_235_000));
        assert_eq!(quantize_nearest(Decimal::from(1_234_400), step), Decimal::from(1_234_000));
    }

    #[test]
    fn zero_step_is_ignored() {
        assert_eq!(quantize_floor(Decimal::new(5, 1), Decimal::ZERO), Decimal::new(5, 1));
        assert_eq!(quantize_nearest(Decimal::new(5, 1), Decimal::ZERO), Decimal::new(5, 1));
    }

    #[test]
    fn encodes_query_pairs_in_order() {
        let pairs = vec![("symbol".to_string(), "btcidr".to_string()), ("orderId".to_string(), "42".to_string())];
        assert_eq!(encode_pairs(&pairs), "symbol=btcidr&orderId=42");
    }

    #[test]
    fn signature_string_concatenates_query_and_body() {
        let query = "symbol=btcidr&";
        let body = "side=BUY";
        assert_eq!(format!("{query}{body}"), "symbol=btcidr&side=BUY");
    }

    #[test]
    fn client_debug_never_reveals_secret() {
        let config = PrivateConfig::default();
        let client = PrivateClient::new(
            config,
            Secret::new("kunci"),
            Secret::new("rahasia"),
            Arc::new(RateLimiter::new()),
            Arc::new(Meter::new()),
            Arc::new(TimeSync::new()),
        )
        .expect("klien");
        let debug = format!("{client:?}");
        assert!(!debug.contains("rahasia"));
        assert!(debug.contains("***"));
    }

    #[test]
    fn empty_credentials_are_rejected() {
        let result = PrivateClient::new(
            PrivateConfig::default(),
            Secret::new(""),
            Secret::new(""),
            Arc::new(RateLimiter::new()),
            Arc::new(Meter::new()),
            Arc::new(TimeSync::new()),
        );
        assert!(matches!(result, Err(ApiError::MissingCredentials)));
    }
}
