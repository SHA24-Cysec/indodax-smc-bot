use indodax_smc::Candle;
use indodax_strategy::{PartialTakeProfit, TrailingConfig};
use rust_decimal::Decimal;

#[derive(Debug, Clone, PartialEq)]
pub struct MonitoredPosition {
    pub entry_price: Decimal,
    pub quantity: Decimal,
    pub stop_price: Decimal,
    pub take_profit: Decimal,
    pub initial_risk_per_unit: Decimal,
    pub max_price: Decimal,
    pub trailing_active: bool,
    pub partial_taken: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ExitAction {
    StopLoss { price: Decimal, quantity: Decimal },
    TakeProfit { price: Decimal, quantity: Decimal },
    PartialTakeProfit { price: Decimal, quantity: Decimal, remaining: Decimal },
    TrailingStop { price: Decimal, quantity: Decimal },
}

impl ExitAction {
    pub fn reason(&self) -> &'static str {
        match self {
            ExitAction::StopLoss { .. } => "STOP_LOSS",
            ExitAction::TakeProfit { .. } => "TAKE_PROFIT",
            ExitAction::PartialTakeProfit { .. } => "PARTIAL_TAKE_PROFIT",
            ExitAction::TrailingStop { .. } => "TRAILING_STOP",
        }
    }

    pub fn price(&self) -> Decimal {
        match self {
            ExitAction::StopLoss { price, .. }
            | ExitAction::TakeProfit { price, .. }
            | ExitAction::PartialTakeProfit { price, .. }
            | ExitAction::TrailingStop { price, .. } => *price,
        }
    }

