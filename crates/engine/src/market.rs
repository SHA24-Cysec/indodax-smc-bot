use std::collections::HashMap;
use std::sync::Arc;

pub const STABLE_COIN_BASES: &[&str] =
    &["usdt", "usdc", "busd", "tusd", "dai", "fdusd", "usdd", "pyusd", "usde", "usdp", "gusd", "usds", "rlusd", "idrt"];

pub fn is_stable_coin_pair(pair: &str) -> bool {
    let dasar = pair.strip_suffix("idr").unwrap_or(pair);
    STABLE_COIN_BASES.contains(&dasar)
}

use indodax_api::{ApiError, MarketEvent, Meter, MeterSnapshot, PairInfo, PublicClient};

use crate::error::EngineError;
use indodax_smc::{Candle, Timeframe};
use indodax_storage::MarketCache;
use rust_decimal::Decimal;

use crate::config::EngineConfig;

#[derive(Debug, Clone)]
pub struct PairMeta {
    pub pair: String,
    pub symbol: String,
    pub base_currency: String,
    pub quantity_step: Decimal,
    pub price_step: Decimal,
    pub min_quantity: Decimal,
    pub min_notional_idr: Decimal,
    pub fee_taker_percent: Option<Decimal>,
    pub fee_maker_percent: Option<Decimal>,
    pub available: bool,
}

