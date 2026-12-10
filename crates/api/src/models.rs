use std::collections::HashMap;
use std::fmt;
use std::str::FromStr;

use rust_decimal::Decimal;
use serde::{Deserialize, Deserializer, Serialize};

use crate::error::ApiError;

fn decimal_from_value(value: &serde_json::Value) -> Option<Decimal> {
    match value {
        serde_json::Value::String(text) => text.parse::<Decimal>().ok(),
        serde_json::Value::Number(number) => number.to_string().parse::<Decimal>().ok(),
        _ => None,
    }
}

pub fn de_optional_decimal<'de, D>(deserializer: D) -> Result<Option<Decimal>, D::Error>
where
    D: Deserializer<'de>,
{
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(value.as_ref().and_then(decimal_from_value))
}

pub fn de_decimal<'de, D>(deserializer: D) -> Result<Decimal, D::Error>
where
    D: Deserializer<'de>,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    decimal_from_value(&value).ok_or_else(|| serde::de::Error::custom("nilai numerik tidak valid"))
}

pub fn de_optional_i64<'de, D>(deserializer: D) -> Result<Option<i64>, D::Error>
where
    D: Deserializer<'de>,
{
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(value.and_then(|inner| match inner {
        serde_json::Value::Number(number) => number.as_i64(),
        serde_json::Value::String(text) => text.parse::<i64>().ok(),
        _ => None,
    }))
}

pub fn de_string_from_any<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    match value {
        serde_json::Value::String(text) => Ok(text),
        serde_json::Value::Number(number) => Ok(number.to_string()),
        other => Err(serde::de::Error::custom(format!("nilai tidak dapat dibaca sebagai teks: {other}"))),
    }
}

pub fn de_optional_string_from_any<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: Deserializer<'de>,
{
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(value.and_then(|inner| match inner {
        serde_json::Value::String(text) => Some(text),
        serde_json::Value::Number(number) => Some(number.to_string()),
        _ => None,
    }))
}

#[derive(Debug, Clone, Deserialize)]
pub struct ServerTime {
    #[serde(default)]
    pub timezone: String,
    pub server_time: i64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PairInfo {
    pub id: String,
    #[serde(default)]
    pub symbol: String,
    #[serde(default)]
    pub base_currency: String,
    #[serde(default)]
    pub traded_currency: String,
    #[serde(default)]
    pub traded_currency_unit: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub ticker_id: String,
    #[serde(default, deserialize_with = "de_optional_decimal")]
    pub price_precision: Option<Decimal>,
    #[serde(default, deserialize_with = "de_optional_decimal")]
    pub pricescale: Option<Decimal>,
    #[serde(default, deserialize_with = "de_optional_decimal")]
    pub quantity_increment: Option<Decimal>,
    #[serde(default, deserialize_with = "de_optional_decimal")]
    pub trade_min_base_currency: Option<Decimal>,
    #[serde(default, deserialize_with = "de_optional_decimal")]
    pub trade_min_traded_currency: Option<Decimal>,
    #[serde(default, deserialize_with = "de_optional_i64")]
    pub is_maintenance: Option<i64>,
    #[serde(default, deserialize_with = "de_optional_i64")]
    pub is_market_suspended: Option<i64>,
    #[serde(default, deserialize_with = "de_optional_decimal")]
    pub trade_fee_percent: Option<Decimal>,
    #[serde(default, deserialize_with = "de_optional_decimal")]
    pub trade_fee_percent_taker: Option<Decimal>,
    #[serde(default, deserialize_with = "de_optional_decimal")]
    pub trade_fee_percent_maker: Option<Decimal>,
    #[serde(flatten)]
    pub extra: HashMap<String, serde_json::Value>,
}

impl PairInfo {
    pub fn is_idr_pair(&self) -> bool {
        self.base_currency.eq_ignore_ascii_case("idr")
    }

    pub fn is_available(&self) -> bool {
        self.is_maintenance.unwrap_or(0) == 0 && self.is_market_suspended.unwrap_or(0) == 0
    }

