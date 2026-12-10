use indodax_smc::{
    Bias, Candle, OrderBlockFilter, OrderBlockMitigation, SmcConfig, SmcEngine, SmcError, StructureKind, ZoneKind,
};
use rust_decimal::Decimal;

fn bar(index: i64, open: i64, high: i64, low: i64, close: i64) -> Candle {
    Candle::new(
        1_700_000_000 + index * 900,
        Decimal::from(open),
        Decimal::from(high),
        Decimal::from(low),
        Decimal::from(close),
        Decimal::from(10),
    )
}

fn test_config() -> SmcConfig {
    SmcConfig {
        swing_length: 3,
        internal_length: 2,
        equal_length: 2,
        equal_threshold: Decimal::new(1, 1),
        atr_length: 3,
        order_block_filter: OrderBlockFilter::Atr,
        order_block_mitigation: OrderBlockMitigation::HighLow,
        confluence_filter: false,
        max_order_blocks: 20,
        detect_equal_highs_lows: true,
        history_limit: 10_000,
    }
}

fn bullish_break_dataset() -> Vec<Candle> {
    vec![
        bar(0, 100, 101, 99, 100),
        bar(1, 100, 102, 100, 101),
        bar(2, 101, 103, 101, 102),
        bar(3, 102, 104, 102, 103),
        bar(4, 103, 105, 103, 104),
        bar(5, 104, 103, 101, 102),
        bar(6, 102, 102, 100, 101),
        bar(7, 101, 101, 99, 100),
        bar(8, 100, 106, 100, 106),
        bar(9, 105, 106, 98, 98),
    ]
}

#[test]
fn swing_pivots_are_confirmed_after_length_bars() {
    let mut engine = SmcEngine::new(test_config()).expect("engine");
    let candles = bullish_break_dataset();
    let events = engine.feed(&candles[..8]).expect("feed");

    assert_eq!(events[3].trailing_low, Some(Decimal::from(99)));
    assert_eq!(events[7].trailing_high, Some(Decimal::from(105)));
    assert_eq!(events[6].swing_bias, Bias::Neutral);
}

#[test]
fn bullish_bos_creates_order_block_from_lowest_parsed_low() {
    let mut engine = SmcEngine::new(test_config()).expect("engine");
    let candles = bullish_break_dataset();
    let events = engine.feed(&candles[..9]).expect("feed");

    let break_event = events[8]
        .swing_structures
        .iter()
        .find(|event| event.direction == Bias::Bullish)
        .expect("BOS bullish pada bar 8");
    assert_eq!(break_event.kind, StructureKind::Bos);
    assert_eq!(break_event.level, Decimal::from(105));
    assert_eq!(break_event.break_index, 8);
    assert_eq!(break_event.pivot_index, 4);
    assert!(!break_event.internal);
    assert_eq!(events[8].swing_bias, Bias::Bullish);

    let block = events[8].new_swing_order_blocks.first().expect("order block");
    assert_eq!(block.top, Decimal::from(101));
    assert_eq!(block.bottom, Decimal::from(99));
    assert_eq!(block.bar_index, 7);
    assert_eq!(block.bias, Bias::Bullish);
    assert_eq!(engine.swing_order_blocks().len(), 1);
}

#[test]
fn order_block_is_mitigated_when_low_breaks_bottom() {
    let mut engine = SmcEngine::new(test_config()).expect("engine");
    let candles = bullish_break_dataset();
    let events = engine.feed(&candles).expect("feed");

    assert!(events[8].mitigated_swing_order_blocks.is_empty());
    let mitigated = events[9].mitigated_swing_order_blocks.first().expect("mitigasi");
    assert_eq!(mitigated.order_block.bottom, Decimal::from(99));
    assert_eq!(mitigated.price, Decimal::from(98));
    assert!(!mitigated.by_close);
    assert!(engine.swing_order_blocks().iter().all(|block| block.bias.is_bearish()));
}

#[test]
fn close_mitigation_requires_close_below_block() {
    let mut config = test_config();
    config.order_block_mitigation = OrderBlockMitigation::Close;
    let mut engine = SmcEngine::new(config).expect("engine");
    let mut candles = bullish_break_dataset();
    candles[9] = bar(9, 105, 106, 98, 104);
    candles.push(bar(10, 104, 104, 98, 98));
    let events = engine.feed(&candles).expect("feed");
    assert!(events[9].mitigated_swing_order_blocks.is_empty());
    let mitigated = events[10].mitigated_swing_order_blocks.first().expect("mitigasi close");
    assert!(mitigated.by_close);
    assert_eq!(mitigated.price, Decimal::from(98));
}

