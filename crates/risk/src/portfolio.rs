use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::config::RiskConfig;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OpenRisk {
    pub pair: String,
    pub risk_idr: Decimal,
    pub risk_percent: Decimal,
    pub quantity: Decimal,
    pub entry_price: Decimal,
    pub stop_price: Decimal,
    pub notional_idr: Decimal,
}

#[derive(Debug, Clone, Default)]
pub struct PortfolioState {
    pub positions: Vec<OpenRisk>,
    pub equity_idr: Decimal,
    pub free_idr: Decimal,
    pub locked_idr: Decimal,
}
impl PortfolioState {
    pub fn new(equity_idr: Decimal, free_idr: Decimal) -> Self {
        PortfolioState { positions: Vec::new(), equity_idr, free_idr, locked_idr: Decimal::ZERO }
    }

    pub fn add(&mut self, risk: OpenRisk) {
        self.positions.push(risk);
    }

    pub fn remove(&mut self, pair: &str) {
        self.positions.retain(|item| !item.pair.eq_ignore_ascii_case(pair));
    }

    pub fn total_risk_idr(&self) -> Decimal {
        self.positions.iter().map(|item| item.risk_idr).sum()
    }

    pub fn total_notional_idr(&self) -> Decimal {
        self.positions.iter().map(|item| item.notional_idr).sum()
    }

    pub fn total_risk_percent(&self) -> Decimal {
        if self.equity_idr <= Decimal::ZERO {
            return Decimal::ZERO;
        }
        self.total_risk_idr() / self.equity_idr * Decimal::from(100)
    }

    pub fn has_position(&self, pair: &str) -> bool {
        self.positions.iter().any(|item| item.pair.eq_ignore_ascii_case(pair))
    }

    pub fn open_position_count(&self) -> usize {
        self.positions.len()
    }

    pub fn exceeds_total_risk(&self, config: &RiskConfig) -> bool {
        self.total_risk_percent() > config.max_total_open_risk_percent
    }
}

#[derive(Debug, Clone, Default)]
pub struct RiskGuard {
    pub kill_switch: bool,
    pub paused: bool,
}

impl RiskGuard {
    pub fn may_open_new_position(&self) -> bool {
        !self.kill_switch && !self.paused
    }

    pub fn engage_kill_switch(&mut self) {
        self.kill_switch = true;
    }

    pub fn release_kill_switch(&mut self) {
        self.kill_switch = false;
    }

    pub fn toggle_pause(&mut self) -> bool {
        self.paused = !self.paused;
        self.paused
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open_risk(pair: &str, risk: i64) -> OpenRisk {
        OpenRisk {
            pair: pair.to_string(),
            risk_idr: Decimal::from(risk),
            risk_percent: Decimal::new(1, 0),
            quantity: Decimal::ONE,
            entry_price: Decimal::from(1000),
            stop_price: Decimal::from(900),
            notional_idr: Decimal::from(1000),
        }
    }

    #[test]
    fn totals_aggregate_open_risk() {
        let mut state = PortfolioState::new(Decimal::from(1_000_000), Decimal::from(500_000));
        state.add(open_risk("btcidr", 10_000));
        state.add(open_risk("ethidr", 15_000));
        assert_eq!(state.total_risk_idr(), Decimal::from(25_000));
        assert_eq!(state.total_risk_percent(), Decimal::new(25, 1));
        assert_eq!(state.open_position_count(), 2);
        assert!(state.has_position("BTCIDR"));
    }

    #[test]
    fn total_risk_warning_threshold_uses_config() {
        let config = RiskConfig { max_total_open_risk_percent: Decimal::new(2, 0), ..RiskConfig::default() };
        let mut state = PortfolioState::new(Decimal::from(1_000_000), Decimal::from(0));
        state.add(open_risk("btcidr", 30_000));
        assert!(state.exceeds_total_risk(&config));
    }

    #[test]
    fn kill_switch_blocks_new_positions() {
        let mut guard = RiskGuard::default();
        assert!(guard.may_open_new_position());
        guard.engage_kill_switch();
        assert!(!guard.may_open_new_position());
        guard.release_kill_switch();
        assert!(guard.may_open_new_position());
        assert!(guard.toggle_pause());
        assert!(!guard.may_open_new_position());
    }

    #[test]
    fn removing_position_by_pair_is_case_insensitive() {
        let mut state = PortfolioState::new(Decimal::from(1), Decimal::from(1));
        state.add(open_risk("btcidr", 1));
        state.remove("BTCIDR");
        assert!(state.positions.is_empty());
    }
}
