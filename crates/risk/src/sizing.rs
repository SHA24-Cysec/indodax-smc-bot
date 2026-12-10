use rust_decimal::{Decimal, RoundingStrategy};

use crate::config::Instrument;
use crate::RiskError;

#[derive(Debug, Clone, PartialEq)]
pub struct SizingInput {
    pub equity_idr: Decimal,
    pub free_idr: Decimal,
    pub entry_price: Decimal,
    pub stop_price: Decimal,
    pub risk_percent: Decimal,
    pub instrument: Instrument,
    pub use_maker_fee: bool,
    pub max_notional_idr: Option<Decimal>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PositionSize {
    pub quantity: Decimal,
    pub entry_price: Decimal,
    pub stop_price: Decimal,
    pub notional_idr: Decimal,
    pub risk_idr: Decimal,
    pub risk_percent_actual: Decimal,
    pub estimated_entry_fee: Decimal,
    pub estimated_exit_fee: Decimal,
    pub capped_by_balance: bool,
    pub capped_by_notional: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SizingOutcome {
    pub size: Option<PositionSize>,
    pub message: String,
}

pub fn floor_to_step(value: Decimal, step: Decimal) -> Decimal {
    if step <= Decimal::ZERO {
        return value;
    }
    ((value / step).floor()) * step
}

pub fn size_position(input: &SizingInput) -> Result<PositionSize, RiskError> {
    if input.equity_idr <= Decimal::ZERO {
        return Err(RiskError::InvalidEquity);
    }
    if input.entry_price <= input.stop_price {
        return Err(RiskError::InvalidStopDistance);
    }
    if !input.instrument.validate() {
        return Err(RiskError::InvalidInstrument(input.instrument.pair.clone()));
    }
    if input.risk_percent <= Decimal::ZERO {
        return Err(RiskError::InvalidRiskPercent(format!("{}", input.risk_percent)));
    }

    let entry_fee_rate = if input.use_maker_fee { input.instrument.fee_maker() } else { input.instrument.fee_taker() };
    let exit_fee_rate = input.instrument.fee_taker();
    let risk_budget = input.equity_idr * input.risk_percent / Decimal::from(100);
    let per_unit_stop = input.entry_price - input.stop_price;
    let per_unit_costs = input.entry_price * entry_fee_rate + input.stop_price * exit_fee_rate;
    let per_unit_risk = per_unit_stop + per_unit_costs;
    if per_unit_risk <= Decimal::ZERO {
        return Err(RiskError::InvalidStopDistance);
    }

    let raw_quantity = risk_budget / per_unit_risk;
    let mut quantity = floor_to_step(raw_quantity, input.instrument.quantity_step);
    let mut capped_by_balance = false;
    let mut capped_by_notional = false;

    if let Some(max_notional) = input.max_notional_idr {
        if max_notional > Decimal::ZERO {
            let notional = quantity * input.entry_price;
            if notional > max_notional {
                quantity = floor_to_step(max_notional / input.entry_price, input.instrument.quantity_step);
                capped_by_notional = true;
            }
        }
    }

    let unit_cost = input.entry_price * (Decimal::ONE + entry_fee_rate);
    if input.free_idr > Decimal::ZERO && quantity * unit_cost > input.free_idr {
        let affordable = input.free_idr / unit_cost;
        let capped = floor_to_step(affordable, input.instrument.quantity_step);
        if capped < quantity {
            quantity = capped;
            capped_by_balance = true;
        }
    }

    if quantity <= Decimal::ZERO {
        return Err(RiskError::QuantityTooSmall);
    }
    let notional = quantity * input.entry_price;
    if !input.instrument.min_quantity.is_zero() && quantity < input.instrument.min_quantity {
        return Err(RiskError::BelowMinimum {
            value: quantity.normalize().to_string(),
            minimum: input.instrument.min_quantity.normalize().to_string(),
        });
    }
    if !input.instrument.min_notional_idr.is_zero() && notional < input.instrument.min_notional_idr {
        return Err(RiskError::BelowMinimum {
            value: notional.normalize().to_string(),
            minimum: input.instrument.min_notional_idr.normalize().to_string(),
        });
    }
    if capped_by_balance && quantity * unit_cost > input.free_idr {
        return Err(RiskError::InsufficientBalance {
            required: (quantity * unit_cost)
                .round_dp_with_strategy(0, RoundingStrategy::MidpointAwayFromZero)
                .to_string(),
            available: input.free_idr.round_dp_with_strategy(0, RoundingStrategy::MidpointAwayFromZero).to_string(),
        });
    }

    let entry_fee = notional * entry_fee_rate;
    let exit_fee = quantity * input.stop_price * exit_fee_rate;
    let risk_idr = quantity * per_unit_risk;
    let risk_percent_actual = risk_idr / input.equity_idr * Decimal::from(100);

    Ok(PositionSize {
        quantity,
        entry_price: input.entry_price,
        stop_price: input.stop_price,
        notional_idr: notional,
        risk_idr,
        risk_percent_actual,
        estimated_entry_fee: entry_fee,
        estimated_exit_fee: exit_fee,
        capped_by_balance,
        capped_by_notional,
    })
}

pub fn evaluate_sizing(input: &SizingInput) -> SizingOutcome {
    match size_position(input) {
        Ok(size) => SizingOutcome { size: Some(size), message: "ukuran posisi dihitung".to_string() },
        Err(error) => SizingOutcome { size: None, message: error.to_string() },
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
            min_quantity: Decimal::new(1, 4),
            min_notional_idr: Decimal::from(10_000),
            fee_taker_percent: Decimal::new(2, 1),
            fee_maker_percent: Decimal::new(1, 1),
        }
    }

    fn base_input() -> SizingInput {
        SizingInput {
            equity_idr: Decimal::from(10_000_000),
            free_idr: Decimal::from(10_000_000),
            entry_price: Decimal::from(1_000_000),
            stop_price: Decimal::from(950_000),
            risk_percent: Decimal::ONE,
            instrument: instrument(),
            use_maker_fee: false,
            max_notional_idr: None,
        }
    }

    #[test]
    fn quantity_matches_risk_and_fee_budget() {
        let size = size_position(&base_input()).expect("ukuran");
        assert_eq!(size.risk_idr.round_dp(0), Decimal::from(100_000));
        let expected_per_unit = Decimal::from(50_000)
            + Decimal::from(1_000_000) * Decimal::new(2, 3)
            + Decimal::from(950_000) * Decimal::new(2, 3);
        assert_eq!(size.quantity, floor_to_step(Decimal::from(100_000) / expected_per_unit, Decimal::new(1, 8)));
        assert!(size.notional_idr >= Decimal::from(10_000));
        assert!(!size.capped_by_balance);
    }

    #[test]
    fn balance_caps_position_size() {
        let mut input = base_input();
        input.free_idr = Decimal::from(1_000_000);
        let size = size_position(&input).expect("ukuran");
        assert!(size.capped_by_balance);
        assert!(size.notional_idr + size.estimated_entry_fee <= input.free_idr);
    }

    #[test]
    fn notional_cap_is_respected() {
        let mut input = base_input();
        input.max_notional_idr = Some(Decimal::from(500_000));
        let size = size_position(&input).expect("ukuran");
        assert!(size.capped_by_notional);
        assert!(size.notional_idr <= input.max_notional_idr.expect("batas"));
    }

    #[test]
    fn stop_above_entry_is_rejected() {
        let mut input = base_input();
        input.stop_price = input.entry_price + Decimal::ONE;
        assert_eq!(size_position(&input), Err(RiskError::InvalidStopDistance));
    }

    #[test]
    fn zero_equity_is_rejected() {
        let mut input = base_input();
        input.equity_idr = Decimal::ZERO;
        assert_eq!(size_position(&input), Err(RiskError::InvalidEquity));
    }

    #[test]
    fn below_minimum_notional_is_rejected() {
        let mut input = base_input();
        input.max_notional_idr = Some(Decimal::from(1_000));
        assert!(matches!(size_position(&input), Err(RiskError::BelowMinimum { .. })));
    }

    #[test]
    fn maker_fee_reduces_per_unit_cost() {
        let taker = size_position(&base_input()).expect("taker");
        let mut input = base_input();
        input.use_maker_fee = true;
        let maker = size_position(&input).expect("maker");
        assert!(maker.quantity >= taker.quantity);
    }

    #[test]
    fn high_risk_percent_scales_quantity_linearly() {
        let base = size_position(&base_input()).expect("dasar");
        let mut input = base_input();
        input.risk_percent = Decimal::from(2);
        let doubled = size_position(&input).expect("dua persen");
        let ratio = doubled.quantity / base.quantity;
        assert!((ratio - Decimal::from(2)).abs() < Decimal::new(1, 4));
    }

    #[test]
    fn floor_to_step_is_strict_about_precision() {
        assert_eq!(floor_to_step(Decimal::new(123_456_789, 8), Decimal::new(1, 8)), Decimal::new(123_456_789, 8));
        assert_eq!(floor_to_step(Decimal::new(1_234_567_891, 9), Decimal::new(1, 8)), Decimal::new(123_456_789, 8));
        assert_eq!(floor_to_step(Decimal::new(995, 1), Decimal::ONE), Decimal::from(99));
    }
}