#[test]
fn premium_and_discount_zones_follow_pine_formula() {
    let mut engine = SmcEngine::new(test_config()).expect("engine");
    let candles = bullish_break_dataset();
    engine.feed(&candles[..9]).expect("feed");
    let zones = engine.zones().expect("zona");
    assert_eq!(zones.top, Decimal::from(106));
    assert_eq!(zones.bottom, Decimal::from(99));
    assert_eq!(zones.premium_bottom, Decimal::new(10565, 2));
    assert_eq!(zones.discount_top, Decimal::new(9935, 2));
    assert_eq!(zones.equilibrium_top, Decimal::new(102675, 3));
    assert_eq!(zones.equilibrium_bottom, Decimal::new(102325, 3));
    assert_eq!(zones.classify(Decimal::from(106)), ZoneKind::Premium);
    assert_eq!(zones.classify(Decimal::from(103)), ZoneKind::Equilibrium);
    assert_eq!(zones.classify(Decimal::from(99)), ZoneKind::Discount);
}

#[test]
fn atr_warms_up_before_becoming_available() {
    let mut engine = SmcEngine::new(test_config()).expect("engine");
    assert!(engine.atr().is_none());
    let events = engine.feed(&bullish_break_dataset()[..3]).expect("feed");
    assert!(events[0].atr.is_none());
    assert!(events[1].atr.is_none());
    assert_eq!(events[2].atr, Some(Decimal::from(2)));
    assert!(!events[2].high_volatility_bar);
}

#[test]
fn high_volatility_bar_swaps_parsed_extremes() {
    let mut config = test_config();
    config.order_block_filter = OrderBlockFilter::CumulativeMeanRange;
    let mut engine = SmcEngine::new(config).expect("engine");
    let mut candles = bullish_break_dataset();
    candles[7] = bar(7, 101, 120, 99, 100);
    let events = engine.feed(&candles[..8]).expect("feed");
    assert!(events[7].high_volatility_bar);
}

#[test]
fn equal_highs_are_detected_within_threshold() {
    let mut config = test_config();
    config.equal_length = 2;
    config.equal_threshold = Decimal::new(5, 1);
    config.atr_length = 2;
    let candles = vec![
        bar(0, 100, 110, 99, 105),
        bar(1, 105, 108, 100, 106),
        bar(2, 106, 112, 104, 110),
        bar(3, 110, 108, 103, 104),
        bar(4, 104, 107, 101, 102),
        bar(5, 102, 113, 102, 112),
        bar(6, 112, 109, 105, 106),
        bar(7, 106, 108, 104, 105),
    ];
    let mut engine = SmcEngine::new(config).expect("engine");
    let events = engine.feed(&candles).expect("feed");
    assert!(events.iter().any(|event| !event.equal_highs.is_empty()));
}

#[test]
fn non_monotonic_timestamps_are_rejected() {
    let mut engine = SmcEngine::new(test_config()).expect("engine");
    let candles = bullish_break_dataset();
    engine.update(candles[0]).expect("bar pertama");
    let error = engine.update(candles[0]).expect_err("harus menolak");
    assert!(matches!(error, SmcError::NonMonotonicTime { .. }));
}

#[test]
fn history_limit_is_enforced() {
    let mut config = test_config();
    config.history_limit = 4;
    let mut engine = SmcEngine::new(config).expect("engine");
    for index in 0..4 {
        engine.update(bar(index, 100, 101, 99, 100)).expect("masih boleh");
    }
    assert!(matches!(engine.update(bar(4, 100, 101, 99, 100)), Err(SmcError::HistoryLimit(4))));
}

#[test]
fn invalid_configuration_is_rejected() {
    let mut config = test_config();
    config.equal_threshold = Decimal::new(9, 1);
    assert!(SmcEngine::new(config).is_err());
}

#[test]
fn choch_is_emitted_when_bias_flips() {
    let mut config = test_config();
    config.swing_length = 3;
    let mut engine = SmcEngine::new(config).expect("engine");
    let events = engine.feed(&bullish_break_dataset()).expect("feed");
    let bearish_break = events
        .iter()
        .flat_map(|event| event.swing_structures.iter())
        .find(|event| event.direction == Bias::Bearish)
        .expect("break bearish");
    assert_eq!(bearish_break.kind, StructureKind::Choch);
    assert_eq!(bearish_break.level, Decimal::from(99));
    assert_eq!(bearish_break.break_index, 9);
}

#[test]
fn order_block_list_never_exceeds_configured_capacity() {
    let mut config = test_config();
    config.max_order_blocks = 3;
    let mut engine = SmcEngine::new(config).expect("engine");
    let mut price = 100_i64;
    let mut direction = 1_i64;
    for index in 0..400 {
        if index % 3 == 0 {
            direction = -direction;
        }
        price += direction * 2;
        let candle = bar(index, price, price + 3, price - 3, price + direction);
        engine.update(candle).expect("bar");
    }
    assert!(engine.swing_order_blocks().len() <= 3);
    assert!(engine.internal_order_blocks().len() <= 3);
}
