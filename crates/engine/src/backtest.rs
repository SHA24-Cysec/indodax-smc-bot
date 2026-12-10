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
}

pub struct BacktestRequest {
    pub pairs: Vec<String>,
    pub instruments: HashMap<String, Instrument>,
    pub entry_candles: HashMap<String, Vec<Candle>>,
    pub bias_candles: HashMap<String, Vec<Candle>>,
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

    let mut bias_series: HashMap<String, Vec<Candle>> = HashMap::new();
    for pair in &request.pairs {
        let mut candles = request.bias_candles.get(pair).cloned().unwrap_or_default();
        candles.sort_by_key(|candle| candle.open_time);
        bias_series.insert(pair.clone(), candles);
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
        for candle in request.entry_candles.get(pair).into_iter().flatten() {
            if candle.open_time <= request.end_time {
                timeline.push((candle.open_time, pair.clone()));
            }
        }
    }
    timeline.sort();

    let mut bias_cursor: HashMap<String, usize> = HashMap::new();

    let candles_by_pair: HashMap<String, Vec<Candle>> = request
        .pairs
        .iter()
        .map(|pair| {
            let mut candles = request.entry_candles.get(pair).cloned().unwrap_or_default();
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
        let timeframe_end = candle.open_time + request.config.strategy.entry_timeframe.seconds();

        let bias_window = request.config.strategy.bias_timeframe.seconds();
        let bias_len = bias_series.get(pair).map(Vec::len).unwrap_or(0);
        let mut cursor = bias_cursor.get(pair).copied().unwrap_or(0);
        while cursor < bias_len {
            let ready = bias_series
                .get(pair)
                .and_then(|series| series.get(cursor))
                .map(|bias_candle| bias_candle.open_time + bias_window <= candle.open_time)
                .unwrap_or(false);
            if !ready {
                break;
            }
            if let (Some(strategy), Some(series)) = (strategies.get_mut(pair), bias_series.get(pair)) {
                if let Some(bias_candle) = series.get(cursor) {
                    if let Err(error) = strategy.on_bias_candle(*bias_candle) {
                        warnings.push(format!("{pair}: {error}"));
                    }
                }
            }
            cursor += 1;
        }
        bias_cursor.insert(pair.clone(), cursor);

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
                None => update.exits.first().map(|signal| {
                    let reason = match signal {
                        indodax_strategy::ExitSignal::BearishChoch { .. } => "CHoCH_BEARISH",
                        indodax_strategy::ExitSignal::OrderBlockMitigated { .. } => "ORDER_BLOCK_MITIGATED",
                    };
                    (reason.to_string(), candle.close)
                }),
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

    fn synthetic_pair(start: i64, count: usize) -> Vec<Candle> {
        let mut candles = Vec::new();
        let mut price = 1_000_000_i64;
        for index in 0..count {
            let open = price;
            let close = price + if index % 5 == 0 { 6_000 } else { -2_000 };
            let high = open.max(close) + 3_000;
            let low = open.min(close) - 3_000;
            candles.push(Candle::new(
                start + index as i64 * Timeframe::M15.seconds(),
                Decimal::from(open),
                Decimal::from(high),
                Decimal::from(low),
                Decimal::from(close),
                Decimal::from(10),
            ));
            price = close;
        }
        candles
    }

    #[test]
    fn backtest_produces_report_without_panicking() {
        let entry = synthetic_pair(1_700_000_000, 600);
        let mut bias = Vec::new();
        let mut price = 1_000_000_i64;
        for index in 0..120 {
            let open = price;
            let close = price + 15_000;
            bias.push(Candle::new(
                1_699_900_000 + index as i64 * Timeframe::H4.seconds(),
                Decimal::from(open),
                Decimal::from(open + 20_000),
                Decimal::from(open - 5_000),
                Decimal::from(close).max(Decimal::from(open)),
                Decimal::from(100),
            ));
            price = close;
        }
        let mut instruments = HashMap::new();
        instruments.insert("btcidr".to_string(), instrument());
        let mut entry_candles = HashMap::new();
        entry_candles.insert("btcidr".to_string(), entry);
        let mut bias_candles = HashMap::new();
        bias_candles.insert("btcidr".to_string(), bias);
        let config =
            EngineConfig { mode: Mode::Backtest, strategy: StrategyConfig::default(), ..EngineConfig::default() };
        let request = BacktestRequest {
            pairs: vec!["btcidr".to_string()],
            instruments,
            entry_candles,
            bias_candles,
            config,
            initial_equity_idr: Decimal::from(10_000_000),
            start_time: 1_700_000_000 + 300_000,
            end_time: 1_700_000_000 + 530_000,
        };
        let report = run_backtest(&request).expect("backtest");
        assert_eq!(report.initial_equity_idr, Decimal::from(10_000_000));
        assert!(report.final_equity_idr > Decimal::ZERO);
        let csv = report.to_csv().expect("csv");
        assert!(csv.starts_with("pair,entry_time,exit_time"));
        assert!(report.warnings.is_empty(), "peringatan tak terduga: {:?}", report.warnings);
        for trade in &report.trades {
            assert!(
                trade.entry_time >= request.start_time,
                "transaksi di luar rentang: {} < {}",
                trade.entry_time,
                request.start_time
            );
        }
    }
}