    pub fn quantity_step(&self) -> Decimal {
        self.quantity_increment.filter(|value| *value > Decimal::ZERO).unwrap_or(Decimal::new(1, 8))
    }

    pub fn price_step(&self) -> Decimal {
        self.price_precision.or(self.pricescale).filter(|value| *value > Decimal::ZERO).unwrap_or(Decimal::new(1, 0))
    }

    pub fn min_notional_idr(&self) -> Decimal {
        self.trade_min_base_currency.unwrap_or(Decimal::ZERO)
    }

    pub fn min_quantity(&self) -> Decimal {
        self.trade_min_traded_currency.unwrap_or(Decimal::ZERO)
    }

    pub fn fee_taker_percent(&self) -> Option<Decimal> {
        self.trade_fee_percent_taker.or(self.trade_fee_percent)
    }

    pub fn fee_maker_percent(&self) -> Option<Decimal> {
        self.trade_fee_percent_maker.or(self.trade_fee_percent)
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct PriceIncrements {
    pub increments: HashMap<String, String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct SummaryTicker {
    #[serde(default, deserialize_with = "de_optional_decimal")]
    pub high: Option<Decimal>,
    #[serde(default, deserialize_with = "de_optional_decimal")]
    pub low: Option<Decimal>,
    #[serde(default, deserialize_with = "de_optional_decimal")]
    pub last: Option<Decimal>,
    #[serde(default, deserialize_with = "de_optional_decimal")]
    pub buy: Option<Decimal>,
    #[serde(default, deserialize_with = "de_optional_decimal")]
    pub sell: Option<Decimal>,
    #[serde(default, deserialize_with = "de_optional_i64")]
    pub server_time: Option<i64>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(flatten)]
    pub extra: HashMap<String, serde_json::Value>,
}

impl SummaryTicker {
    pub fn volume_coin(&self) -> Option<Decimal> {
        self.extra
            .iter()
            .find(|(key, _)| key.starts_with("vol_") && key.as_str() != "vol_idr")
            .and_then(|(_, value)| decimal_from_value(value))
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Summaries {
    #[serde(default)]
    pub tickers: HashMap<String, SummaryTicker>,
    #[serde(default)]
    pub prices_24h: HashMap<String, serde_json::Value>,
    #[serde(default)]
    pub prices_7d: HashMap<String, serde_json::Value>,
}

pub fn normalize_pair(pair: &str) -> String {
    pair.chars().filter(|value| *value != '_').flat_map(char::to_lowercase).collect()
}

impl Summaries {
    pub fn volume_idr(&self) -> HashMap<String, Decimal> {
        let mut result = HashMap::new();
        for (pair, ticker) in &self.tickers {
            if let Some(value) = ticker.extra.get("vol_idr").and_then(decimal_from_value) {
                result.insert(normalize_pair(pair), value);
            }
        }
        result
    }

    pub fn last_price(&self, pair: &str) -> Option<Decimal> {
        let normalized = normalize_pair(pair);
        self.tickers.iter().find(|(key, _)| normalize_pair(key) == normalized).and_then(|(_, ticker)| ticker.last)
    }

    pub fn ticker(&self, pair: &str) -> Option<&SummaryTicker> {
        let normalized = normalize_pair(pair);
        self.tickers.iter().find(|(key, _)| normalize_pair(key) == normalized).map(|(_, ticker)| ticker)
    }

    pub fn ranked_by_volume(&self) -> Vec<(String, Decimal)> {
        let mut pairs: Vec<(String, Decimal)> = self.volume_idr().into_iter().collect();
        pairs.sort_by(|left, right| right.1.cmp(&left.1));
        pairs
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct TickerAll {
    #[serde(default)]
    pub tickers: HashMap<String, SummaryTicker>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct DepthSnapshot {
    #[serde(default, deserialize_with = "de_depth_levels")]
    pub buy: Vec<(Decimal, Decimal)>,
    #[serde(default, deserialize_with = "de_depth_levels")]
    pub sell: Vec<(Decimal, Decimal)>,
}

fn de_depth_levels<'de, D>(deserializer: D) -> Result<Vec<(Decimal, Decimal)>, D::Error>
where
    D: Deserializer<'de>,
{
    let rows = Vec::<serde_json::Value>::deserialize(deserializer)?;
    let mut levels = Vec::with_capacity(rows.len());
    for row in rows {
        if let serde_json::Value::Array(items) = row {
            if items.len() >= 2 {
                if let (Some(price), Some(amount)) = (decimal_from_value(&items[0]), decimal_from_value(&items[1])) {
                    levels.push((price, amount));
                }
            }
        }
    }
    Ok(levels)
}

#[derive(Debug, Clone, Deserialize)]
pub struct HistoryRow {
    #[serde(rename = "Time", deserialize_with = "de_decimal")]
    pub time: Decimal,
    #[serde(rename = "Open", deserialize_with = "de_decimal")]
    pub open: Decimal,
    #[serde(rename = "High", deserialize_with = "de_decimal")]
    pub high: Decimal,
    #[serde(rename = "Low", deserialize_with = "de_decimal")]
    pub low: Decimal,
    #[serde(rename = "Close", deserialize_with = "de_decimal")]
    pub close: Decimal,
    #[serde(rename = "Volume", default, deserialize_with = "de_optional_decimal")]
    pub volume: Option<Decimal>,
}

impl HistoryRow {
    pub fn timestamp_seconds(&self) -> i64 {
        self.time.trunc().to_string().parse::<i64>().unwrap_or_default()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Side {
    #[serde(rename = "BUY")]
    Buy,
    #[serde(rename = "SELL")]
    Sell,
}

impl Side {
    pub fn as_str(self) -> &'static str {
        match self {
            Side::Buy => "BUY",
            Side::Sell => "SELL",
        }
    }
}

impl fmt::Display for Side {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl FromStr for Side {
    type Err = ApiError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.to_ascii_uppercase().as_str() {
            "BUY" => Ok(Side::Buy),
            "SELL" => Ok(Side::Sell),
            other => Err(ApiError::Data(format!("sisi order tidak dikenal: {other}"))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OrderType {
    #[serde(rename = "LIMIT")]
    Limit,
    #[serde(rename = "MARKET")]
    Market,
}

impl OrderType {
    pub fn as_str(self) -> &'static str {
        match self {
            OrderType::Limit => "LIMIT",
            OrderType::Market => "MARKET",
        }
    }
}

impl FromStr for OrderType {
    type Err = ApiError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.to_ascii_uppercase().as_str() {
            "LIMIT" => Ok(OrderType::Limit),
            "MARKET" => Ok(OrderType::Market),
            other => Err(ApiError::Data(format!("tipe order tidak dikenal: {other}"))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OrderStatus {
    #[serde(rename = "NEW")]
    New,
    #[serde(rename = "PARTIALLY_FILLED")]
    PartiallyFilled,
    #[serde(rename = "FILLED")]
    Filled,
    #[serde(rename = "FILL")]
    Fill,
    #[serde(rename = "DONE")]
    Done,
    #[serde(rename = "CANCELLED")]
    Cancelled,
    #[serde(rename = "REJECTED")]
    Rejected,
    #[serde(rename = "EXPIRED")]
    Expired,
}

impl FromStr for OrderStatus {
    type Err = ApiError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.to_ascii_uppercase().as_str() {
            "NEW" => Ok(OrderStatus::New),
            "PARTIALLY_FILLED" => Ok(OrderStatus::PartiallyFilled),
            "FILLED" => Ok(OrderStatus::Filled),
            "FILL" => Ok(OrderStatus::Fill),
            "DONE" => Ok(OrderStatus::Done),
            "CANCELLED" => Ok(OrderStatus::Cancelled),
            "REJECTED" => Ok(OrderStatus::Rejected),
            "EXPIRED" => Ok(OrderStatus::Expired),
            other => Err(ApiError::Data(format!("status order tidak dikenal: {other}"))),
        }
    }
}

impl OrderStatus {
    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            OrderStatus::Filled
                | OrderStatus::Done
                | OrderStatus::Cancelled
                | OrderStatus::Rejected
                | OrderStatus::Expired
        )
    }

    pub fn is_fill_event(self) -> bool {
        matches!(self, OrderStatus::Fill | OrderStatus::PartiallyFilled | OrderStatus::Filled | OrderStatus::Done)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum TimeInForce {
    Gtc,
    Moc,
}

impl TimeInForce {
    pub fn as_str(self) -> &'static str {
        match self {
            TimeInForce::Gtc => "GTC",
            TimeInForce::Moc => "MOC",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum SelfTradePrevention {
    ExpireTaker,
    ExpireMaker,
    ExpireBoth,
}

impl SelfTradePrevention {
    pub fn as_str(self) -> &'static str {
        match self {
            SelfTradePrevention::ExpireTaker => "EXPIRE_TAKER",
            SelfTradePrevention::ExpireMaker => "EXPIRE_MAKER",
            SelfTradePrevention::ExpireBoth => "EXPIRE_BOTH",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct CreateOrderRequest {
    pub symbol: String,
    pub side: Side,
    pub order_type: OrderType,
    pub price: Option<Decimal>,
    pub quantity: Option<Decimal>,
    pub quote_order_qty: Option<Decimal>,
    pub new_client_order_id: Option<String>,
    pub time_in_force: Option<TimeInForce>,
    pub self_trade_prevention_mode: Option<SelfTradePrevention>,
}

impl CreateOrderRequest {
    pub fn limit(symbol: impl Into<String>, side: Side, price: Decimal, quantity: Decimal) -> Self {
        CreateOrderRequest {
            symbol: symbol.into(),
            side,
            order_type: OrderType::Limit,
            price: Some(price),
            quantity: Some(quantity),
            quote_order_qty: None,
            new_client_order_id: None,
            time_in_force: Some(TimeInForce::Gtc),
            self_trade_prevention_mode: Some(SelfTradePrevention::ExpireMaker),
        }
    }

    pub fn market_buy_quote(symbol: impl Into<String>, quote_amount: Decimal) -> Self {
        CreateOrderRequest {
            symbol: symbol.into(),
            side: Side::Buy,
            order_type: OrderType::Market,
            price: None,
            quantity: None,
            quote_order_qty: Some(quote_amount),
            new_client_order_id: None,
            time_in_force: None,
            self_trade_prevention_mode: Some(SelfTradePrevention::ExpireMaker),
        }
    }

    pub fn market_sell(symbol: impl Into<String>, quantity: Decimal) -> Self {
        CreateOrderRequest {
            symbol: symbol.into(),
            side: Side::Sell,
            order_type: OrderType::Market,
            price: None,
            quantity: Some(quantity),
            quote_order_qty: None,
            new_client_order_id: None,
            time_in_force: None,
            self_trade_prevention_mode: Some(SelfTradePrevention::ExpireMaker),
        }
    }

    pub fn with_client_order_id(mut self, value: impl Into<String>) -> Self {
        self.new_client_order_id = Some(value.into());
        self
    }

    pub fn with_time_in_force(mut self, value: TimeInForce) -> Self {
        self.time_in_force = Some(value);
        self
    }

    pub fn validate(&self) -> Result<(), ApiError> {
        if self.symbol.trim().is_empty() {
            return Err(ApiError::Config("symbol wajib diisi".to_string()));
        }
        match self.order_type {
            OrderType::Limit => {
                if self.price.is_none() {
                    return Err(ApiError::Config("order LIMIT membutuhkan price".to_string()));
                }
                if self.quantity.is_none() {
                    return Err(ApiError::Config("order LIMIT membutuhkan quantity".to_string()));
                }
            }
            OrderType::Market => match self.side {
                Side::Buy => {
                    if self.quote_order_qty.is_none() {
                        return Err(ApiError::Config("BUY MARKET membutuhkan quoteOrderQty".to_string()));
                    }
                    if self.quantity.is_some() {
                        return Err(ApiError::Config("BUY MARKET tidak boleh memakai quantity".to_string()));
                    }
                }
                Side::Sell => {
                    if self.quantity.is_none() {
                        return Err(ApiError::Config("SELL MARKET membutuhkan quantity".to_string()));
                    }
                }
            },
        }
        if let Some(client_id) = &self.new_client_order_id {
            if client_id.len() > 36
                || !client_id.chars().all(|value| value.is_ascii_alphanumeric() || value == '_' || value == '-')
            {
                return Err(ApiError::Config(format!("newClientOrderId tidak valid: {client_id}")));
            }
        }
        Ok(())
    }

    pub fn to_form_body(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        parts.push(format!("symbol={}", self.symbol));
        parts.push(format!("side={}", self.side.as_str()));
        parts.push(format!("type={}", self.order_type.as_str()));
        if let Some(price) = self.price {
            parts.push(format!("price={}", normalize(price)));
        }
        if let Some(quantity) = self.quantity {
            parts.push(format!("quantity={}", normalize(quantity)));
        }
        if let Some(quote) = self.quote_order_qty {
            parts.push(format!("quoteOrderQty={}", normalize(quote)));
        }
        if let Some(client_id) = &self.new_client_order_id {
            parts.push(format!("newClientOrderId={client_id}"));
        }
        if let Some(tif) = self.time_in_force {
            parts.push(format!("timeInForce={}", tif.as_str()));
        }
        if let Some(stp) = self.self_trade_prevention_mode {
            parts.push(format!("selfTradePreventionMode={}", stp.as_str()));
        }
        parts.join("&")
    }
}

pub fn normalize(value: Decimal) -> String {
    let normalized = value.normalize();
    if normalized.fract().is_zero() {
        normalized.trunc().to_string()
    } else {
        normalized.to_string()
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrderResponse {
    #[serde(default)]
    pub symbol: String,
    #[serde(default, deserialize_with = "de_string_from_any")]
    pub order_id: String,
    #[serde(default, deserialize_with = "de_optional_string_from_any")]
    pub client_order_id: Option<String>,
    #[serde(default)]
    pub side: Option<String>,
    #[serde(default, rename = "type")]
    pub order_type: Option<String>,
    #[serde(default, deserialize_with = "de_optional_decimal")]
    pub price: Option<Decimal>,
    #[serde(default, deserialize_with = "de_optional_decimal")]
    pub orig_qty: Option<Decimal>,
    #[serde(default, deserialize_with = "de_optional_decimal")]
    pub executed_qty: Option<Decimal>,
    #[serde(default)]
    pub full_order_id: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default, deserialize_with = "de_optional_decimal")]
    pub stop_price: Option<Decimal>,
    #[serde(default)]
    pub time: Option<i64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenOrder {
    #[serde(default)]
    pub symbol: String,
    #[serde(default, deserialize_with = "de_string_from_any")]
    pub order_id: String,
    #[serde(default, deserialize_with = "de_optional_string_from_any")]
    pub client_order_id: Option<String>,
    #[serde(default)]
    pub side: Option<String>,
    #[serde(default, deserialize_with = "de_optional_decimal")]
    pub price: Option<Decimal>,
    #[serde(default, deserialize_with = "de_optional_decimal")]
    pub stop_price: Option<Decimal>,
    #[serde(default, deserialize_with = "de_optional_decimal")]
    pub orig_qty: Option<Decimal>,
    #[serde(default, deserialize_with = "de_optional_decimal")]
    pub executed_qty: Option<Decimal>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default, rename = "type")]
    pub order_type: Option<String>,
    #[serde(default)]
    pub time: Option<i64>,
    #[serde(default)]
    pub full_order_id: Option<String>,
}

impl OpenOrder {
    pub fn parsed_status(&self) -> Option<OrderStatus> {
        self.status.as_deref().and_then(|value| value.parse::<OrderStatus>().ok())
    }

    pub fn parsed_side(&self) -> Option<Side> {
        self.side.as_deref().and_then(|value| value.parse::<Side>().ok())
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct Balance {
    #[serde(default)]
    pub asset: String,
    #[serde(default, deserialize_with = "de_decimal")]
    pub free: Decimal,
    #[serde(default, deserialize_with = "de_decimal")]
    pub locked: Decimal,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountInfo {
    #[serde(default)]
    pub can_trade: bool,
    #[serde(default)]
    pub can_withdraw: bool,
    #[serde(default)]
    pub can_withdraw_fiat: bool,
    #[serde(default)]
    pub account_type: Option<String>,
    #[serde(default)]
    pub balances: Vec<Balance>,
    #[serde(default)]
    pub uid: Option<i64>,
}

impl AccountInfo {
    pub fn balance(&self, asset: &str) -> Option<&Balance> {
        self.balances.iter().find(|balance| balance.asset.eq_ignore_ascii_case(asset))
    }

    pub fn free(&self, asset: &str) -> Decimal {
        self.balance(asset).map(|balance| balance.free).unwrap_or(Decimal::ZERO)
    }

    pub fn locked(&self, asset: &str) -> Decimal {
        self.balance(asset).map(|balance| balance.locked).unwrap_or(Decimal::ZERO)
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct OrderHistoryResponse {
    #[serde(default)]
    pub data: Vec<OrderHistoryRow>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrderHistoryRow {
    #[serde(default, deserialize_with = "de_string_from_any")]
    pub order_id: String,
    #[serde(default, deserialize_with = "de_optional_string_from_any")]
    pub client_order_id: Option<String>,
    #[serde(default)]
    pub symbol: String,
    #[serde(default)]
    pub side: Option<String>,
    #[serde(default, rename = "type")]
    pub order_type: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default, deserialize_with = "de_optional_decimal")]
    pub price: Option<Decimal>,
    #[serde(default, deserialize_with = "de_optional_decimal")]
    pub ori_qty: Option<Decimal>,
    #[serde(default, deserialize_with = "de_optional_decimal")]
    pub executed_qty: Option<Decimal>,
    #[serde(default)]
    pub submit_time: Option<i64>,
    #[serde(default)]
    pub finish_time: Option<i64>,
    #[serde(default)]
    pub cancel_reason: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct MyTradesResponse {
    #[serde(default)]
    pub data: Vec<TradeRow>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TradeRow {
    #[serde(default, deserialize_with = "de_string_from_any")]
    pub trade_id: String,
    #[serde(default, deserialize_with = "de_string_from_any")]
    pub order_id: String,
    #[serde(default, deserialize_with = "de_optional_string_from_any")]
    pub client_order_id: Option<String>,
    #[serde(default)]
    pub symbol: String,
    #[serde(default, deserialize_with = "de_decimal")]
    pub price: Decimal,
    #[serde(default, deserialize_with = "de_decimal")]
    pub qty: Decimal,
    #[serde(default, deserialize_with = "de_optional_decimal")]
    pub quote_qty: Option<Decimal>,
    #[serde(default, deserialize_with = "de_optional_decimal")]
    pub commission: Option<Decimal>,
    #[serde(default)]
    pub commission_asset: Option<String>,
    #[serde(default)]
    pub is_buyer: Option<bool>,
    #[serde(default)]
    pub is_maker: Option<bool>,
    #[serde(default)]
    pub time: Option<i64>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ErrorBody {
    pub code: i64,
    #[serde(default, alias = "message")]
    pub msg: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_public_pairs_payload() {
        let payload = r#"[
            {
                "id": "btcidr",
                "symbol": "BTCIDR",
                "base_currency": "idr",
                "traded_currency": "btc",
                "price_precision": 1000,
                "pricescale": 1000,
                "quantity_increment": "0.00000001",
                "trade_min_base_currency": 50000,
                "trade_min_traded_currency": 0.0001,
                "has_memo": false
            },
            {
                "id": "catidr",
                "symbol": "CATIDR",
                "base_currency": "idr",
                "traded_currency": "cat",
                "quantity_increment": 1,
                "price_precision": 0.000001,
                "trade_min_base_currency": 10000,
                "trade_min_traded_currency": 295787.97917653,
                "is_maintenance": 0,
                "is_market_suspended": 0,
                "trade_fee_percent": 0.2,
                "trade_fee_percent_taker": 0.2,
                "trade_fee_percent_maker": 0.1
            }
        ]"#;
        let pairs: Vec<PairInfo> = serde_json::from_str(payload).expect("pairs");
        assert_eq!(pairs.len(), 2);
        assert!(pairs[0].is_idr_pair());
        assert!(pairs[0].is_available());
        assert_eq!(pairs[0].quantity_step(), Decimal::new(1, 8));
        assert_eq!(pairs[0].price_step(), Decimal::from(1000));
        assert_eq!(pairs[1].quantity_step(), Decimal::ONE);
        assert_eq!(pairs[1].fee_taker_percent(), Some(Decimal::new(2, 1)));
        assert_eq!(pairs[1].fee_maker_percent(), Some(Decimal::new(1, 1)));
    }

    #[test]
    fn parses_summaries_and_ranks_volume() {
        let payload = r#"{
            "tickers": {
                "btc_idr": {"high": "120009000", "low": "116735000", "vol_btc": "218.3", "vol_idr": "25831203178", "last": "117136000", "buy": "116938000", "sell": "117136000", "server_time": 1571206340, "name": "Bitcoin"},
                "eth_idr": {"high": "6000000", "low": "5000000", "vol_eth": "1000", "vol_idr": "9000000000", "last": "5500000", "buy": "5500000", "sell": "5510000", "server_time": 1571206340}
            },
            "prices_24h": {"btcidr": "120002000"},
            "prices_7d": {"btcidr": "116001000"}
        }"#;
        let summaries: Summaries = serde_json::from_str(payload).expect("summaries");
        let ranked = summaries.ranked_by_volume();
        assert_eq!(ranked[0].0, "btcidr");
        assert_eq!(ranked[0].1, Decimal::from(25_831_203_178_i64));
        assert_eq!(summaries.last_price("BTCIDR"), Some(Decimal::from(117_136_000)));
        assert_eq!(summaries.last_price("btcidr"), Some(Decimal::from(117_136_000)));
        assert_eq!(summaries.tickers["eth_idr"].volume_coin(), Some(Decimal::from(1000)));
    }

    #[test]
    fn parses_history_rows_with_string_volume() {
        let payload = r#"[
            {"Time": 1699328700, "Open": 0.9999, "High": 0.9999, "Low": 0.9999, "Close": 0.9999, "Volume": "14814.00000000"}
        ]"#;
        let rows: Vec<HistoryRow> = serde_json::from_str(payload).expect("history");
        assert_eq!(rows[0].timestamp_seconds(), 1_699_328_700);
        assert_eq!(rows[0].close, Decimal::new(9999, 4));
        assert_eq!(rows[0].volume, Some(Decimal::from(14814)));
    }

    #[test]
    fn parses_depth_levels() {
        let payload = r#"{"buy": [[511, "176.6"]], "sell": [[512, "1591.2"]]}"#;
        let depth: DepthSnapshot = serde_json::from_str(payload).expect("depth");
        assert_eq!(depth.buy[0].0, Decimal::from(511));
        assert_eq!(depth.sell[0].1, Decimal::new(15912, 1));
    }

    #[test]
    fn parses_private_order_response() {
        let payload = r#"{
            "symbol": "BTCIDR",
            "orderId": 6423,
            "clientOrderId": "btcidr-buy-1",
            "side": "SELL",
            "type": "LIMIT",
            "price": "421004000",
            "origQty": "4988.0",
            "executedQty": "0.0",
            "fullOrderId": "btcidr-limit-6423"
        }"#;
        let response: OrderResponse = serde_json::from_str(payload).expect("order");
        assert_eq!(response.order_id, "6423");
        assert_eq!(response.price, Some(Decimal::from(421_004_000)));
        assert_eq!(response.orig_qty, Some(Decimal::from(4988)));
    }

    #[test]
    fn parses_account_with_zero_flags() {
        let payload = r#"{
            "canTrade": true,
            "canWithdraw": false,
            "canWithdrawFiat": true,
            "accountType": "individual",
            "balances": [{"asset": "BTC", "free": "4723846.89208129", "locked": "0.00000000"}],
            "uid": 1776329213
        }"#;
        let account: AccountInfo = serde_json::from_str(payload).expect("account");
        assert!(account.can_trade);
        assert_eq!(account.free("btc"), Decimal::new(472_384_689_208_129, 8));
        assert_eq!(account.uid, Some(1_776_329_213));
    }

    #[test]
    fn parses_open_order_list_and_status() {
        let payload = r#"[{
            "symbol": "BTCIDR",
            "orderId": 6423,
            "clientOrderId": "clientx-sj82ks82j",
            "side": "SELL",
            "price": "421004000",
            "stopPrice": "135632",
            "origQty": "0.02000000",
            "executedQty": "0",
            "status": "NEW",
            "type": "LIMIT",
            "time": 1723442692520,
            "fullOrderId": "btcidr-limit-6423"
        }]"#;
        let orders: Vec<OpenOrder> = serde_json::from_str(payload).expect("open orders");
        assert_eq!(orders[0].parsed_status(), Some(OrderStatus::New));
        assert_eq!(orders[0].parsed_side(), Some(Side::Sell));
    }

    #[test]
    fn parses_trade_history_row() {
        let payload = r#"{"data": [{
            "tradeId": "72057594037936570",
            "orderId": "aaveidr-limit-3568",
            "clientOrderId": "clientx-1",
            "symbol": "aaveidr",
            "price": "1564455",
            "qty": "0.1",
            "quoteQty": "156445",
            "commission": "468",
            "commissionAsset": "idr",
            "isBuyer": false,
            "isMaker": false,
            "time": 1723442692520
        }]}"#;
        let trades: MyTradesResponse = serde_json::from_str(payload).expect("trades");
        assert_eq!(trades.data[0].qty, Decimal::new(1, 1));
        assert_eq!(trades.data[0].commission, Some(Decimal::from(468)));
        assert_eq!(trades.data[0].is_maker, Some(false));
    }

    #[test]
    fn limit_order_body_is_stable() {
        let request = CreateOrderRequest::limit("BTCIDR", Side::Buy, Decimal::from(1000), Decimal::new(5, 1))
            .with_client_order_id("btcidr-buy-1");
        assert_eq!(
            request.to_form_body(),
            "symbol=BTCIDR&side=BUY&type=LIMIT&price=1000&quantity=0.5&newClientOrderId=btcidr-buy-1&timeInForce=GTC&selfTradePreventionMode=EXPIRE_MAKER"
        );
        assert!(request.validate().is_ok());
    }

    #[test]
    fn client_order_id_validation_rejects_bad_characters() {
        let request = CreateOrderRequest::limit("BTCIDR", Side::Buy, Decimal::ONE, Decimal::ONE)
            .with_client_order_id("id dengan spasi");
        assert!(request.validate().is_err());
    }

    #[test]
    fn market_buy_requires_quote_quantity() {
        let request = CreateOrderRequest::market_buy_quote("BTCIDR", Decimal::from(10_000));
        assert!(request.validate().is_ok());
        assert!(request.to_form_body().contains("quoteOrderQty=10000"));
    }
}