    pub fn quantity(&self) -> Decimal {
        match self {
            ExitAction::StopLoss { quantity, .. }
            | ExitAction::TakeProfit { quantity, .. }
            | ExitAction::PartialTakeProfit { quantity, .. }
            | ExitAction::TrailingStop { quantity, .. } => *quantity,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct MonitorConfig {
    pub partial: Option<PartialTakeProfit>,
    pub trailing: Option<TrailingConfig>,
    pub atr: Option<Decimal>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MonitorOutcome {
    pub exit: Option<ExitAction>,
    pub stop_price: Decimal,
    pub max_price: Decimal,
    pub trailing_active: bool,
    pub partial_taken: bool,
}

pub fn evaluate(candle: &Candle, position: &MonitoredPosition, config: &MonitorConfig) -> MonitorOutcome {
    let max_price = position.max_price.max(candle.high);
    let risk = position.initial_risk_per_unit;
    let mut trailing_active = position.trailing_active;
    if let (Some(trailing), true) = (config.trailing, risk > Decimal::ZERO) {
        let activation = position.entry_price + risk * trailing.activate_at_r;
        if max_price >= activation {
            trailing_active = true;
        }
    }

    let mut stop_price = position.stop_price;
    if trailing_active {
        if let (Some(trailing), Some(atr)) = (config.trailing, config.atr) {
            let candidate = max_price - atr * trailing.distance_atr;
            if candidate > stop_price {
                stop_price = candidate;
            }
        }
    }

    let mut partial_taken = position.partial_taken;
    let mut exit: Option<ExitAction> = None;
    let moved_stop = position.stop_price > position.entry_price - risk;

    if candle.low <= position.stop_price {
        let fill = if candle.open <= position.stop_price { candle.open } else { position.stop_price };
        exit = Some(if position.trailing_active && moved_stop {
            ExitAction::TrailingStop { price: fill, quantity: position.quantity }
        } else {
            ExitAction::StopLoss { price: fill, quantity: position.quantity }
        });
    } else if candle.high >= position.take_profit {
        let fill = if candle.open >= position.take_profit { candle.open } else { position.take_profit };
        exit = Some(ExitAction::TakeProfit { price: fill, quantity: position.quantity });
    } else if let Some(partial) = config.partial {
        if !partial_taken {
            let target = position.entry_price + risk * partial.r_multiple;
            if candle.high >= target {
                let quantity = position.quantity * partial.fraction;
                let remaining = position.quantity - quantity;
                if quantity > Decimal::ZERO && remaining > Decimal::ZERO {
                    exit = Some(ExitAction::PartialTakeProfit { price: target, quantity, remaining });
                    partial_taken = true;
                }
            }
        }
    }

    MonitorOutcome { exit, stop_price, max_price, trailing_active, partial_taken }
}

pub fn pnl_idr(position: &MonitoredPosition, exit_price: Decimal, quantity: Decimal, fees_idr: Decimal) -> Decimal {
    (exit_price - position.entry_price) * quantity - fees_idr
}

pub fn r_multiple(position: &MonitoredPosition, exit_price: Decimal) -> Decimal {
    if position.initial_risk_per_unit <= Decimal::ZERO {
        return Decimal::ZERO;
    }
    (exit_price - position.entry_price) / position.initial_risk_per_unit
}

#[cfg(test)]
mod tests {
    use super::*;

    fn position() -> MonitoredPosition {
        MonitoredPosition {
            entry_price: Decimal::from(100),
            quantity: Decimal::from(10),
            stop_price: Decimal::from(95),
            take_profit: Decimal::from(110),
            initial_risk_per_unit: Decimal::from(5),
            max_price: Decimal::from(100),
            trailing_active: false,
            partial_taken: false,
        }
    }

    fn candle(open: i64, high: i64, low: i64, close: i64) -> Candle {
        Candle::new(
            0,
            Decimal::from(open),
            Decimal::from(high),
            Decimal::from(low),
            Decimal::from(close),
            Decimal::ZERO,
        )
    }

    #[test]
    fn stop_loss_fills_at_level_when_touched() {
        let outcome = evaluate(&candle(100, 101, 94, 96), &position(), &MonitorConfig::default());
        match outcome.exit {
            Some(ExitAction::StopLoss { price, quantity }) => {
                assert_eq!(price, Decimal::from(95));
                assert_eq!(quantity, Decimal::from(10));
            }
            other => panic!("aksi tak terduga: {other:?}"),
        }
    }

    #[test]
    fn stop_loss_wins_when_both_levels_touched_in_same_candle() {
        let outcome = evaluate(&candle(100, 111, 94, 100), &position(), &MonitorConfig::default());
        assert_eq!(outcome.exit.expect("aksi").reason(), "STOP_LOSS");
    }

    #[test]
    fn gap_below_stop_fills_at_open() {
        let outcome = evaluate(&candle(90, 92, 88, 89), &position(), &MonitorConfig::default());
        match outcome.exit {
            Some(ExitAction::StopLoss { price, .. }) => assert_eq!(price, Decimal::from(90)),
            other => panic!("aksi tak terduga: {other:?}"),
        }
    }

    #[test]
    fn take_profit_requires_touch_and_fills_at_level() {
        let outcome = evaluate(&candle(100, 111, 99, 110), &position(), &MonitorConfig::default());
        match outcome.exit {
            Some(ExitAction::TakeProfit { price, .. }) => assert_eq!(price, Decimal::from(110)),
            other => panic!("aksi tak terduga: {other:?}"),
        }
    }

    #[test]
    fn partial_take_profit_reduces_remaining_quantity() {
        let config = MonitorConfig {
            partial: Some(PartialTakeProfit { r_multiple: Decimal::ONE, fraction: Decimal::new(5, 1) }),
            trailing: None,
            atr: None,
        };
        let outcome = evaluate(&candle(100, 106, 99, 105), &position(), &config);
        match outcome.exit {
            Some(ExitAction::PartialTakeProfit { price, quantity, remaining }) => {
                assert_eq!(price, Decimal::from(105));
                assert_eq!(quantity, Decimal::from(5));
                assert_eq!(remaining, Decimal::from(5));
            }
            other => panic!("aksi tak terduga: {other:?}"),
        }
        assert!(outcome.partial_taken);
    }

    #[test]
    fn trailing_stop_activates_after_configured_r_multiple() {
        let config = MonitorConfig {
            partial: None,
            trailing: Some(TrailingConfig { activate_at_r: Decimal::ONE, distance_atr: Decimal::ONE }),
            atr: Some(Decimal::from(2)),
        };
        let outcome = evaluate(&candle(100, 106, 100, 105), &position(), &config);
        assert!(outcome.trailing_active);
        assert_eq!(outcome.stop_price, Decimal::from(104));
        assert!(outcome.exit.is_none());
    }

    #[test]
    fn trailing_stop_exits_when_price_returns() {
        let config = MonitorConfig {
            partial: None,
            trailing: Some(TrailingConfig { activate_at_r: Decimal::ONE, distance_atr: Decimal::ONE }),
            atr: Some(Decimal::from(2)),
        };
        let mut current = position();
        current.max_price = Decimal::from(109);
        current.trailing_active = true;
        current.stop_price = Decimal::from(107);
        let outcome = evaluate(&candle(108, 109, 106, 107), &current, &config);
        assert_eq!(outcome.exit.expect("aksi").reason(), "TRAILING_STOP");
        assert_eq!(outcome.stop_price, Decimal::from(107));
    }

    #[test]
    fn no_exit_when_price_stays_inside_range() {
        let outcome = evaluate(&candle(100, 104, 98, 102), &position(), &MonitorConfig::default());
        assert!(outcome.exit.is_none());
    }

    #[test]
    fn r_multiple_and_pnl_are_consistent() {
        let position = position();
        assert_eq!(r_multiple(&position, Decimal::from(110)), Decimal::from(2));
        assert_eq!(pnl_idr(&position, Decimal::from(110), Decimal::from(10), Decimal::from(5)), Decimal::from(95));
    }
}
