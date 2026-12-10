use indodax_api::PairInfo;
use indodax_risk::Instrument;
use rust_decimal::Decimal;

use crate::config::EngineConfig;

pub fn instrument_from_pair(pair: &PairInfo, config: &EngineConfig) -> Instrument {
    Instrument {
        pair: pair.id.to_ascii_lowercase(),
        quantity_step: pair.quantity_step(),
        price_step: pair.price_step(),
        min_quantity: pair.min_quantity(),
        min_notional_idr: pair.min_notional_idr(),
        fee_taker_percent: pair.fee_taker_percent().unwrap_or(config.risk.fallback_fee_taker_percent),
        fee_maker_percent: pair.fee_maker_percent().unwrap_or(config.risk.fallback_fee_maker_percent),
    }
}

pub fn round_price(price: Decimal, step: Decimal) -> Decimal {
    indodax_api::private_rest::quantize_nearest(price, step)
}

pub fn round_quantity(quantity: Decimal, step: Decimal) -> Decimal {
    indodax_api::private_rest::quantize_floor(quantity, step)
}

pub fn symbol_of(pair: &str) -> String {
    pair.to_ascii_uppercase()
}

pub fn pair_of(symbol: &str) -> String {
    symbol.to_ascii_lowercase()
}

pub fn client_order_id(pair: &str, purpose: &str, sequence: u64) -> String {
    let base = format!("{}-{}-{}", pair.to_ascii_lowercase(), purpose.to_ascii_lowercase(), sequence);
    base.chars().take(36).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair_info() -> PairInfo {
        serde_json::from_str(
            r#"{
                "id": "btcidr",
                "symbol": "BTCIDR",
                "base_currency": "idr",
                "traded_currency": "btc",
                "quantity_increment": "0.00000001",
                "price_precision": 1000,
                "trade_min_base_currency": 50000,
                "trade_min_traded_currency": 0.0001,
                "trade_fee_percent_taker": 0.2,
                "trade_fee_percent_maker": 0.1
            }"#,
        )
        .expect("pair")
    }

    #[test]
    fn instrument_reads_pair_metadata() {
        let config = EngineConfig::default();
        let instrument = instrument_from_pair(&pair_info(), &config);
        assert_eq!(instrument.pair, "btcidr");
        assert_eq!(instrument.quantity_step, Decimal::new(1, 8));
        assert_eq!(instrument.price_step, Decimal::from(1000));
        assert_eq!(instrument.min_notional_idr, Decimal::from(50_000));
        assert_eq!(instrument.fee_taker_percent, Decimal::new(2, 1));
    }

    #[test]
    fn rounding_helpers_follow_direction_rules() {
        assert_eq!(round_price(Decimal::from(1_234_600), Decimal::from(1000)), Decimal::from(1_235_000));
        assert_eq!(round_quantity(Decimal::new(1_239, 3), Decimal::new(1, 2)), Decimal::new(1_23, 2));
    }

    #[test]
    fn client_order_id_is_short_and_safe() {
        let id = client_order_id("btcidr", "entry", 42);
        assert_eq!(id, "btcidr-entry-42");
        assert!(id.len() <= 36);
        assert!(id.chars().all(|value| value.is_ascii_alphanumeric() || value == '-'));
    }

    #[test]
    fn symbol_helpers_normalize_case() {
        assert_eq!(symbol_of("btcidr"), "BTCIDR");
        assert_eq!(pair_of("BTCIDR"), "btcidr");
    }
}
