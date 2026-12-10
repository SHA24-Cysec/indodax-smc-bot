use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use indodax_api::{Meter, PublicClient, RateLimiter};
use indodax_engine::{run_backtest, BacktestReport, BacktestRequest};
use indodax_smc::{Candle, Timeframe};
use indodax_storage::{BacktestTradeRecord, Database, MarketCache, Mode, NewBacktestRun};
use rust_decimal::Decimal;

use crate::config::FileConfig;
use crate::error::AppError;
use crate::setup::instruments_of;

const CHUNK_CANDLES: i64 = 800;

pub struct BacktestOptions {
    pub symbols: Vec<String>,
    pub from: i64,
    pub to: i64,
    pub export_csv: bool,
    pub export_dir: PathBuf,
    pub fetch_only: bool,
}

async fn fetch_window(
    public: &PublicClient,
    cache: &mut MarketCache,
    symbol: &str,
    timeframe: Timeframe,
    from: i64,
    to: i64,
) -> Result<usize, AppError> {
    if from >= to {
        return Ok(0);
    }
    let pair = symbol.to_ascii_lowercase();
    let step = timeframe.seconds();
    let mut cursor = from;
    let mut total = 0;
    let window = step * CHUNK_CANDLES;
    while cursor < to {
        let chunk_end = (cursor + window).min(to);
        let rows = public.history_v2(&symbol.to_ascii_uppercase(), timeframe.api_value(), cursor, chunk_end).await?;
        if rows.is_empty() {
            cursor = chunk_end;
            continue;
        }
        let mut candles: Vec<Candle> = Vec::with_capacity(rows.len());
        let mut furthest = cursor;
        for row in rows {
            let open_time = row.timestamp_seconds();
            furthest = furthest.max(open_time);
            if open_time + step > to + step {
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
        candles.sort_by_key(|candle| candle.open_time);
        total += cache.upsert_many(&pair, timeframe, &candles)?;
        let next = furthest + step;
        cursor = if next > cursor { next.min(chunk_end.max(cursor + step)) } else { chunk_end };
    }
    Ok(total)
}

pub async fn fetch_range(
    public: &PublicClient,
    cache: &mut MarketCache,
    symbol: &str,
    timeframe: Timeframe,
    from: i64,
    to: i64,
) -> Result<usize, AppError> {
    let pair = symbol.to_ascii_lowercase();
    let step = timeframe.seconds();
    let existing = cache.range(&pair, timeframe, from, to)?;
    let Some(first) = existing.first().map(|candle| candle.open_time) else {
        return fetch_window(public, cache, symbol, timeframe, from, to).await;
    };
    let Some(last) = existing.last().map(|candle| candle.open_time) else {
        return fetch_window(public, cache, symbol, timeframe, from, to).await;
    };
    let mut total = 0;
    if first > from + step {
        total += fetch_window(public, cache, symbol, timeframe, from, first).await?;
    }
    if last + step < to {
        total += fetch_window(public, cache, symbol, timeframe, last + step, to).await?;
    }
    Ok(total)
}

pub async fn run(
    config: &indodax_engine::EngineConfig,
    file_config: &FileConfig,
    options: &BacktestOptions,
) -> Result<BacktestReport, AppError> {
    let limiter = Arc::new(RateLimiter::new());
    let meter = Arc::new(Meter::new());
    let public = Arc::new(PublicClient::new(config.public.clone(), limiter, meter)?);
    let mut cache_path = config.market_cache.path.clone();
    if let Some(parent) = cache_path.parent() {
        std::fs::create_dir_all(parent).ok();
    }
    if cache_path.as_os_str().is_empty() {
        cache_path = PathBuf::from("data/market_cache.db");
    }
    let mut cache = MarketCache::open(&cache_path)?;

    let symbols: Vec<String> = options.symbols.iter().map(|value| value.to_ascii_lowercase()).collect();
    if symbols.is_empty() {
        return Err(AppError::Config("simbol backtest kosong".to_string()));
    }
    let warmup_seconds = config.execution.candle_lookback_entry as i64 * config.strategy.entry_timeframe.seconds();
    let entry_from = options.from - warmup_seconds;
    for symbol in &symbols {
        println!("mengunduh data {symbol} dari {} sampai {}", options.from, options.to);
        let count =
            fetch_range(&public, &mut cache, symbol, config.strategy.entry_timeframe, entry_from, options.to).await?;
        println!("  {} candle {} baru", count, config.strategy.entry_timeframe.label());
        let bias = fetch_range(
            &public,
            &mut cache,
            symbol,
            config.strategy.bias_timeframe,
            options.from - 200 * config.strategy.bias_timeframe.seconds(),
            options.to,
        )
        .await?;
        println!("  {} candle {} baru", bias, config.strategy.bias_timeframe.label());
    }
    if options.fetch_only {
        return Ok(BacktestReport::default());
    }

    let mut entry_candles: HashMap<String, Vec<Candle>> = HashMap::new();
    let mut bias_candles: HashMap<String, Vec<Candle>> = HashMap::new();
    for symbol in &symbols {
        entry_candles
            .insert(symbol.clone(), cache.range(symbol, config.strategy.entry_timeframe, entry_from, options.to)?);
        bias_candles.insert(
            symbol.clone(),
            cache.range(
                symbol,
                config.strategy.bias_timeframe,
                options.from - 200 * config.strategy.bias_timeframe.seconds(),
                options.to,
            )?,
        );
    }
    for symbol in &symbols {
        let count = entry_candles.get(symbol).map(Vec::len).unwrap_or(0);
        if count < 100 {
            return Err(AppError::Config(format!("data candle {symbol} tidak cukup: {count}")));
        }
    }

    let mut market = indodax_engine::MarketData::new(Arc::clone(&public), None);
    market.load_pairs().await?;
    let instruments = instruments_of(&market, config);

    let request = BacktestRequest {
        pairs: symbols.clone(),
        instruments,
        entry_candles,
        bias_candles,
        config: config.clone(),
        initial_equity_idr: file_config
            .backtest
            .initial_equity_idr
            .parse::<Decimal>()
            .map_err(|_| AppError::Config("initial_equity_idr backtest tidak valid".to_string()))?,
        start_time: options.from,
        end_time: options.to,
    };
    let mut report = run_backtest(&request)?;

    let database = Database::open(Mode::Backtest, &config.database_path())?;
    let run_id = database.create_backtest_run(&NewBacktestRun {
        created_at: indodax_engine::now_ms(),
        started_at: indodax_engine::now_ms(),
        symbols: symbols.join(","),
        start_time: options.from * 1000,
        end_time: options.to * 1000,
        initial_equity_idr: report.initial_equity_idr,
        config_snapshot: toml::to_string_pretty(file_config).unwrap_or_else(|_| String::new()),
    })?;
    for trade in &report.trades {
        database.insert_backtest_trade(&BacktestTradeRecord {
            id: 0,
            run_id,
            pair: trade.pair.clone(),
            entry_time: trade.entry_time * 1000,
            exit_time: trade.exit_time * 1000,
            entry_price: trade.entry_price,
            exit_price: trade.exit_price,
            quantity: trade.quantity,
            pnl_idr: trade.pnl_idr,
            r_multiple: trade.r_multiple,
            fees_idr: trade.fees_idr,
            exit_reason: trade.exit_reason.clone(),
        })?;
    }
    let stats_json = serde_json::to_string(&report.stats).unwrap_or_else(|_| "{}".to_string());
    database.finish_backtest_run(run_id, report.final_equity_idr, report.trades.len() as i64, &stats_json)?;
    report.run_id = Some(run_id);

    if options.export_csv {
        std::fs::create_dir_all(&options.export_dir).ok();
        let path = options.export_dir.join(format!("backtest-{run_id}.csv"));
        report.write_csv(&path)?;
        println!("ekspor CSV: {}", path.display());
    }
    Ok(report)
}

pub fn print_report(report: &BacktestReport) {
    let stats = &report.stats;
    println!("==================================================");
    println!("HASIL BACKTEST");
    println!("==================================================");
    println!("simbol           : {}", report.symbols.join(", "));
    println!("ekuitas awal     : {}", report.initial_equity_idr.normalize());
    println!("ekuitas akhir    : {}", report.final_equity_idr.normalize());
    println!("jumlah transaksi : {}", stats.trades);
    println!("menang / kalah   : {} / {}", stats.wins, stats.losses);
    println!("rasio menang     : {:.2}%", stats.win_rate);
    println!("profit factor    : {:.2}", stats.profit_factor);
    println!("ekspektasi       : {}", stats.expectancy_idr.normalize());
    println!("rata-rata R      : {:.2}", stats.average_r);
    println!("drawdown maks    : {} ({:.2}%)", stats.max_drawdown_idr.normalize(), stats.max_drawdown_percent);
    println!("sharpe           : {:.2}", stats.sharpe);
    println!("total fee        : {}", stats.total_fees_idr.normalize());
    println!("sinyal ditolak   : {}", report.rejected_signals);
    if !report.warnings.is_empty() {
        println!("peringatan       : {}", report.warnings.len());
        for warning in report.warnings.iter().take(5) {
            println!("  - {warning}");
        }
    }
}