impl From<&PairInfo> for PairMeta {
    fn from(value: &PairInfo) -> Self {
        PairMeta {
            pair: value.id.to_ascii_lowercase(),
            symbol: value.symbol.to_ascii_uppercase(),
            base_currency: value.base_currency.to_ascii_lowercase(),
            quantity_step: value.quantity_step(),
            price_step: value.price_step(),
            min_quantity: value.min_quantity(),
            min_notional_idr: value.min_notional_idr(),
            fee_taker_percent: value.fee_taker_percent(),
            fee_maker_percent: value.fee_maker_percent(),
            available: value.is_available(),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct MarketSnapshot {
    pub prices: HashMap<String, Decimal>,
    pub volumes: HashMap<String, Decimal>,
    pub fetched_at: i64,
    pub source: String,
}

pub struct MarketData {
    public: Arc<PublicClient>,
    meter: Arc<Meter>,
    cache: Option<MarketCache>,
    pairs: HashMap<String, PairMeta>,
    snapshot: MarketSnapshot,
    bytes_used: u64,
}

impl MarketData {
    pub fn new(public: Arc<PublicClient>, cache: Option<MarketCache>) -> Self {
        let meter = public.meter();
        MarketData { public, meter, cache, pairs: HashMap::new(), snapshot: MarketSnapshot::default(), bytes_used: 0 }
    }

    pub fn meter_snapshot(&self) -> MeterSnapshot {
        self.meter.snapshot()
    }

    pub fn cache_enabled(&self) -> bool {
        self.cache.is_some()
    }

    pub fn cache(&self) -> Option<&MarketCache> {
        self.cache.as_ref()
    }

    pub fn cache_mut(&mut self) -> Option<&mut MarketCache> {
        self.cache.as_mut()
    }

    pub fn snapshot(&self) -> &MarketSnapshot {
        &self.snapshot
    }

    pub fn bytes_used(&self) -> u64 {
        self.bytes_used
    }

    pub fn pair(&self, pair: &str) -> Option<&PairMeta> {
        let key = pair.to_ascii_lowercase();
        self.pairs.get(&key)
    }

    pub fn pairs(&self) -> Vec<&PairMeta> {
        self.pairs.values().collect()
    }

    pub fn set_pairs(&mut self, pairs: Vec<PairInfo>) {
        self.pairs.clear();
        for pair in pairs {
            let meta = PairMeta::from(&pair);
            self.pairs.insert(meta.pair.clone(), meta);
        }
    }

    pub async fn load_pairs(&mut self) -> Result<usize, ApiError> {
        let pairs = self.public.pairs().await?;
        self.set_pairs(pairs);
        Ok(self.pairs.len())
    }

    pub async fn refresh_summaries(&mut self) -> Result<usize, ApiError> {
        let summaries = self.public.summaries().await?;
        self.snapshot.prices.clear();
        self.snapshot.volumes.clear();
        for (key, ticker) in &summaries.tickers {
            let pair = indodax_api::normalize_pair(key);
            if let Some(last) = ticker.last {
                self.snapshot.prices.insert(pair.clone(), last);
            }
            if let Some(volume) = ticker.extra.get("vol_idr").and_then(|value| match value {
                serde_json::Value::String(text) => text.parse::<Decimal>().ok(),
                serde_json::Value::Number(number) => number.to_string().parse::<Decimal>().ok(),
                _ => None,
            }) {
                self.snapshot.volumes.insert(pair, volume);
            }
        }
        self.snapshot.fetched_at = crate::runner::now_ms();
        self.snapshot.source = "REST /api/summaries".to_string();
        Ok(self.snapshot.prices.len())
    }

    pub fn apply_market_event(&mut self, event: &MarketEvent) {
        match event {
            MarketEvent::Summary(rows) => {
                for row in rows {
                    let pair = indodax_api::normalize_pair(&row.pair);
                    self.snapshot.prices.insert(pair.clone(), row.last);
                    self.snapshot.volumes.insert(pair, row.volume_idr_24h);
                }
                self.snapshot.fetched_at = crate::runner::now_ms();
                self.snapshot.source = "WebSocket market:summary-24h".to_string();
            }
            MarketEvent::ChartTick { pair, ticks } => {
                if let Some(last) = ticks.last() {
                    self.snapshot.prices.insert(indodax_api::normalize_pair(pair), last.price);
                }
            }
            MarketEvent::TradeActivity { pair, trades } => {
                if let Some(last) = trades.last() {
                    self.snapshot.prices.insert(indodax_api::normalize_pair(pair), last.price);
                }
            }
            _ => {}
        }
    }

    pub fn price(&self, pair: &str) -> Option<Decimal> {
        self.snapshot.prices.get(&pair.to_ascii_lowercase()).copied()
    }

    pub fn volume(&self, pair: &str) -> Decimal {
        self.snapshot.volumes.get(&pair.to_ascii_lowercase()).copied().unwrap_or(Decimal::ZERO)
    }

    pub fn ranked_idr_pairs(&self, config: &EngineConfig) -> Vec<(String, Decimal)> {
        let excluded: Vec<String> =
            config.scanner.exclude_pairs.iter().map(|value| value.to_ascii_lowercase()).collect();
        let mut ranked: Vec<(String, Decimal)> = self
            .pairs
            .values()
            .filter(|meta| meta.available)
            .filter(|meta| meta.base_currency == "idr")
            .filter(|meta| !excluded.contains(&meta.pair))
            .filter(|meta| !config.scanner.exclude_stablecoins || !is_stable_coin_pair(&meta.pair))
            .map(|meta| (meta.pair.clone(), self.volume(&meta.pair)))
            .filter(|(_, volume)| *volume >= config.scanner.min_volume_idr_24h)
            .collect();
        ranked.sort_by(|left, right| right.1.cmp(&left.1).then_with(|| left.0.cmp(&right.0)));
        ranked
    }

    pub async fn ensure_candles(
        &mut self,
        pair: &str,
        timeframe: Timeframe,
        lookback: usize,
        now_seconds: i64,
    ) -> Result<Vec<Candle>, EngineError> {
        let Some(meta) = self.pairs.get(&pair.to_ascii_lowercase()).cloned() else {
            return Ok(Vec::new());
        };
        let step = timeframe.seconds();
        let current_bucket = timeframe.bucket_start(now_seconds);
        let cache_cursor = match self.cache.as_ref() {
            Some(cache) => cache.last_open_time(&meta.pair, timeframe).map_err(EngineError::from)?,
            None => None,
        };
        let from = match cache_cursor {
            Some(value) => value + step,
            None => current_bucket - step * lookback as i64,
        };
        if from >= current_bucket {
            return Ok(Vec::new());
        }
        let rows = self.public.history_v2(&meta.symbol, timeframe.api_value(), from, current_bucket).await?;
        let mut candles = Vec::with_capacity(rows.len());
        for row in rows {
            let open_time = row.timestamp_seconds();
            if open_time + step > now_seconds {
                continue;
            }
            candles.push(Candle::new(
                open_time,
                row.open,
                row.high,
                row.low,
                row.close,
                row.volume.unwrap_or(Decimal::ZERO),
            ));
        }
        self.bytes_used += candles.len() as u64 * 110;
        if let Some(cache) = self.cache.as_mut() {
            cache.upsert_many(&meta.pair, timeframe, &candles).map_err(EngineError::from)?;
        }
        Ok(candles)
    }

    pub fn candles(&self, pair: &str, timeframe: Timeframe, limit: usize) -> Vec<Candle> {
        match self.cache.as_ref() {
            Some(cache) => cache.latest(pair, timeframe, limit).unwrap_or_default(),
            None => Vec::new(),
        }
    }

    pub fn candles_since(&self, pair: &str, timeframe: Timeframe, since: i64) -> Vec<Candle> {
        match self.cache.as_ref() {
            Some(cache) => cache.range(pair, timeframe, since, i64::MAX).unwrap_or_default(),
            None => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use indodax_api::Meter;
    use indodax_api::PublicConfig;
    use indodax_api::RateLimiter;

    fn market_with_cache() -> MarketData {
        let client = PublicClient::new(PublicConfig::default(), Arc::new(RateLimiter::new()), Arc::new(Meter::new()))
            .expect("klien");
        MarketData::new(Arc::new(client), Some(MarketCache::open_in_memory().expect("cache")))
    }

    fn pair_json(id: &str) -> PairInfo {
        serde_json::from_value(serde_json::json!({
            "id": id,
            "symbol": id.to_ascii_uppercase(),
            "base_currency": "idr",
            "traded_currency": id.trim_end_matches("idr"),
            "quantity_increment": "0.00000001",
            "price_precision": 1
        }))
        .expect("pair")
    }

    #[test]
    fn ranked_pairs_filter_by_volume_and_availability() {
        let mut market = market_with_cache();
        market.set_pairs(vec![pair_json("btcidr"), pair_json("ethidr"), pair_json("dogidr")]);
        market.snapshot.volumes.insert("btcidr".to_string(), Decimal::from(5_000_000_000_i64));
        market.snapshot.volumes.insert("ethidr".to_string(), Decimal::from(1_000_000_000_i64));
        market.snapshot.volumes.insert("dogidr".to_string(), Decimal::from(100_000_000_i64));
        let config = EngineConfig::default();
        let ranked = market.ranked_idr_pairs(&config);
        assert_eq!(ranked.len(), 2);
        assert_eq!(ranked[0].0, "btcidr");
        assert_eq!(ranked[1].0, "ethidr");
    }

    #[test]
    fn exclusion_list_is_respected() {
        let mut market = market_with_cache();
        market.set_pairs(vec![pair_json("btcidr")]);
        market.snapshot.volumes.insert("btcidr".to_string(), Decimal::from(9_000_000_000_i64));
        let mut config = EngineConfig::default();
        config.scanner.exclude_pairs.push("btcidr".to_string());
        assert!(market.ranked_idr_pairs(&config).is_empty());
    }

    #[test]
    fn stablecoin_pairs_are_excluded_by_default() {
        let mut market = market_with_cache();
        market.set_pairs(vec![pair_json("btcidr"), pair_json("usdtidr"), pair_json("usdcidr")]);
        market.snapshot.volumes.insert("btcidr".to_string(), Decimal::from(9_000_000_000_i64));
        market.snapshot.volumes.insert("usdtidr".to_string(), Decimal::from(90_000_000_000_i64));
        market.snapshot.volumes.insert("usdcidr".to_string(), Decimal::from(50_000_000_000_i64));
        let config = EngineConfig::default();
        let ranked = market.ranked_idr_pairs(&config);
        assert_eq!(ranked.len(), 1);
        assert_eq!(ranked[0].0, "btcidr");

        let mut izin = EngineConfig::default();
        izin.scanner.exclude_stablecoins = false;
        assert_eq!(market.ranked_idr_pairs(&izin).len(), 3);
    }

    #[test]
    fn stable_coin_pair_detection() {
        assert!(is_stable_coin_pair("usdtidr"));
        assert!(is_stable_coin_pair("usdcidr"));
        assert!(is_stable_coin_pair("idrtidr"));
        assert!(!is_stable_coin_pair("btcidr"));
        assert!(!is_stable_coin_pair("ethidr"));
    }

    #[test]
    fn market_events_update_price_and_volume() {
        let mut market = market_with_cache();
        let event = MarketEvent::Summary(vec![indodax_api::ws_market::SummaryRow {
            pair: "btcidr".to_string(),
            timestamp: 1,
            last: Decimal::from(117_000_000),
            low_24h: Decimal::from(100),
            high_24h: Decimal::from(200),
            open_24h: Decimal::from(150),
            volume_idr_24h: Decimal::from(25_000_000_000_i64),
            volume_coin_24h: Decimal::from(200),
        }]);
        market.apply_market_event(&event);
        assert_eq!(market.price("BTCIDR"), Some(Decimal::from(117_000_000)));
        assert_eq!(market.volume("btcidr"), Decimal::from(25_000_000_000_i64));
        assert_eq!(market.snapshot.source, "WebSocket market:summary-24h");
    }
}
