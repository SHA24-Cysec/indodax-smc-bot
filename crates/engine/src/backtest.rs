use std::collections::HashMap;
use std::path::{Path, PathBuf};

use indodax_risk::{Instrument, RiskError, SizingInput};
use indodax_smc::Candle;
use indodax_strategy::SmcStrategy;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::config::EngineConfig;
use crate::error::EngineError;
use crate::market::PairMeta;
use crate::monitor::{self, ExitAction, MonitorConfig};
use crate::stats::{self, CompletedTrade, PerformanceStats};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BacktestTrade {
    pub pair: String,
    pub entry_time: i64,
    pub exit_time: i64,
    pub entry_price: Decimal,
    pub exit_price: Decimal,
    pub quantity: Decimal,
    pub pnl_idr: Decimal,
    pub r_multiple: Decimal,
    pub fees_idr: Decimal,
    pub exit_reason: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BacktestReport {
    pub symbols: Vec<String>,
    pub start_time: i64,
    pub end_time: i64,
    pub initial_equity_idr: Decimal,
    pub final_equity_idr: Decimal,
    pub trades: Vec<BacktestTrade>,
    pub stats: PerformanceStats,
    pub monthly: std::collections::BTreeMap<String, Decimal>,
    pub per_pair: std::collections::BTreeMap<String, PerformanceStats>,
    pub rejected_signals: usize,
    pub run_id: Option<i64>,
    pub warnings: Vec<String>,
}

impl BacktestReport {
    pub fn to_csv(&self) -> Result<String, EngineError> {
        let mut buffer = Vec::new();
        {
            let mut writer = csv::Writer::from_writer(&mut buffer);
            writer
                .write_record([
                    "pair",
                    "entry_time",
                    "exit_time",
                    "entry_price",
                    "exit_price",
                    "quantity",
                    "pnl_idr",
                    "r_multiple",
                    "fees_idr",
                    "exit_reason",
                ])
                .map_err(|error| EngineError::Config(format!("gagal menulis CSV: {error}")))?;
            for trade in &self.trades {
                writer
                    .write_record([
                        trade.pair.clone(),
                        trade.entry_time.to_string(),
                        trade.exit_time.to_string(),
                        trade.entry_price.normalize().to_string(),
                        trade.exit_price.normalize().to_string(),
                        trade.quantity.normalize().to_string(),
                        trade.pnl_idr.normalize().to_string(),
                        trade.r_multiple.round_dp(4).normalize().to_string(),
                        trade.fees_idr.normalize().to_string(),
                        trade.exit_reason.clone(),
                    ])
                    .map_err(|error| EngineError::Config(format!("gagal menulis CSV: {error}")))?;
            }
            writer.flush().map_err(|error| EngineError::Config(format!("gagal menutup CSV: {error}")))?;
        }
        String::from_utf8(buffer).map_err(|error| EngineError::Config(format!("CSV bukan UTF-8: {error}")))
    }

    pub fn write_csv(&self, path: &Path) -> Result<(), EngineError> {
        let content = self.to_csv()?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| EngineError::Config(format!("gagal membuat direktori: {error}")))?;
        }
        std::fs::write(path, content).map_err(|error| EngineError::Config(format!("gagal menulis berkas: {error}")))
    }
}

struct OpenPosition {
    quantity: Decimal,
    entry_price: Decimal,
    stop_price: Decimal,
    take_profit: Decimal,
    initial_risk: Decimal,
    max_price: Decimal,
    trailing_active: bool,
    partial_taken: bool,
    opened_at: i64,
    fees: Decimal,
    order_block_key: Option<String>,
}

pub struct BacktestRequest {
    pub pairs: Vec<String>,
    pub instruments: HashMap<String, Instrument>,
    pub candles: HashMap<String, Vec<Candle>>,
    pub config: EngineConfig,
    pub initial_equity_idr: Decimal,
    pub start_time: i64,
    pub end_time: i64,
}

