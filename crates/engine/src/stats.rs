use std::collections::BTreeMap;

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CompletedTrade {
    pub pair: String,
    pub pnl_idr: Decimal,
    pub r_multiple: Decimal,
    pub fees_idr: Decimal,
    pub closed_at: i64,
    pub exit_reason: String,
}

impl CompletedTrade {
    pub fn is_win(&self) -> bool {
        self.pnl_idr > Decimal::ZERO
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PerformanceStats {
    pub trades: i64,
    pub wins: i64,
    pub losses: i64,
    pub break_even: i64,
    pub win_rate: f64,
    pub gross_profit: Decimal,
    pub gross_loss: Decimal,
    pub profit_factor: f64,
    pub expectancy_idr: Decimal,
    pub average_r: f64,
    pub average_win_idr: Decimal,
    pub average_loss_idr: Decimal,
    pub max_drawdown_idr: Decimal,
    pub max_drawdown_percent: f64,
    pub sharpe: f64,
    pub total_fees_idr: Decimal,
    pub net_pnl_idr: Decimal,
}

impl Default for PerformanceStats {
    fn default() -> Self {
        PerformanceStats {
            trades: 0,
            wins: 0,
            losses: 0,
            break_even: 0,
            win_rate: 0.0,
            gross_profit: Decimal::ZERO,
            gross_loss: Decimal::ZERO,
            profit_factor: 0.0,
            expectancy_idr: Decimal::ZERO,
            average_r: 0.0,
            average_win_idr: Decimal::ZERO,
            average_loss_idr: Decimal::ZERO,
            max_drawdown_idr: Decimal::ZERO,
            max_drawdown_percent: 0.0,
            sharpe: 0.0,
            total_fees_idr: Decimal::ZERO,
            net_pnl_idr: Decimal::ZERO,
        }
    }
}

fn to_f64(value: Decimal) -> f64 {
    value.to_string().parse::<f64>().unwrap_or(0.0)
}

pub fn compute_drawdown_series(equity: &[(i64, Decimal)]) -> Vec<(i64, Decimal)> {
    let mut peak = Decimal::ZERO;
    let mut series = Vec::with_capacity(equity.len());
    for (timestamp, value) in equity {
        if *value > peak {
            peak = *value;
        }
        let drawdown = peak - *value;
        series.push((*timestamp, drawdown));
    }
    series
}

pub fn max_drawdown(equity: &[(i64, Decimal)]) -> (Decimal, f64) {
    let mut peak = Decimal::ZERO;
    let mut worst = Decimal::ZERO;
    let mut worst_percent = 0.0_f64;
    for (_, value) in equity {
        if *value > peak {
            peak = *value;
        }
        let drawdown = peak - *value;
        if drawdown > worst {
            worst = drawdown;
            worst_percent = if peak > Decimal::ZERO { to_f64(drawdown / peak) * 100.0 } else { 0.0 };
        }
    }
    (worst, worst_percent)
}

fn daily_returns(equity: &[(i64, Decimal)]) -> Vec<f64> {
    let mut by_day: BTreeMap<i64, Decimal> = BTreeMap::new();
    for (timestamp, value) in equity {
        let day = timestamp.div_euclid(86_400_000);
        by_day.insert(day, *value);
    }
    let mut returns = Vec::new();
    let mut previous: Option<Decimal> = None;
    for (_, value) in by_day {
        if let Some(last) = previous {
            if last > Decimal::ZERO {
                returns.push(to_f64((value - last) / last));
            }
        }
        previous = Some(value);
    }
    returns
}

pub fn sharpe_ratio(equity: &[(i64, Decimal)]) -> f64 {
    let returns = daily_returns(equity);
    if returns.len() < 2 {
        return 0.0;
    }
    let mean = returns.iter().sum::<f64>() / returns.len() as f64;
    let variance = returns.iter().map(|value| (value - mean).powi(2)).sum::<f64>() / (returns.len() as f64 - 1.0);
    let deviation = variance.sqrt();
    if deviation <= 0.0 {
        return 0.0;
    }
    mean / deviation * 365_f64.sqrt()
}

pub fn compute_stats(trades: &[CompletedTrade], equity: &[(i64, Decimal)]) -> PerformanceStats {
    let mut stats = PerformanceStats { trades: trades.len() as i64, ..PerformanceStats::default() };
    let mut r_sum = 0.0_f64;
    for trade in trades {
        stats.total_fees_idr += trade.fees_idr;
        stats.net_pnl_idr += trade.pnl_idr;
        r_sum += to_f64(trade.r_multiple);
        match trade.pnl_idr.cmp(&Decimal::ZERO) {
            std::cmp::Ordering::Greater => {
                stats.wins += 1;
                stats.gross_profit += trade.pnl_idr;
            }
            std::cmp::Ordering::Less => {
                stats.losses += 1;
                stats.gross_loss += trade.pnl_idr.abs();
            }
            std::cmp::Ordering::Equal => stats.break_even += 1,
        }
    }
    if stats.trades > 0 {
        stats.win_rate = stats.wins as f64 / stats.trades as f64 * 100.0;
        stats.expectancy_idr = stats.net_pnl_idr / Decimal::from(stats.trades);
        stats.average_r = r_sum / stats.trades as f64;
    }
    stats.profit_factor = if stats.gross_loss > Decimal::ZERO {
        to_f64(stats.gross_profit / stats.gross_loss)
    } else if stats.gross_profit > Decimal::ZERO {
        f64::INFINITY
    } else {
        0.0
    };
    if stats.wins > 0 {
        stats.average_win_idr = stats.gross_profit / Decimal::from(stats.wins);
    }
    if stats.losses > 0 {
        stats.average_loss_idr = stats.gross_loss / Decimal::from(stats.losses);
    }
    let (drawdown, drawdown_percent) = max_drawdown(equity);
    stats.max_drawdown_idr = drawdown;
    stats.max_drawdown_percent = drawdown_percent;
    stats.sharpe = sharpe_ratio(equity);
    stats
}

pub fn grouped_stats(trades: &[CompletedTrade]) -> BTreeMap<String, PerformanceStats> {
    let mut grouped: BTreeMap<String, Vec<CompletedTrade>> = BTreeMap::new();
    for trade in trades {
        grouped.entry(trade.pair.to_ascii_uppercase()).or_default().push(trade.clone());
    }
    grouped.into_iter().map(|(pair, values)| (pair, compute_stats(&values, &[]))).collect()
}

pub fn monthly_returns(trades: &[CompletedTrade]) -> BTreeMap<String, Decimal> {
    let mut result: BTreeMap<String, Decimal> = BTreeMap::new();
    for trade in trades {
        let key = month_key(trade.closed_at);
        *result.entry(key).or_insert(Decimal::ZERO) += trade.pnl_idr;
    }
    result
}

pub fn days_from_epoch(timestamp_ms: i64) -> i64 {
    timestamp_ms.div_euclid(1000).div_euclid(86_400)
}

pub fn civil_date(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let mut year = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    if month <= 2 {
        year += 1;
    }
    (year, month, day)
}

pub fn month_key(timestamp_ms: i64) -> String {
    let (year, month, _) = civil_date(days_from_epoch(timestamp_ms));
    format!("{year:04}-{month:02}")
}

pub fn day_key(timestamp_ms: i64) -> String {
    let (year, month, day) = civil_date(days_from_epoch(timestamp_ms));
    format!("{year:04}-{month:02}-{day:02}")
}

pub fn day_start_ms(timestamp_ms: i64) -> i64 {
    day_key_start(days_from_epoch(timestamp_ms))
}

fn day_key_start(days: i64) -> i64 {
    days * 86_400_000
}

pub fn week_start_ms(timestamp_ms: i64) -> i64 {
    let days = days_from_epoch(timestamp_ms);
    let weekday = (days + 4).rem_euclid(7);
    day_key_start(days - weekday)
}

pub fn month_start_ms(timestamp_ms: i64) -> i64 {
    let days = days_from_epoch(timestamp_ms);
    let (_, _, day) = civil_date(days);
    day_key_start(days - (day as i64 - 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trade(pnl: i64, r: i64, at: i64) -> CompletedTrade {
        CompletedTrade {
            pair: "btcidr".to_string(),
            pnl_idr: Decimal::from(pnl),
            r_multiple: Decimal::from(r),
            fees_idr: Decimal::from(10),
            closed_at: at,
            exit_reason: "TAKE_PROFIT".to_string(),
        }
    }

    #[test]
    fn statistics_are_computed_from_trades() {
        let trades = vec![trade(200, 2, 1_700_000_000_000), trade(-100, -1, 1_700_100_000_000)];
        let equity = vec![(0, Decimal::from(10_000)), (1, Decimal::from(10_200)), (2, Decimal::from(10_100))];
        let stats = compute_stats(&trades, &equity);
        assert_eq!(stats.trades, 2);
        assert_eq!(stats.wins, 1);
        assert_eq!(stats.losses, 1);
        assert!((stats.win_rate - 50.0).abs() < 1e-9);
        assert!((stats.profit_factor - 2.0).abs() < 1e-9);
        assert_eq!(stats.expectancy_idr, Decimal::from(50));
        assert!((stats.average_r - 0.5).abs() < 1e-9);
        assert_eq!(stats.max_drawdown_idr, Decimal::from(100));
        assert_eq!(stats.total_fees_idr, Decimal::from(20));
    }

    #[test]
    fn empty_trades_produce_zero_statistics() {
        let stats = compute_stats(&[], &[]);
        assert_eq!(stats.trades, 0);
        assert_eq!(stats.win_rate, 0.0);
        assert_eq!(stats.profit_factor, 0.0);
        assert_eq!(stats.expectancy_idr, Decimal::ZERO);
    }

    #[test]
    fn drawdown_series_tracks_running_peak() {
        let equity =
            vec![(0, Decimal::from(100)), (1, Decimal::from(120)), (2, Decimal::from(90)), (3, Decimal::from(130))];
        let series = compute_drawdown_series(&equity);
        assert_eq!(series[1].1, Decimal::ZERO);
        assert_eq!(series[2].1, Decimal::from(30));
        assert_eq!(series[3].1, Decimal::ZERO);
        let (worst, percent) = max_drawdown(&equity);
        assert_eq!(worst, Decimal::from(30));
        assert!((percent - 25.0).abs() < 1e-6);
    }

    #[test]
    fn profit_factor_is_infinite_without_losses() {
        let trades = vec![trade(100, 1, 0)];
        let stats = compute_stats(&trades, &[]);
        assert!(stats.profit_factor.is_infinite());
    }

    #[test]
    fn sharpe_requires_multiple_days() {
        let equity = vec![(0, Decimal::from(100)), (86_400_000, Decimal::from(101))];
        assert_eq!(sharpe_ratio(&equity), 0.0);
    }

    #[test]
    fn grouped_stats_split_by_pair() {
        let mut second = trade(50, 1, 0);
        second.pair = "ethidr".to_string();
        let grouped = grouped_stats(&[trade(100, 1, 0), second]);
        assert_eq!(grouped.len(), 2);
        assert_eq!(grouped["BTCIDR"].trades, 1);
        assert_eq!(grouped["ETHIDR"].trades, 1);
    }

    #[test]
    fn calendar_helpers_produce_iso_labels() {
        let timestamp = 1_700_000_000_000;
        assert_eq!(day_key(timestamp), "2023-11-14");
        assert_eq!(month_key(timestamp), "2023-11");
        let (year, month, day) = civil_date(0);
        assert_eq!((year, month, day), (1970, 1, 1));
        assert_eq!(week_start_ms(timestamp), 1_699_747_200_000);
        assert_eq!(month_start_ms(timestamp), 1_698_796_800_000);
    }

    #[test]
    fn monthly_returns_group_by_calendar_month() {
        let trades = vec![trade(10, 1, 1_700_000_000_000), trade(5, 1, 1_700_000_100_000)];
        let monthly = monthly_returns(&trades);
        assert_eq!(monthly.len(), 1);
        assert_eq!(monthly["2023-11"], Decimal::from(15));
    }
}
