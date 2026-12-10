use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use rust_decimal::Decimal;
use serde_json::{json, Value};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;

use crate::error::ApiError;
use crate::meter::Meter;

pub const STATIC_MARKET_TOKEN: &str =
    "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJleHAiOjE5NDY2MTg0MTV9.UR1lBM6Eqh0yWz-PVirw1uPCxe60FdchR8eNVdsskeo";

#[derive(PartialEq, Debug, Clone)]
pub struct MarketStreamConfig {
    pub urls: Vec<String>,
    pub static_token: String,
    pub ping_interval_ms: u64,
    pub reconnect_min_ms: u64,
    pub reconnect_max_ms: u64,
    pub connect_timeout_ms: u64,
}

impl Default for MarketStreamConfig {
    fn default() -> Self {
        MarketStreamConfig {
            urls: vec!["wss://ws3.indodax.com/ws/".to_string(), "wss://indodax.com/ws/".to_string()],
            static_token: STATIC_MARKET_TOKEN.to_string(),
            ping_interval_ms: 20_000,
            reconnect_min_ms: 1_000,
            reconnect_max_ms: 30_000,
            connect_timeout_ms: 10_000,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SummaryRow {
    pub pair: String,
    pub timestamp: i64,
    pub last: Decimal,
    pub low_24h: Decimal,
    pub high_24h: Decimal,
    pub open_24h: Decimal,
    pub volume_idr_24h: Decimal,
    pub volume_coin_24h: Decimal,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ChartTick {
    pub timestamp: i64,
    pub sequence: i64,
    pub price: Decimal,
    pub volume: Decimal,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TradeActivity {
    pub pair: String,
    pub timestamp: i64,
    pub sequence: i64,
    pub side: String,
    pub price: Decimal,
    pub volume_idr: Decimal,
    pub volume_coin: Decimal,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OrderBookLevel {
    pub price: Decimal,
    pub coin_volume: Decimal,
    pub idr_volume: Decimal,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OrderBookSnapshot {
    pub pair: String,
    pub ask: Vec<OrderBookLevel>,
    pub bid: Vec<OrderBookLevel>,
}

#[derive(Debug, Clone)]
pub enum MarketEvent {
    Connected { url: String },
    Authenticated,
    Subscribed { channel: String, offset: Option<u64> },
    Unsubscribed { channel: String },
    Summary(Vec<SummaryRow>),
    ChartTick { pair: String, ticks: Vec<ChartTick> },
    TradeActivity { pair: String, trades: Vec<TradeActivity> },
    OrderBook { pair: String, snapshot: OrderBookSnapshot },
    Pong,
    Disconnected { url: String, reason: String },
    Failure(String),
}

#[derive(Debug)]
enum Command {
    Subscribe(String),
    Unsubscribe(String),
    Shutdown,
}

pub struct MarketStream {
    commands: mpsc::Sender<Command>,
}

impl MarketStream {
    pub fn start(config: MarketStreamConfig, meter: Arc<Meter>) -> (Self, mpsc::Receiver<MarketEvent>) {
        let (command_tx, command_rx) = mpsc::channel(256);
        let (event_tx, event_rx) = mpsc::channel(1024);
        tokio::spawn(run_supervisor(config, meter, command_rx, event_tx));
        (MarketStream { commands: command_tx }, event_rx)
    }

    pub async fn subscribe(&self, channel: impl Into<String>) -> Result<(), ApiError> {
        self.commands
            .send(Command::Subscribe(channel.into()))
            .await
            .map_err(|_| ApiError::Disconnected("supervisor market stream berhenti".to_string()))
    }

    pub async fn unsubscribe(&self, channel: impl Into<String>) -> Result<(), ApiError> {
        self.commands
            .send(Command::Unsubscribe(channel.into()))
            .await
            .map_err(|_| ApiError::Disconnected("supervisor market stream berhenti".to_string()))
    }

    pub async fn shutdown(&self) {
        let _ = self.commands.send(Command::Shutdown).await;
    }
}

async fn run_supervisor(
    config: MarketStreamConfig,
    meter: Arc<Meter>,
    mut commands: mpsc::Receiver<Command>,
    events: mpsc::Sender<MarketEvent>,
) {
    let mut url_index = 0_usize;
    let mut backoff = config.reconnect_min_ms;
    let mut wanted: Vec<String> = Vec::new();
    let mut offsets: HashMap<String, u64> = HashMap::new();
    loop {
        if config.urls.is_empty() {
            let _ = events.send(MarketEvent::Failure("daftar URL websocket kosong".to_string())).await;
            return;
        }
        let url = config.urls[url_index % config.urls.len()].clone();
        match tokio::time::timeout(
            Duration::from_millis(config.connect_timeout_ms),
            tokio_tungstenite::connect_async(url.clone()),
        )
        .await
        {
            Ok(Ok((socket, _response))) => {
                backoff = config.reconnect_min_ms;
                let _ = events.send(MarketEvent::Connected { url: url.clone() }).await;
                let reason =
                    session(socket, &config, &meter, &mut commands, &events, &mut wanted, &mut offsets, &mut backoff)
                        .await;
                let _ = events.send(MarketEvent::Disconnected { url, reason }).await;
                tokio::time::sleep(Duration::from_millis(backoff)).await;
                backoff = (backoff * 2).min(config.reconnect_max_ms);
            }
            Ok(Err(error)) => {
                let _ = events.send(MarketEvent::Failure(format!("gagal terhubung ke {url}: {error}"))).await;
                url_index = url_index.wrapping_add(1);
                tokio::time::sleep(Duration::from_millis(backoff)).await;
                backoff = (backoff * 2).min(config.reconnect_max_ms);
            }
            Err(_) => {
                let _ = events.send(MarketEvent::Failure(format!("waktu habis saat menghubungi {url}"))).await;
                url_index = url_index.wrapping_add(1);
                tokio::time::sleep(Duration::from_millis(backoff)).await;
                backoff = (backoff * 2).min(config.reconnect_max_ms);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn session(
    mut socket: tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
    config: &MarketStreamConfig,
    meter: &Arc<Meter>,
    commands: &mut mpsc::Receiver<Command>,
    events: &mpsc::Sender<MarketEvent>,
    wanted: &mut Vec<String>,
    offsets: &mut HashMap<String, u64>,
    backoff: &mut u64,
) -> String {
    let mut next_id = 1_u64;
    let auth = json!({"params": {"token": config.static_token}, "id": next_id});
    next_id += 1;
    if let Err(error) = socket.send(Message::Text(auth.to_string().into())).await {
        return format!("gagal mengirim autentikasi: {error}");
    }

    for channel in wanted.iter() {
        let message = match offsets.get(channel) {
            Some(offset) => json!({
                "method": 1,
                "params": {"channel": channel, "recover": true, "offset": offset},
                "id": next_id
            }),
            None => json!({"method": 1, "params": {"channel": channel}, "id": next_id}),
        };
        next_id += 1;
        if socket.send(Message::Text(message.to_string().into())).await.is_err() {
            return "gagal mengirim langganan".to_string();
        }
    }

    let mut ping = tokio::time::interval(Duration::from_millis(config.ping_interval_ms));
    ping.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    loop {
        tokio::select! {
            incoming = socket.next() => {
                match incoming {
                    Some(Ok(Message::Text(text))) => {
                        meter.record_websocket_frame(text.len() as u64, 0);
                        if let Some(events_out) = parse_message(&text, wanted, offsets) {
                            for event in events_out {
                                if events.send(event).await.is_err() {
                                    return "penerima event berhenti".to_string();
                                }
                            }
                        }
                    }
                    Some(Ok(Message::Binary(data))) => {
                        meter.record_websocket_frame(data.len() as u64, 0);
                        if let Ok(text) = String::from_utf8(data.to_vec()) {
                            if let Some(events_out) = parse_message(&text, wanted, offsets) {
                                for event in events_out {
                                    if events.send(event).await.is_err() {
                                        return "penerima event berhenti".to_string();
                                    }
                                }
                            }
                        }
                    }
                    Some(Ok(Message::Ping(payload))) => {
                        let _ = socket.send(Message::Pong(payload)).await;
                        let _ = events.send(MarketEvent::Pong).await;
                    }
                    Some(Ok(Message::Close(frame))) => {
                        return format!("server menutup koneksi: {frame:?}");
                    }
                    Some(Ok(_)) => {}
                    Some(Err(error)) => {
                        *backoff = (*backoff * 2).min(config.reconnect_max_ms);
                        return format!("galat baca: {error}");
                    }
                    None => return "stream berakhir".to_string(),
                }
            }
            command = commands.recv() => {
                match command {
                    Some(Command::Subscribe(channel)) => {
                        if !wanted.contains(&channel) {
                            wanted.push(channel.clone());
                        }
                        let id = next_id;
                        next_id += 1;
                        let message = json!({"method": 1, "params": {"channel": channel}, "id": id});
                        let payload = message.to_string();
                        meter.record_websocket_frame(0, payload.len() as u64);
                        if let Err(error) = socket.send(Message::Text(payload.into())).await {
                            return format!("gagal berlangganan: {error}");
                        }
                    }
                    Some(Command::Unsubscribe(channel)) => {
                        wanted.retain(|item| item != &channel);
                        offsets.remove(&channel);
                        let id = next_id;
                        next_id += 1;
                        let message = json!({"method": 2, "params": {"channel": channel}, "id": id});
                        let payload = message.to_string();
                        meter.record_websocket_frame(0, payload.len() as u64);
                        if let Err(error) = socket.send(Message::Text(payload.into())).await {
                            return format!("gagal berhenti berlangganan: {error}");
                        }
                    }
                    Some(Command::Shutdown) | None => {
                        let _ = socket.close(None).await;
                        return "diminta berhenti".to_string();
                    }
                }
            }
            _ = ping.tick() => {
                let id = next_id;
                next_id += 1;
                let payload = json!({"method": 7, "id": id}).to_string();
                meter.record_websocket_frame(0, payload.len() as u64);
                if let Err(error) = socket.send(Message::Text(payload.into())).await {
                    return format!("gagal mengirim ping: {error}");
                }
            }
        }
    }
}

pub fn parse_message(text: &str, wanted: &[String], offsets: &mut HashMap<String, u64>) -> Option<Vec<MarketEvent>> {
    let value: Value = serde_json::from_str(text).ok()?;
    let mut events = Vec::new();

    if value.get("result").is_none() && value.get("id").is_some() {
        events.push(MarketEvent::Pong);
        return Some(events);
    }

    if let Some(result) = value.get("result") {
        if result.get("client").is_some() {
            events.push(MarketEvent::Authenticated);
            return Some(events);
        }
        if let Some(channel) = result.get("channel").and_then(Value::as_str) {
            let data = result.get("data");
            if let Some(data) = data {
                let offset = data.get("offset").and_then(Value::as_u64);
                if let Some(value_offset) = offset {
                    offsets.insert(channel.to_string(), value_offset);
                }
                if let Some(items) = data.get("data") {
                    if let Some(event) = parse_channel_payload(channel, items) {
                        events.push(event);
                    }
                }
            }
            return Some(events);
        }
        if let Some(publications) = result.get("publications").and_then(Value::as_array) {
            let channel =
                result.get("channel").and_then(Value::as_str).map(str::to_string).or_else(|| wanted.first().cloned());
            if let Some(channel) = channel {
                for publication in publications {
                    if let Some(offset) = publication.get("offset").and_then(Value::as_u64) {
                        offsets.insert(channel.clone(), offset);
                    }
                    if let Some(items) = publication.get("data") {
                        if let Some(event) = parse_channel_payload(&channel, items) {
                            events.push(event);
                        }
                    }
                }
            }
            return Some(events);
        }
        if result.get("recoverable").is_some() {
            let offset = result.get("offset").and_then(Value::as_u64);
            let channel = result.get("channel").and_then(Value::as_str).unwrap_or("tanpa-nama").to_string();
            if let Some(value_offset) = offset {
                offsets.insert(channel.clone(), value_offset);
            }
            events.push(MarketEvent::Subscribed { channel, offset });
            return Some(events);
        }
        if result.as_object().map(|object| object.is_empty()).unwrap_or(false) {
            events.push(MarketEvent::Unsubscribed { channel: String::new() });
            return Some(events);
        }
        return Some(events);
    }

    if let Some(error) = value.get("error") {
        events.push(MarketEvent::Failure(format!("galat dari bursa: {error}")));
        return Some(events);
    }
    Some(events)
}

fn parse_channel_payload(channel: &str, items: &Value) -> Option<MarketEvent> {
    if channel.starts_with("market:summary-24h") {
        let rows = items.as_array()?;
        let mut parsed = Vec::with_capacity(rows.len());
        for row in rows {
            if let Some(item) = parse_summary_row(row) {
                parsed.push(item);
            }
        }
        return Some(MarketEvent::Summary(parsed));
    }
    if let Some(pair) = channel.strip_prefix("chart:tick-") {
        let rows = items.as_array()?;
        let mut ticks = Vec::with_capacity(rows.len());
        for row in rows {
            if let Some(tick) = parse_chart_tick(row) {
                ticks.push(tick);
            }
        }
        return Some(MarketEvent::ChartTick { pair: pair.to_string(), ticks });
    }
    if let Some(pair) = channel.strip_prefix("market:trade-activity-") {
        let rows = items.as_array()?;
        let mut trades = Vec::with_capacity(rows.len());
        for row in rows {
            if let Some(trade) = parse_trade_activity(row) {
                trades.push(trade);
            }
        }
        return Some(MarketEvent::TradeActivity { pair: pair.to_string(), trades });
    }
    if let Some(pair) = channel.strip_prefix("market:order-book-") {
        let snapshot = parse_order_book(pair, items)?;
        return Some(MarketEvent::OrderBook { pair: pair.to_string(), snapshot });
    }
    None
}

fn value_to_decimal(value: Option<&Value>) -> Option<Decimal> {
    match value? {
        Value::String(text) => text.parse::<Decimal>().ok(),
        Value::Number(number) => number.to_string().parse::<Decimal>().ok(),
        _ => None,
    }
}

fn value_to_i64(value: Option<&Value>) -> Option<i64> {
    match value? {
        Value::Number(number) => number.as_i64(),
        Value::String(text) => text.parse::<i64>().ok(),
        _ => None,
    }
}

pub fn parse_summary_row(row: &Value) -> Option<SummaryRow> {
    let items = row.as_array()?;
    if items.len() < 8 {
        return None;
    }
    Some(SummaryRow {
        pair: items[0].as_str()?.to_string(),
        timestamp: value_to_i64(items.get(1))?,
        last: value_to_decimal(items.get(2))?,
        low_24h: value_to_decimal(items.get(3))?,
        high_24h: value_to_decimal(items.get(4))?,
        open_24h: value_to_decimal(items.get(5))?,
        volume_idr_24h: value_to_decimal(items.get(6))?,
        volume_coin_24h: value_to_decimal(items.get(7))?,
    })
}

pub fn parse_chart_tick(row: &Value) -> Option<ChartTick> {
    let items = row.as_array()?;
    if items.len() < 4 {
        return None;
    }
    Some(ChartTick {
        timestamp: value_to_i64(items.first())?,
        sequence: value_to_i64(items.get(1))?,
        price: value_to_decimal(items.get(2))?,
        volume: value_to_decimal(items.get(3))?,
    })
}

pub fn parse_trade_activity(row: &Value) -> Option<TradeActivity> {
    let items = row.as_array()?;
    if items.len() < 7 {
        return None;
    }
    Some(TradeActivity {
        pair: items[0].as_str()?.to_string(),
        timestamp: value_to_i64(items.get(1))?,
        sequence: value_to_i64(items.get(2))?,
        side: items.get(3)?.as_str()?.to_string(),
        price: value_to_decimal(items.get(4))?,
        volume_idr: value_to_decimal(items.get(5))?,
        volume_coin: value_to_decimal(items.get(6))?,
    })
}

pub fn parse_order_book(pair: &str, payload: &Value) -> Option<OrderBookSnapshot> {
    let object = payload.as_object()?;
    let parse_side = |value: Option<&Value>| -> Vec<OrderBookLevel> {
        value
            .and_then(Value::as_array)
            .map(|rows| rows.iter().filter_map(parse_order_book_level).collect())
            .unwrap_or_default()
    };
    Some(OrderBookSnapshot {
        pair: pair.to_string(),
        ask: parse_side(object.get("ask")),
        bid: parse_side(object.get("bid")),
    })
}

pub fn parse_order_book_level(row: &Value) -> Option<OrderBookLevel> {
    if let Some(items) = row.as_array() {
        return Some(OrderBookLevel {
            coin_volume: value_to_decimal(items.first())?,
            idr_volume: value_to_decimal(items.get(1))?,
            price: value_to_decimal(items.get(2))?,
        });
    }
    let object = row.as_object()?;
    let price = value_to_decimal(object.get("price"))?;
    let mut coin_volume = Decimal::ZERO;
    let mut idr_volume = Decimal::ZERO;
    for (key, value) in object {
        if key == "price" {
            continue;
        }
        if !key.ends_with("_volume") {
            continue;
        }
        let parsed = value_to_decimal(Some(value))?;
        if key.eq_ignore_ascii_case("idr_volume") {
            idr_volume = parsed;
        } else {
            coin_volume = parsed;
        }
    }
    Some(OrderBookLevel { price, coin_volume, idr_volume })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn offsets() -> HashMap<String, u64> {
        HashMap::new()
    }

    #[test]
    fn parses_summary_event_and_tracks_offset() {
        let text = r#"{"result":{"channel":"market:summary-24h","data":{"data":[["dogeidr",1635134109,3810,3480,3980,3523,"112745093944.00000000","30241791.15270789"]],"offset":2444948}}}"#;
        let mut state = offsets();
        let events = parse_message(text, &[], &mut state).expect("event");
        assert_eq!(state.get("market:summary-24h"), Some(&2_444_948));
        match &events[0] {
            MarketEvent::Summary(rows) => {
                assert_eq!(rows[0].pair, "dogeidr");
                assert_eq!(rows[0].last, Decimal::from(3810));
                assert_eq!(rows[0].volume_idr_24h, Decimal::from(112_745_093_944_i64));
            }
            other => panic!("event tak terduga: {other:?}"),
        }
    }

    #[test]
    fn parses_chart_tick_event() {
        let text = r#"{"result":{"channel":"chart:tick-usdtidr","data":{"data":[[1632717721,4087327,14340,"1063.73019525"]],"offset":266983}}}"#;
        let mut state = offsets();
        let events = parse_message(text, &[], &mut state).expect("event");
        match &events[0] {
            MarketEvent::ChartTick { pair, ticks } => {
                assert_eq!(pair, "usdtidr");
                assert_eq!(ticks[0].price, Decimal::from(14340));
                assert_eq!(ticks[0].volume, Decimal::new(106_373_019_525, 8));
            }
            other => panic!("event tak terduga: {other:?}"),
        }
    }

    #[test]
    fn parses_trade_activity_event() {
        let text = r#"{"result":{"channel":"market:trade-activity-btcidr","data":{"data":[["btcidr",1635274052,21999427,"buy",881991000,"29740","0.00003372"]],"offset":243556}}}"#;
        let mut state = offsets();
        let events = parse_message(text, &[], &mut state).expect("event");
        match &events[0] {
            MarketEvent::TradeActivity { trades, .. } => {
                assert_eq!(trades[0].side, "buy");
                assert_eq!(trades[0].price, Decimal::from(881_991_000));
            }
            other => panic!("event tak terduga: {other:?}"),
        }
    }

    #[test]
    fn parses_order_book_event() {
        let text = r#"{"result":{"channel":"market:order-book-btcidr","data":{"data":{"pair":"btcidr","ask":[{"btc_volume":"0.11035661","idr_volume":"35251984","price":"319437000"}],"bid":[{"btc_volume":"0.61427265","idr_volume":"196220798","price":"319436000"}]},"offset":67409}}}"#;
        let mut state = offsets();
        let events = parse_message(text, &[], &mut state).expect("event");
        match &events[0] {
            MarketEvent::OrderBook { snapshot, .. } => {
                assert_eq!(snapshot.ask[0].price, Decimal::from(319_437_000));
                assert_eq!(snapshot.bid[0].idr_volume, Decimal::from(196_220_798));
            }
            other => panic!("event tak terduga: {other:?}"),
        }
    }

    #[test]
    fn parses_recovery_publications() {
        let text = r#"{"id":2,"result":{"recoverable":true,"epoch":"1630401092","publications":[{"data":[[1635245109,4673347,14130,"17.75166439"]],"offset":820574}],"offset":820574}}"#;
        let mut state = offsets();
        let events = parse_message(text, &["chart:tick-usdtidr".to_string()], &mut state).expect("event");
        assert_eq!(state.get("chart:tick-usdtidr"), Some(&820_574));
        assert!(events.iter().any(|event| matches!(event, MarketEvent::ChartTick { .. })));
    }

    #[test]
    fn parses_pong_and_auth() {
        let mut state = offsets();
        let pong = parse_message(r#"{"id":3}"#, &[], &mut state).expect("pong");
        assert!(matches!(pong[0], MarketEvent::Pong));
        let auth = parse_message(
            r#"{"id":1,"result":{"client":"9690f773","version":"2.8.6","expires":true,"ttl":311392452}}"#,
            &[],
            &mut state,
        )
        .expect("auth");
        assert!(matches!(auth[0], MarketEvent::Authenticated));
    }

    #[test]
    fn invalid_json_is_ignored() {
        let mut state = offsets();
        assert!(parse_message("bukan json", &[], &mut state).is_none());
    }
}