pub fn run_backtest(request: &BacktestRequest) -> Result<BacktestReport, EngineError> {
    let mut strategies: HashMap<String, SmcStrategy> = HashMap::new();
    for pair in &request.pairs {
        strategies
            .insert(pair.clone(), SmcStrategy::new(request.config.strategy.clone()).map_err(EngineError::Strategy)?);
    }

    let mut equity = request.initial_equity_idr;
    let mut curve: Vec<(i64, Decimal)> = Vec::new();
    let mut trades: Vec<BacktestTrade> = Vec::new();
    let mut completed: Vec<CompletedTrade> = Vec::new();
    let mut open: HashMap<String, OpenPosition> = HashMap::new();
    let mut rejected = 0_usize;
    let mut warnings: Vec<String> = Vec::new();

    let mut timeline: Vec<(i64, String)> = Vec::new();
    for pair in &request.pairs {
        for candle in request.candles.get(pair).into_iter().flatten() {
            if candle.open_time <= request.end_time {
                timeline.push((candle.open_time, pair.clone()));
            }
        }
    }
    timeline.sort();

    let candles_by_pair: HashMap<String, Vec<Candle>> = request
        .pairs
        .iter()
        .map(|pair| {
            let mut candles = request.candles.get(pair).cloned().unwrap_or_default();
            candles.sort_by_key(|candle| candle.open_time);
            (pair.clone(), candles)
        })
        .collect();
    let index_by_time: HashMap<(String, i64), usize> = candles_by_pair
        .iter()
        .flat_map(|(pair, candles)| {
            candles.iter().enumerate().map(move |(index, candle)| ((pair.clone(), candle.open_time), index))
        })
        .collect();

    for (open_time, pair) in &timeline {
        let Some(candles) = candles_by_pair.get(pair) else {
            continue;
        };
        let Some(index) = index_by_time.get(&(pair.clone(), *open_time)).copied() else {
            continue;
        };
        let candle = candles[index];
        let timeframe_end = candle.open_time + request.config.strategy.timeframe.seconds();

        if candle.open_time > request.end_time {
            continue;
        }

        let update = match strategies.get_mut(pair).map(|strategy| strategy.on_entry_candle(candle)) {
            Some(Ok(value)) => value,
            Some(Err(error)) => {
                warnings.push(format!("{pair}: {error}"));
                continue;
            }
            None => continue,
        };
        let atr = update.events.atr;

        let trading = candle.open_time >= request.start_time;
        if !trading {
            continue;
        }

        if open.contains_key(pair) {
            let position = match open.get(pair) {
                Some(value) => value,
                None => continue,
            };
            let position_block_key = position.order_block_key.clone();
            let monitor_config = MonitorConfig {
                partial: request.config.strategy.partial_take_profit,
                trailing: request.config.strategy.trailing,
                atr,
            };
            let monitored = monitor::MonitoredPosition {
                entry_price: position.entry_price,
                quantity: position.quantity,
                stop_price: position.stop_price,
                take_profit: position.take_profit,
                initial_risk_per_unit: position.initial_risk,
                max_price: position.max_price,
                trailing_active: position.trailing_active,
                partial_taken: position.partial_taken,
            };
            let outcome = monitor::evaluate(&candle, &monitored, &monitor_config);
            if let Some(current) = open.get_mut(pair) {
                current.max_price = outcome.max_price;
                current.stop_price = outcome.stop_price;
                current.trailing_active = outcome.trailing_active;
                current.partial_taken = outcome.partial_taken;
            }

            if let Some(ExitAction::PartialTakeProfit { price, quantity, .. }) = outcome.exit {
                if let Some(current) = open.get_mut(pair) {
                    let fee = request
                        .instruments
                        .get(pair)
                        .map(|instrument| price * quantity * instrument.fee_taker())
                        .unwrap_or(Decimal::ZERO);
                    let pnl = (price - current.entry_price) * quantity - fee;
                    current.quantity -= quantity;
                    current.fees += fee;
                    equity += pnl;
                    let r_multiple = if current.initial_risk > Decimal::ZERO {
                        (price - current.entry_price) / current.initial_risk
                    } else {
                        Decimal::ZERO
                    };
                    completed.push(CompletedTrade {
                        pair: pair.clone(),
                        pnl_idr: pnl,
                        r_multiple,
                        fees_idr: fee,
                        closed_at: timeframe_end * 1000,
                        exit_reason: "PARTIAL_TAKE_PROFIT".to_string(),
                    });
                    trades.push(BacktestTrade {
                        pair: pair.clone(),
                        entry_time: current.opened_at,
                        exit_time: timeframe_end,
                        entry_price: current.entry_price,
                        exit_price: price,
                        quantity,
                        pnl_idr: pnl,
                        r_multiple,
                        fees_idr: fee,
                        exit_reason: "PARTIAL_TAKE_PROFIT".to_string(),
                    });
                }
                curve.push((timeframe_end * 1000, equity));
                continue;
            }

            let planned: Option<(String, Decimal)> = match outcome.exit {
                Some(action) => Some((action.reason().to_string(), action.price())),
                None => monitor::signal_exit_reason(&update, position_block_key.as_deref(), &request.config.strategy)
                    .map(|(reason, price)| (reason.to_string(), price)),
            };

            if let Some((reason, price)) = planned {
                if let Some(current) = open.remove(pair) {
                    let quantity = current.quantity;
                    let fee = request
                        .instruments
                        .get(pair)
                        .map(|instrument| price * quantity * instrument.fee_taker())
                        .unwrap_or(Decimal::ZERO);
                    let total_fees = current.fees + fee;
                    let pnl = (price - current.entry_price) * quantity - total_fees;
                    equity += pnl;
                    let r_multiple = if current.initial_risk > Decimal::ZERO {
                        (price - current.entry_price) / current.initial_risk
                    } else {
                        Decimal::ZERO
                    };
                    completed.push(CompletedTrade {
                        pair: pair.clone(),
                        pnl_idr: pnl,
                        r_multiple,
                        fees_idr: total_fees,
                        closed_at: timeframe_end * 1000,
                        exit_reason: reason.clone(),
                    });
                    trades.push(BacktestTrade {
                        pair: pair.clone(),
                        entry_time: current.opened_at,
                        exit_time: timeframe_end,
                        entry_price: current.entry_price,
                        exit_price: price,
                        quantity,
                        pnl_idr: pnl,
                        r_multiple,
                        fees_idr: total_fees,
                        exit_reason: reason,
                    });
                    curve.push((timeframe_end * 1000, equity));
                }
                continue;
            }
        }

        let Some(intent) = update.entry else {
            curve.push((timeframe_end * 1000, equity));
            continue;
        };
        if open.contains_key(pair) {
            continue;
        }
        let Some(instrument) = request.instruments.get(pair) else {
            continue;
        };
        let input = SizingInput {
            equity_idr: equity,
            free_idr: equity,
            entry_price: intent.fill_price,
            stop_price: intent.setup.stop_price,
            risk_percent: request.config.risk.risk_percent_for(pair),
            instrument: instrument.clone(),
            use_maker_fee: true,
            max_notional_idr: None,
        };
        let size = match indodax_risk::sizing::size_position(&input) {
            Ok(value) => value,
            Err(RiskError::BelowMinimum { .. }) | Err(RiskError::QuantityTooSmall) => {
                rejected += 1;
                curve.push((timeframe_end * 1000, equity));
                continue;
            }
            Err(error) => {
                warnings.push(format!("{pair}: {error}"));
                rejected += 1;
                curve.push((timeframe_end * 1000, equity));
                continue;
            }
        };
        equity -= size.notional_idr * instrument.fee_maker();
        open.insert(
            pair.clone(),
            OpenPosition {
                quantity: size.quantity,
                entry_price: intent.fill_price,
                stop_price: intent.setup.stop_price,
                take_profit: intent.setup.take_profit,
                initial_risk: intent.fill_price - intent.setup.stop_price,
                max_price: intent.fill_price,
                trailing_active: false,
                partial_taken: false,
                opened_at: candle.open_time,
                fees: size.notional_idr * instrument.fee_maker(),
                order_block_key: Some(intent.setup.order_block.key()),
            },
        );
        curve.push((timeframe_end * 1000, equity));
    }

    let stats = stats::compute_stats(&completed, &curve);
    let monthly = stats::monthly_returns(&completed);
    let per_pair = stats::grouped_stats(&completed);
    Ok(BacktestReport {
        symbols: request.pairs.clone(),
        start_time: request.start_time,
        end_time: request.end_time,
        initial_equity_idr: request.initial_equity_idr,
        final_equity_idr: equity,
        trades,
        stats,
        monthly,
        per_pair,
        rejected_signals: rejected,
        run_id: None,
        warnings,
    })
}

