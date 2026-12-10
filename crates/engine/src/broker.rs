use std::collections::HashMap;

use indodax_api::{CreateOrderRequest, PrivateClient, Side};
use indodax_risk::Instrument;
use indodax_storage::Mode;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::error::EngineError;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlacedOrder {
    pub pair: String,
    pub client_order_id: String,
    pub exchange_order_id: Option<String>,
    pub side: String,
    pub order_type: String,
    pub price: Option<Decimal>,
    pub quantity: Option<Decimal>,
    pub status: String,
    pub purpose: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FillEvent {
    pub pair: String,
    pub client_order_id: String,
    pub exchange_order_id: Option<String>,
    pub price: Decimal,
    pub quantity: Decimal,
    pub quote_quantity: Decimal,
    pub fee_idr: Decimal,
    pub is_maker: bool,
    pub at: i64,
    pub purpose: String,
}

impl FillEvent {
    pub fn is_entry(&self) -> bool {
        self.purpose == "ENTRY"
    }
}

#[derive(Debug, Clone)]
struct PaperOrder {
    pair: String,
    client_order_id: String,
    limit_price: Decimal,
    quantity: Decimal,
    created_at: i64,
    purpose: String,
}

#[derive(Debug)]
pub struct PaperBroker {
    free_idr: Decimal,
    locked_idr: Decimal,
    coins: HashMap<String, Decimal>,
    pending: HashMap<String, PaperOrder>,
    instruments: HashMap<String, Instrument>,
    slippage_percent: Decimal,
}

impl PaperBroker {
    pub fn new(
        initial_equity_idr: Decimal,
        instruments: HashMap<String, Instrument>,
        slippage_percent: Decimal,
    ) -> Self {
        PaperBroker {
            free_idr: initial_equity_idr,
            locked_idr: Decimal::ZERO,
            coins: HashMap::new(),
            pending: HashMap::new(),
            instruments,
            slippage_percent,
        }
    }

    pub fn free_idr(&self) -> Decimal {
        self.free_idr
    }

    pub fn locked_idr(&self) -> Decimal {
        self.locked_idr
    }

    pub fn coin_balance(&self, pair: &str) -> Decimal {
        self.coins.get(&pair.to_ascii_lowercase()).copied().unwrap_or(Decimal::ZERO)
    }

    pub fn coin_value(&self, prices: &HashMap<String, Decimal>) -> Decimal {
        self.coins
            .iter()
            .map(|(pair, quantity)| prices.get(pair).map(|price| *price * *quantity).unwrap_or(Decimal::ZERO))
            .sum()
    }

    pub fn equity(&self, prices: &HashMap<String, Decimal>) -> Decimal {
        self.free_idr + self.locked_idr + self.coin_value(prices)
    }

    pub fn pending_count(&self) -> usize {
        self.pending.len()
    }

    pub fn place_limit_buy(
        &mut self,
        pair: &str,
        price: Decimal,
        quantity: Decimal,
        client_order_id: &str,
        at: i64,
    ) -> Result<PlacedOrder, EngineError> {
        let instrument = self.instrument(pair)?;
        let notional = price * quantity;
        let fee = notional * instrument.fee_maker();
        let total = notional + fee;
        if total > self.free_idr {
            return Err(EngineError::Risk(indodax_risk::RiskError::InsufficientBalance {
                required: total.normalize().to_string(),
                available: self.free_idr.normalize().to_string(),
            }));
        }
        self.free_idr -= total;
        self.locked_idr += total;
        self.pending.insert(
            client_order_id.to_string(),
            PaperOrder {
                pair: pair.to_ascii_lowercase(),
                client_order_id: client_order_id.to_string(),
                limit_price: price,
                quantity,
                created_at: at,
                purpose: "ENTRY".to_string(),
            },
        );
        Ok(PlacedOrder {
            pair: pair.to_ascii_lowercase(),
            client_order_id: client_order_id.to_string(),
            exchange_order_id: Some(format!("paper-{client_order_id}")),
            side: "BUY".to_string(),
            order_type: "LIMIT".to_string(),
            price: Some(price),
            quantity: Some(quantity),
            status: "NEW".to_string(),
            purpose: "ENTRY".to_string(),
        })
    }

    pub fn market_sell(
        &mut self,
        pair: &str,
        quantity: Decimal,
        price_hint: Decimal,
        client_order_id: &str,
        purpose: &str,
        at: i64,
    ) -> Result<(PlacedOrder, FillEvent), EngineError> {
        let instrument = self.instrument(pair)?;
        let balance = self.coin_balance(pair);
        let quantity = quantity.min(balance);
        if quantity <= Decimal::ZERO {
            return Err(EngineError::InvalidQuantity(pair.to_string()));
        }
        let slippage = price_hint * self.slippage_percent / Decimal::from(100);
        let price = (price_hint - slippage).max(Decimal::ZERO);
        let quote = price * quantity;
        let fee = quote * instrument.fee_taker();
        self.coins.insert(pair.to_ascii_lowercase(), balance - quantity);
        self.free_idr += quote - fee;
        let order = PlacedOrder {
            pair: pair.to_ascii_lowercase(),
            client_order_id: client_order_id.to_string(),
            exchange_order_id: Some(format!("paper-{client_order_id}")),
            side: "SELL".to_string(),
            order_type: "MARKET".to_string(),
            price: None,
            quantity: Some(quantity),
            status: "FILLED".to_string(),
            purpose: purpose.to_string(),
        };
        let fill = FillEvent {
            pair: pair.to_ascii_lowercase(),
            client_order_id: client_order_id.to_string(),
            exchange_order_id: order.exchange_order_id.clone(),
            price,
            quantity,
            quote_quantity: quote,
            fee_idr: fee,
            is_maker: false,
            at,
            purpose: purpose.to_string(),
        };
        Ok((order, fill))
    }

    pub fn cancel(&mut self, client_order_id: &str) -> bool {
        if let Some(order) = self.pending.remove(client_order_id) {
            let instrument = self.instruments.get(&order.pair);
            let notional = order.limit_price * order.quantity;
            let fee = instrument.map(|value| notional * value.fee_maker()).unwrap_or(Decimal::ZERO);
            self.locked_idr -= notional + fee;
            self.free_idr += notional + fee;
            true
        } else {
            false
        }
    }

    pub fn on_price(&mut self, pair: &str, price: Decimal, at: i64) -> Vec<FillEvent> {
        let key = pair.to_ascii_lowercase();
        let ready: Vec<String> = self
            .pending
            .values()
            .filter(|order| order.pair == key && price <= order.limit_price)
            .map(|order| order.client_order_id.clone())
            .collect();
        let mut fills = Vec::new();
        for client_order_id in ready {
            if let Some(order) = self.pending.remove(&client_order_id) {
                let instrument = self.instruments.get(&order.pair);
                let notional = order.limit_price * order.quantity;
                let fee = instrument.map(|value| notional * value.fee_maker()).unwrap_or(Decimal::ZERO);
                self.locked_idr -= notional + fee;
                let balance = self.coin_balance(&order.pair);
                self.coins.insert(order.pair.clone(), balance + order.quantity);
                fills.push(FillEvent {
                    pair: order.pair,
                    client_order_id: order.client_order_id,
                    exchange_order_id: Some(format!("paper-{client_order_id}")),
                    price: order.limit_price,
                    quantity: order.quantity,
                    quote_quantity: notional,
                    fee_idr: fee,
                    is_maker: true,
                    at,
                    purpose: order.purpose,
                });
            }
        }
        fills
    }

    pub fn pending_orders(&self) -> Vec<(String, String, Decimal, i64)> {
        self.pending
            .values()
            .map(|order| (order.pair.clone(), order.client_order_id.clone(), order.limit_price, order.created_at))
            .collect()
    }

    fn instrument(&self, pair: &str) -> Result<&Instrument, EngineError> {
        self.instruments.get(&pair.to_ascii_lowercase()).ok_or_else(|| EngineError::UnknownPair(pair.to_string()))
    }
}

#[derive(Debug)]
pub struct LiveBroker {
    client: PrivateClient,
    instruments: HashMap<String, Instrument>,
}

impl LiveBroker {
    pub fn new(client: PrivateClient, instruments: HashMap<String, Instrument>) -> Self {
        LiveBroker { client, instruments }
    }

    pub fn client(&self) -> &PrivateClient {
        &self.client
    }

    pub async fn place_limit_buy(
        &self,
        pair: &str,
        price: Decimal,
        quantity: Decimal,
        client_order_id: &str,
    ) -> Result<PlacedOrder, EngineError> {
        let instrument = self.instrument(pair)?;
        let symbol = pair.to_ascii_uppercase();
        let price = indodax_api::private_rest::quantize_nearest(price, instrument.price_step);
        let quantity = indodax_api::private_rest::quantize_floor(quantity, instrument.quantity_step);
        if quantity <= Decimal::ZERO {
            return Err(EngineError::InvalidQuantity(pair.to_string()));
        }
        let request =
            CreateOrderRequest::limit(symbol, Side::Buy, price, quantity).with_client_order_id(client_order_id);
        let response = self.client.create_order(&request).await?;
        Ok(PlacedOrder {
            pair: pair.to_ascii_lowercase(),
            client_order_id: client_order_id.to_string(),
            exchange_order_id: Some(response.order_id.clone()),
            side: "BUY".to_string(),
            order_type: "LIMIT".to_string(),
            price: Some(price),
            quantity: Some(quantity),
            status: response.status.clone().unwrap_or_else(|| "NEW".to_string()),
            purpose: "ENTRY".to_string(),
        })
    }

    pub async fn market_sell(
        &self,
        pair: &str,
        quantity: Decimal,
        client_order_id: &str,
        purpose: &str,
    ) -> Result<PlacedOrder, EngineError> {
        let instrument = self.instrument(pair)?;
        let symbol = pair.to_ascii_uppercase();
        let quantity = indodax_api::private_rest::quantize_floor(quantity, instrument.quantity_step);
        if quantity <= Decimal::ZERO {
            return Err(EngineError::InvalidQuantity(pair.to_string()));
        }
        let request = CreateOrderRequest::market_sell(symbol, quantity).with_client_order_id(client_order_id);
        let response = self.client.create_order(&request).await?;
        Ok(PlacedOrder {
            pair: pair.to_ascii_lowercase(),
            client_order_id: client_order_id.to_string(),
            exchange_order_id: Some(response.order_id.clone()),
            side: "SELL".to_string(),
            order_type: "MARKET".to_string(),
            price: None,
            quantity: Some(quantity),
            status: response.status.clone().unwrap_or_else(|| "NEW".to_string()),
            purpose: purpose.to_string(),
        })
    }

    pub async fn cancel(&self, pair: &str, client_order_id: &str) -> Result<(), EngineError> {
        self.client.cancel_by_client_id(&pair.to_ascii_uppercase(), client_order_id).await?;
        Ok(())
    }

    fn instrument(&self, pair: &str) -> Result<&Instrument, EngineError> {
        self.instruments.get(&pair.to_ascii_lowercase()).ok_or_else(|| EngineError::UnknownPair(pair.to_string()))
    }
}

pub enum Broker {
    Paper(PaperBroker),
    Live(LiveBroker),
}

impl Broker {
    pub fn mode(&self) -> Mode {
        match self {
            Broker::Paper(_) => Mode::Paper,
            Broker::Live(_) => Mode::Live,
        }
    }

    pub fn is_live(&self) -> bool {
        matches!(self, Broker::Live(_))
    }

    pub fn paper(&self) -> Option<&PaperBroker> {
        match self {
            Broker::Paper(broker) => Some(broker),
            Broker::Live(_) => None,
        }
    }

    pub fn paper_mut(&mut self) -> Option<&mut PaperBroker> {
        match self {
            Broker::Paper(broker) => Some(broker),
            Broker::Live(_) => None,
        }
    }

    pub async fn place_limit_buy(
        &mut self,
        pair: &str,
        price: Decimal,
        quantity: Decimal,
        client_order_id: &str,
        at: i64,
    ) -> Result<PlacedOrder, EngineError> {
        match self {
            Broker::Paper(broker) => broker.place_limit_buy(pair, price, quantity, client_order_id, at),
            Broker::Live(broker) => broker.place_limit_buy(pair, price, quantity, client_order_id).await,
        }
    }

    pub async fn market_sell(
        &mut self,
        pair: &str,
        quantity: Decimal,
        price_hint: Decimal,
        client_order_id: &str,
        purpose: &str,
        at: i64,
    ) -> Result<(PlacedOrder, Option<FillEvent>), EngineError> {
        match self {
            Broker::Paper(broker) => broker
                .market_sell(pair, quantity, price_hint, client_order_id, purpose, at)
                .map(|(order, fill)| (order, Some(fill))),
            Broker::Live(broker) => {
                broker.market_sell(pair, quantity, client_order_id, purpose).await.map(|order| (order, None))
            }
        }
    }

    pub async fn cancel(&mut self, pair: &str, client_order_id: &str) -> Result<(), EngineError> {
        match self {
            Broker::Paper(broker) => {
                broker.cancel(client_order_id);
                Ok(())
            }
            Broker::Live(broker) => broker.cancel(pair, client_order_id).await,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn instrument() -> Instrument {
        Instrument {
            pair: "btcidr".to_string(),
            quantity_step: Decimal::new(1, 8),
            price_step: Decimal::from(1000),
            min_quantity: Decimal::new(1, 5),
            min_notional_idr: Decimal::from(10_000),
            fee_taker_percent: Decimal::new(2, 1),
            fee_maker_percent: Decimal::new(1, 1),
        }
    }

    fn paper() -> PaperBroker {
        let mut instruments = HashMap::new();
        instruments.insert("btcidr".to_string(), instrument());
        PaperBroker::new(Decimal::from(10_000_000), instruments, Decimal::new(5, 2))
    }

    #[test]
    fn limit_buy_locks_balance_and_fills_on_touch() {
        let mut broker = paper();
        broker
            .place_limit_buy("btcidr", Decimal::from(100_000), Decimal::new(1, 1), "btcidr-entry-1", 1)
            .expect("order");
        assert_eq!(broker.pending_count(), 1);
        assert!(broker.free_idr() < Decimal::from(10_000_000));
        let fills = broker.on_price("btcidr", Decimal::from(99_000), 2);
        assert_eq!(fills.len(), 1);
        assert_eq!(fills[0].price, Decimal::from(100_000));
        assert!(fills[0].is_maker);
        assert_eq!(broker.coin_balance("btcidr"), Decimal::new(1, 1));
    }

    #[test]
    fn limit_buy_does_not_fill_above_price() {
        let mut broker = paper();
        broker
            .place_limit_buy("btcidr", Decimal::from(100_000), Decimal::new(1, 1), "btcidr-entry-1", 1)
            .expect("order");
        assert!(broker.on_price("btcidr", Decimal::from(101_000), 2).is_empty());
    }

    #[test]
    fn cancel_refunds_locked_balance() {
        let mut broker = paper();
        let before = broker.free_idr();
        broker
            .place_limit_buy("btcidr", Decimal::from(100_000), Decimal::new(1, 1), "btcidr-entry-1", 1)
            .expect("order");
        assert!(broker.cancel("btcidr-entry-1"));
        assert_eq!(broker.free_idr(), before);
        assert_eq!(broker.pending_count(), 0);
    }

    #[test]
    fn insufficient_balance_is_rejected() {
        let mut instruments = HashMap::new();
        instruments.insert("btcidr".to_string(), instrument());
        let mut broker = PaperBroker::new(Decimal::from(1_000), instruments, Decimal::ZERO);
        let result = broker.place_limit_buy("btcidr", Decimal::from(100_000), Decimal::new(1, 1), "x", 1);
        assert!(matches!(result, Err(EngineError::Risk(_))));
    }

    #[test]
    fn market_sell_applies_slippage_and_fee() {
        let mut broker = paper();
        broker
            .place_limit_buy("btcidr", Decimal::from(100_000), Decimal::new(1, 1), "btcidr-entry-1", 1)
            .expect("order");
        broker.on_price("btcidr", Decimal::from(100_000), 2);
        let (order, fill) = broker
            .market_sell("btcidr", Decimal::new(1, 1), Decimal::from(110_000), "btcidr-exit-2", "TAKE_PROFIT", 3)
            .expect("jual");
        assert_eq!(order.side, "SELL");
        assert!(fill.price < Decimal::from(110_000));
        assert!(fill.fee_idr > Decimal::ZERO);
        assert_eq!(broker.coin_balance("btcidr"), Decimal::ZERO);
    }

    #[test]
    fn equity_counts_coins_at_market_price() {
        let mut broker = paper();
        broker
            .place_limit_buy("btcidr", Decimal::from(100_000), Decimal::new(1, 1), "btcidr-entry-1", 1)
            .expect("order");
        broker.on_price("btcidr", Decimal::from(100_000), 2);
        let mut prices = HashMap::new();
        prices.insert("btcidr".to_string(), Decimal::from(120_000));
        let equity = broker.equity(&prices);
        assert!(equity > Decimal::from(10_000_000));
    }
}
