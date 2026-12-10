use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use reqwest::Client;
use rust_decimal::Decimal;
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;

use crate::error::ApiError;
use crate::meter::Meter;
use crate::models::{de_optional_decimal, de_string_from_any};
use crate::signing::Secret;

#[derive(PartialEq, Debug, Clone)]
pub struct PrivateStreamConfig {
    pub token_url: String,
    pub ws_url: String,
    pub ping_interval_ms: u64,
    pub reconnect_min_ms: u64,
    pub reconnect_max_ms: u64,
    pub connect_timeout_ms: u64,
}

impl Default for PrivateStreamConfig {
    fn default() -> Self {
        PrivateStreamConfig {
            token_url: "https://indodax.com/api/private_ws/v1/generate_token".to_string(),
            ws_url: "wss://pws.indodax.com/ws/?cf_ws_frame_ping_pong=true".to_string(),
            ping_interval_ms: 25_000,
            reconnect_min_ms: 1_000,
            reconnect_max_ms: 30_000,
            connect_timeout_ms: 10_000,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FillInformation {
    #[serde(default)]
    pub participant: Option<String>,
    #[serde(default, deserialize_with = "de_optional_decimal")]
    pub filled_qty: Option<Decimal>,
    #[serde(default, deserialize_with = "de_optional_decimal")]
    pub qty: Option<Decimal>,
    #[serde(default)]
    pub fee_asset: Option<String>,
    #[serde(default, deserialize_with = "de_optional_decimal")]
    pub fee_rate: Option<Decimal>,
    #[serde(default, deserialize_with = "de_optional_decimal")]
    pub fee: Option<Decimal>,
    #[serde(default)]
    pub tax_asset: Option<String>,
    #[serde(default, deserialize_with = "de_optional_decimal")]
    pub tax_rate: Option<Decimal>,
    #[serde(default, deserialize_with = "de_optional_decimal")]
    pub tax: Option<Decimal>,
    #[serde(default)]
    pub clearing_asset: Option<String>,
    #[serde(default, deserialize_with = "de_optional_decimal")]
    pub clearing_rate: Option<Decimal>,
    #[serde(default, deserialize_with = "de_optional_decimal")]
    pub clearing: Option<Decimal>,
}

impl FillInformation {
    pub fn total_cost(&self) -> Decimal {
        self.fee.unwrap_or(Decimal::ZERO) + self.tax.unwrap_or(Decimal::ZERO) + self.clearing.unwrap_or(Decimal::ZERO)
    }

    pub fn is_maker(&self) -> bool {
        self.participant.as_deref().map(|value| value.eq_ignore_ascii_case("MAKER")).unwrap_or(false)
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrderPayload {
    #[serde(deserialize_with = "de_string_from_any")]
    pub order_id: String,
    #[serde(default)]
    pub trade_id: Option<String>,
    #[serde(default)]
    pub symbol: String,
    #[serde(default)]
    pub side: Option<String>,
    #[serde(default, deserialize_with = "de_optional_decimal")]
    pub orig_qty: Option<Decimal>,
    #[serde(default, deserialize_with = "de_optional_decimal")]
    pub unfilled_qty: Option<Decimal>,
    #[serde(default, deserialize_with = "de_optional_decimal")]
    pub executed_qty: Option<Decimal>,
    #[serde(default, deserialize_with = "de_optional_decimal")]
    pub price: Option<Decimal>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub transaction_time: Option<i64>,
    #[serde(default)]
    pub client_order_id: Option<String>,
    #[serde(default)]
    pub fill_information: Option<FillInformation>,
    #[serde(default)]
    pub cancel_reason: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct OrderUpdate {
    #[serde(default)]
    pub event_type: String,
    pub order: OrderPayload,
}

#[derive(Debug, Clone)]
pub enum PrivateEvent {
    Connected,
    Authenticated,
    Subscribed { channel: String },
    OrderUpdate(Box<OrderUpdate>),
    Disconnected { reason: String },
    Failure(String),
}

#[derive(Debug, Clone)]
pub struct PrivateToken {
    pub conn_token: String,
    pub channel: String,
}

pub struct PrivateTokenClient {
    http: Client,
    config: PrivateStreamConfig,
    key: Secret,
    secret: Secret,
    meter: Arc<Meter>,
}

impl PrivateTokenClient {
    pub fn new(config: PrivateStreamConfig, key: Secret, secret: Secret, meter: Arc<Meter>) -> Result<Self, ApiError> {
        if key.is_empty() || secret.is_empty() {
            return Err(ApiError::MissingCredentials);
        }
        let http = Client::builder()
            .timeout(Duration::from_millis(config.connect_timeout_ms))
            .user_agent("indodax-smc-bot/1.0")
            .build()?;
        Ok(PrivateTokenClient { http, config, key, secret, meter })
    }

    pub async fn generate(&self) -> Result<PrivateToken, ApiError> {
        let key_text = String::from_utf8_lossy(self.key.expose()).to_string();
        let body = format!("client=tapi&tapi_key={key_text}");
        let signature = self.secret.hmac_sha512_hex(body.as_bytes());
        if signature.is_empty() {
            return Err(ApiError::Config("secret key tidak dapat dipakai untuk HMAC-SHA512".to_string()));
        }
        let response = self
            .http
            .post(&self.config.token_url)
            .header("Content-Type", "application/x-www-form-urlencoded")
            .header("Sign", signature)
            .body(body.clone())
            .send()
            .await?;
        let bytes = response.bytes().await?;
        self.meter.record_request(bytes.len() as u64, body.len() as u64, Duration::from_millis(0));
        let value: Value = serde_json::from_slice(&bytes)?;
        let success = value.get("success").and_then(Value::as_i64).unwrap_or(0);
        if success != 1 {
            let error = value
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("gagal membuat token websocket privat")
                .to_string();
            return Err(ApiError::Data(error));
        }
        let conn_token = value
            .get("return")
            .and_then(|inner| inner.get("connToken"))
            .and_then(Value::as_str)
            .ok_or_else(|| ApiError::Data("connToken tidak ada pada respons".to_string()))?
            .to_string();
        let channel = value
            .get("return")
            .and_then(|inner| inner.get("channel"))
            .and_then(Value::as_str)
            .ok_or_else(|| ApiError::Data("channel privat tidak ada pada respons".to_string()))?
            .to_string();
        Ok(PrivateToken { conn_token, channel })
    }
}

pub struct PrivateStream {
    shutdown: mpsc::Sender<()>,
}

impl PrivateStream {
    pub fn start(
        config: PrivateStreamConfig,
        tokens: Arc<PrivateTokenClient>,
        meter: Arc<Meter>,
    ) -> (Self, mpsc::Receiver<PrivateEvent>) {
        let (event_tx, event_rx) = mpsc::channel(512);
        let (shutdown_tx, shutdown_rx) = mpsc::channel(1);
        tokio::spawn(supervisor(config, tokens, meter, event_tx, shutdown_rx));
        (PrivateStream { shutdown: shutdown_tx }, event_rx)
    }

    pub async fn stop(&self) {
        let _ = self.shutdown.send(()).await;
    }
}

async fn supervisor(
    config: PrivateStreamConfig,
    tokens: Arc<PrivateTokenClient>,
    meter: Arc<Meter>,
    events: mpsc::Sender<PrivateEvent>,
    mut shutdown: mpsc::Receiver<()>,
) {
    let mut backoff = config.reconnect_min_ms;
    loop {
        let token = match tokens.generate().await {
            Ok(value) => value,
            Err(error) => {
                let _ = events.send(PrivateEvent::Failure(format!("gagal membuat token: {error}"))).await;
                tokio::time::sleep(Duration::from_millis(backoff)).await;
                backoff = (backoff * 2).min(config.reconnect_max_ms);
                continue;
            }
        };
        let connection = tokio::time::timeout(
            Duration::from_millis(config.connect_timeout_ms),
            tokio_tungstenite::connect_async(config.ws_url.clone()),
        )
        .await;
        let socket = match connection {
            Ok(Ok((socket, _))) => socket,
            Ok(Err(error)) => {
                let _ = events.send(PrivateEvent::Failure(format!("gagal terhubung: {error}"))).await;
                tokio::time::sleep(Duration::from_millis(backoff)).await;
                backoff = (backoff * 2).min(config.reconnect_max_ms);
                continue;
            }
            Err(_) => {
                let _ =
                    events.send(PrivateEvent::Failure("waktu habis menghubungi websocket privat".to_string())).await;
                tokio::time::sleep(Duration::from_millis(backoff)).await;
                backoff = (backoff * 2).min(config.reconnect_max_ms);
                continue;
            }
        };
        backoff = config.reconnect_min_ms;
        let _ = events.send(PrivateEvent::Connected).await;
        let reason = session(socket, &config, &meter, &events, &mut shutdown, &token).await;
        let _ = events.send(PrivateEvent::Disconnected { reason }).await;
        tokio::time::sleep(Duration::from_millis(backoff)).await;
    }
}

async fn session(
    mut socket: tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
    config: &PrivateStreamConfig,
    meter: &Arc<Meter>,
    events: &mpsc::Sender<PrivateEvent>,
    shutdown: &mut mpsc::Receiver<()>,
    token: &PrivateToken,
) -> String {
    let auth = json!({"connect": {"token": token.conn_token}, "id": 1}).to_string();
    meter.record_websocket_frame(0, auth.len() as u64);
    if let Err(error) = socket.send(Message::Text(auth.into())).await {
        return format!("gagal autentikasi: {error}");
    }
    let subscribe = json!({"subscribe": {"channel": token.channel}, "id": 2}).to_string();
    meter.record_websocket_frame(0, subscribe.len() as u64);
    if let Err(error) = socket.send(Message::Text(subscribe.into())).await {
        return format!("gagal berlangganan kanal privat: {error}");
    }

    let mut ping = tokio::time::interval(Duration::from_millis(config.ping_interval_ms));
    ping.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    loop {
        tokio::select! {
            _ = shutdown.recv() => {
                let _ = socket.close(None).await;
                return "diminta berhenti".to_string();
            }
            incoming = socket.next() => {
                match incoming {
                    Some(Ok(Message::Text(text))) => {
                        meter.record_websocket_frame(text.len() as u64, 0);
                        for event in parse_private_message(&text) {
                            if events.send(event).await.is_err() {
                                return "penerima event berhenti".to_string();
                            }
                        }
                    }
                    Some(Ok(Message::Ping(payload))) => {
                        let _ = socket.send(Message::Pong(payload)).await;
                    }
                    Some(Ok(Message::Close(frame))) => return format!("server menutup koneksi: {frame:?}"),
                    Some(Ok(_)) => {}
                    Some(Err(error)) => return format!("galat baca: {error}"),
                    None => return "stream privat berakhir".to_string(),
                }
            }
            _ = ping.tick() => {
                let payload = json!({}).to_string();
                meter.record_websocket_frame(0, payload.len() as u64);
                if let Err(error) = socket.send(Message::Text(payload.into())).await {
                    return format!("gagal mengirim ping: {error}");
                }
            }
        }
    }
}

pub fn parse_private_message(text: &str) -> Vec<PrivateEvent> {
    let mut events = Vec::new();
    let value: Value = match serde_json::from_str(text) {
        Ok(value) => value,
        Err(_) => return events,
    };

    if let Some(connect) = value.get("connect") {
        if connect.get("client").is_some() {
            events.push(PrivateEvent::Authenticated);
        }
        return events;
    }
    if let Some(error) = value.get("error") {
        events.push(PrivateEvent::Failure(format!("galat websocket privat: {error}")));
        return events;
    }
    if let Some(push) = value.get("push") {
        let channel = push.get("channel").and_then(Value::as_str).unwrap_or_default().to_string();
        if let Some(items) = push.get("pub").and_then(|inner| inner.get("data")).and_then(Value::as_array) {
            for item in items {
                match serde_json::from_value::<OrderUpdate>(item.clone()) {
                    Ok(update) => events.push(PrivateEvent::OrderUpdate(Box::new(update))),
                    Err(error) => events.push(PrivateEvent::Failure(format!("payload order tidak dikenali: {error}"))),
                }
            }
        } else {
            events.push(PrivateEvent::Subscribed { channel });
        }
        return events;
    }
    if let Some(subscribe) = value.get("subscribe") {
        let channel = subscribe.get("channel").and_then(Value::as_str).unwrap_or_default().to_string();
        events.push(PrivateEvent::Subscribed { channel });
    }
    events
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_new_order_event() {
        let text = r#"{
          "push": {"channel": "pws:#c12d3ca099785ede15c37c9b7642ab89d19bc96e", "pub": {"data": [
            {"eventType": "order_update", "order": {
              "orderId": "aaveidr-limit-3397", "symbol": "aaveidr", "side": "BUY",
              "origQty": "0.00996909", "unfilledQty": "0.00996909", "executedQty": "0",
              "price": "2000000", "description": "AAVE/IDR", "status": "NEW",
              "transactionTime": 1705635775203, "clientOrderId": "lendidr-limit-3397"
            }}
          ]}}
        }"#;
        let events = parse_private_message(text);
        match &events[0] {
            PrivateEvent::OrderUpdate(update) => {
                assert_eq!(update.order.status, "NEW");
                assert_eq!(update.order.order_id, "aaveidr-limit-3397");
                assert_eq!(update.order.price, Some(Decimal::from(2_000_000)));
                assert!(update.order.fill_information.is_none());
            }
            other => panic!("event tak terduga: {other:?}"),
        }
    }

    #[test]
    fn parses_fill_event_with_all_fee_components() {
        let text = r#"{"push": {"channel": "pws:#x", "pub": {"data": [{"eventType": "order_update", "order": {
            "orderId": "aaveidr-limit-13525", "tradeId": "72057594037968281", "symbol": "aaveidr",
            "side": "BUY", "origQty": "0.0046462", "unfilledQty": "0", "executedQty": "0.0046462",
            "price": "4289899", "description": "AAVE/IDR", "status": "FILL",
            "transactionTime": 1734490232679,
            "fillInformation": {"participant": "TAKER", "filledQty": "0.0046462", "qty": "0.0046462",
              "feeAsset": "idr", "feeRate": 0.002, "fee": "39", "taxAsset": "idr", "taxRate": 0.0012,
              "tax": "23", "clearingAsset": "idr", "clearingRate": 2.22E-4, "clearing": "4"},
            "clientOrderId": "lendidr-limit-13525"}}]}}}"#;
        let events = parse_private_message(text);
        match &events[0] {
            PrivateEvent::OrderUpdate(update) => {
                let fill = update.order.fill_information.as_ref().expect("fill");
                assert!(!fill.is_maker());
                assert_eq!(fill.total_cost(), Decimal::from(66));
                assert_eq!(fill.fee_rate, Some(Decimal::new(2, 3)));
                assert_eq!(fill.clearing_rate, Some(Decimal::new(222, 6)));
            }
            other => panic!("event tak terduga: {other:?}"),
        }
    }

    #[test]
    fn parses_multi_fill_sequence() {
        let text = r#"{"push": {"channel": "pws:#y", "pub": {"data": [
            {"eventType": "order_update", "order": {"orderId": "x-1", "symbol": "aaveidr", "origQty": "1", "unfilledQty": "1", "executedQty": "0", "price": "100", "status": "NEW", "transactionTime": 1}},
            {"eventType": "order_update", "order": {"orderId": "x-1", "symbol": "aaveidr", "origQty": "1", "unfilledQty": "0", "executedQty": "1", "price": "100", "status": "DONE", "transactionTime": 2}}
        ]}}}"#;
        let events = parse_private_message(text);
        assert_eq!(events.len(), 2);
    }

    #[test]
    fn parses_token_expired_error() {
        let events = parse_private_message(r#"{"id":1,"error":{"code":109,"message":"token expired"}}"#);
        assert!(matches!(&events[0], PrivateEvent::Failure(message) if message.contains("109")));
    }

    #[test]
    fn parses_authentication_acknowledgement() {
        let events = parse_private_message(
            r#"{"id":1,"connect":{"client":"0f812879","version":"5.2.0","expires":true,"ttl":86133}}"#,
        );
        assert!(matches!(events[0], PrivateEvent::Authenticated));
    }
}