pub fn export_csv(report: &BacktestReport, directory: &Path) -> Result<PathBuf, EngineError> {
    let name = format!("backtest-{}.csv", report.start_time);
    let path = directory.join(name);
    report.write_csv(&path)?;
    Ok(path)
}

pub fn instrument_from_meta(meta: &PairMeta, fallback_taker: Decimal, fallback_maker: Decimal) -> Instrument {
    Instrument {
        pair: meta.pair.clone(),
        quantity_step: meta.quantity_step,
        price_step: meta.price_step,
        min_quantity: meta.min_quantity,
        min_notional_idr: meta.min_notional_idr,
        fee_taker_percent: meta.fee_taker_percent.unwrap_or(fallback_taker),
        fee_maker_percent: meta.fee_maker_percent.unwrap_or(fallback_maker),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use indodax_smc::Timeframe;
    use indodax_storage::Mode;
    use indodax_strategy::StrategyConfig;

    fn instrument() -> Instrument {
        Instrument {
            pair: "btcidr".to_string(),
            quantity_step: Decimal::new(1, 8),
            price_step: Decimal::from(1),
            min_quantity: Decimal::new(1, 5),
            min_notional_idr: Decimal::from(10_000),
            fee_taker_percent: Decimal::new(2, 1),
            fee_maker_percent: Decimal::new(1, 1),
        }
    }

    fn core_raw() -> Vec<(i64, i64, i64, i64)> {
        vec![
            (100, 101, 99, 100),
            (100, 102, 100, 101),
            (101, 103, 101, 102),
            (102, 104, 102, 103),
            (103, 105, 103, 104),
            (104, 103, 101, 102),
            (102, 102, 100, 101),
            (101, 101, 99, 100),
            (100, 106, 100, 106),
            (105, 105, 100, 101),
            (101, 106, 98, 105),
            (105, 107, 102, 106),
            (106, 108, 105, 107),
            (107, 107, 104, 105),
            (105, 106, 103, 104),
            (105, 111, 105, 109),
            (107, 108, 104, 105),
            (104, 105, 102, 103),
        ]
    }

    fn scale(value: i64) -> i64 {
        value * 10_000
    }

    fn core_candles(start: i64) -> Vec<Candle> {
        core_raw()
            .iter()
            .enumerate()
            .map(|(index, values)| {
                Candle::new(
                    start + index as i64 * Timeframe::M15.seconds(),
                    Decimal::from(scale(values.0)),
                    Decimal::from(scale(values.1)),
                    Decimal::from(scale(values.2)),
                    Decimal::from(scale(values.3)),
                    Decimal::from(10),
                )
            })
            .collect()
    }

    fn request_with(candles: Vec<Candle>, start_time: i64, end_time: i64) -> BacktestRequest {
        let mut instruments = HashMap::new();
        instruments.insert("btcidr".to_string(), instrument());
        let mut series = HashMap::new();
        series.insert("btcidr".to_string(), candles);
        let strategy = StrategyConfig {
            smc: indodax_smc::SmcConfig {
                swing_length: 3,
                internal_length: 2,
                atr_length: 3,
                ..indodax_smc::SmcConfig::default()
            },
            ..StrategyConfig::default()
        };
        BacktestRequest {
            pairs: vec!["btcidr".to_string()],
            instruments,
            candles: series,
            config: EngineConfig { mode: Mode::Backtest, strategy, ..EngineConfig::default() },
            initial_equity_idr: Decimal::from(10_000_000),
            start_time,
            end_time,
        }
    }

    #[test]
    fn position_exits_when_its_order_block_is_mitigated() {
        let start = 1_700_000_000;
        let request = request_with(core_candles(start), start, start + 17 * 900 + 1);
        let report = run_backtest(&request).expect("backtest");
        assert_eq!(report.trades.len(), 1, "satu transaksi diharapkan: {:?}", report.trades);
        let trade = &report.trades[0];
        assert_eq!(trade.entry_time, start + 16 * 900);
        assert_eq!(trade.exit_reason, "ORDER_BLOCK_MITIGATED");
        assert!(trade.pnl_idr < Decimal::ZERO);
        assert!(report.warnings.is_empty(), "peringatan tak terduga: {:?}", report.warnings);
    }

    #[test]
    fn future_candles_beyond_end_time_do_not_change_report() {
        let start = 1_700_000_000;
        let end_time = start + 17 * 900 + 1;
        let request = request_with(core_candles(start), start, end_time);
        let baseline = run_backtest(&request).expect("backtest");

        let mut extended = core_candles(start);
        let mut price = 1_050_000_i64;
        for index in 18..40 {
            let open = price;
            let close = price + 70_000;
            extended.push(Candle::new(
                start + index as i64 * 900,
                Decimal::from(open),
                Decimal::from(close + 10_000),
                Decimal::from(open - 10_000),
                Decimal::from(close),
                Decimal::from(10),
            ));
            price = close;
        }
        let request = request_with(extended, start, end_time);
        let extended_report = run_backtest(&request).expect("backtest");
        assert_eq!(baseline.to_csv().expect("csv"), extended_report.to_csv().expect("csv"));
        assert_eq!(baseline.final_equity_idr, extended_report.final_equity_idr);
        assert_eq!(baseline.trades.len(), extended_report.trades.len());
    }

    #[test]
    fn report_exports_csv_and_keeps_equity_positive() {
        let start = 1_700_000_000;
        let candles = core_candles(start);
        let request = request_with(candles, start, start + 17 * 900 + 1);
        let report = run_backtest(&request).expect("backtest");
        let csv = report.to_csv().expect("csv");
        assert!(csv.starts_with("pair,entry_time,exit_time"));
        assert!(report.final_equity_idr > Decimal::ZERO);
    }
}
