use rusqlite::{params, OptionalExtension};
use rust_decimal::Decimal;

use crate::db::{now_ms, Database};
use crate::error::StorageError;
use crate::models::{BacktestRunRecord, BacktestTradeRecord, NewBacktestRun};
use crate::parse_decimal;

impl Database {
    pub fn create_backtest_run(&self, run: &NewBacktestRun) -> Result<i64, StorageError> {
        self.connection().execute(
            "INSERT INTO backtest_runs (created_at, started_at, symbols, start_time, end_time,
                initial_equity_idr, final_equity_idr, trades, config_snapshot)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6, 0, ?7)",
            params![
                run.created_at,
                run.started_at,
                run.symbols,
                run.start_time,
                run.end_time,
                run.initial_equity_idr.normalize().to_string(),
                run.config_snapshot,
            ],
        )?;
        Ok(self.connection().last_insert_rowid())
    }

    pub fn finish_backtest_run(
        &self,
        run_id: i64,
        final_equity_idr: Decimal,
        trades: i64,
        stats_json: &str,
    ) -> Result<(), StorageError> {
        self.connection().execute(
            "UPDATE backtest_runs SET finished_at = ?2, final_equity_idr = ?3, trades = ?4, stats_json = ?5
             WHERE id = ?1",
            params![run_id, now_ms(), final_equity_idr.normalize().to_string(), trades, stats_json],
        )?;
        Ok(())
    }

    pub fn insert_backtest_trade(&self, trade: &BacktestTradeRecord) -> Result<i64, StorageError> {
        self.connection().execute(
            "INSERT INTO backtest_trades (run_id, pair, entry_time, exit_time, entry_price, exit_price,
                quantity, pnl_idr, r_multiple, fees_idr, exit_reason)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                trade.run_id,
                trade.pair.to_ascii_lowercase(),
                trade.entry_time,
                trade.exit_time,
                trade.entry_price.normalize().to_string(),
                trade.exit_price.normalize().to_string(),
                trade.quantity.normalize().to_string(),
                trade.pnl_idr.normalize().to_string(),
                trade.r_multiple.normalize().to_string(),
                trade.fees_idr.normalize().to_string(),
                trade.exit_reason,
            ],
        )?;
        Ok(self.connection().last_insert_rowid())
    }

    pub fn backtest_run(&self, run_id: i64) -> Result<Option<BacktestRunRecord>, StorageError> {
        let record = self
            .connection()
            .query_row(
                "SELECT id, created_at, started_at, finished_at, symbols, start_time, end_time, initial_equity_idr,
                        final_equity_idr, trades, config_snapshot, stats_json
                 FROM backtest_runs WHERE id = ?1",
                params![run_id],
                map_run,
            )
            .optional()?;
        Ok(record)
    }

    pub fn backtest_runs(&self, limit: usize) -> Result<Vec<BacktestRunRecord>, StorageError> {
        let mut statement = self.connection().prepare(
            "SELECT id, created_at, started_at, finished_at, symbols, start_time, end_time, initial_equity_idr,
                    final_equity_idr, trades, config_snapshot, stats_json
             FROM backtest_runs ORDER BY id DESC LIMIT ?1",
        )?;
        let rows = statement.query_map(params![limit as i64], map_run)?;
        let mut result = Vec::new();
        for row in rows {
            result.push(row?);
        }
        Ok(result)
    }

    pub fn backtest_trades(&self, run_id: i64) -> Result<Vec<BacktestTradeRecord>, StorageError> {
        let mut statement = self.connection().prepare(
            "SELECT id, run_id, pair, entry_time, exit_time, entry_price, exit_price, quantity, pnl_idr,
                    r_multiple, fees_idr, exit_reason
             FROM backtest_trades WHERE run_id = ?1 ORDER BY entry_time ASC",
        )?;
        let rows = statement.query_map(params![run_id], |row| {
            let entry_price: String = row.get(5)?;
            let exit_price: String = row.get(6)?;
            let quantity: String = row.get(7)?;
            let pnl: String = row.get(8)?;
            let r_multiple: String = row.get(9)?;
            let fees: String = row.get(10)?;
            Ok(BacktestTradeRecord {
                id: row.get(0)?,
                run_id: row.get(1)?,
                pair: row.get(2)?,
                entry_time: row.get(3)?,
                exit_time: row.get(4)?,
                entry_price: parse_decimal(&entry_price),
                exit_price: parse_decimal(&exit_price),
                quantity: parse_decimal(&quantity),
                pnl_idr: parse_decimal(&pnl),
                r_multiple: parse_decimal(&r_multiple),
                fees_idr: parse_decimal(&fees),
                exit_reason: row.get(11)?,
            })
        })?;
        let mut result = Vec::new();
        for row in rows {
            result.push(row?);
        }
        Ok(result)
    }
}

fn map_run(row: &rusqlite::Row<'_>) -> rusqlite::Result<BacktestRunRecord> {
    let initial: String = row.get(7)?;
    let final_equity: String = row.get(8)?;
    Ok(BacktestRunRecord {
        id: row.get(0)?,
        created_at: row.get(1)?,
        started_at: row.get(2)?,
        finished_at: row.get(3)?,
        symbols: row.get(4)?,
        start_time: row.get(5)?,
        end_time: row.get(6)?,
        initial_equity_idr: parse_decimal(&initial),
        final_equity_idr: parse_decimal(&final_equity),
        trades: row.get(9)?,
        config_snapshot: row.get(10)?,
        stats_json: row.get(11)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mode::Mode;

    #[test]
    fn backtest_run_and_trades_persist() {
        let database = Database::open_in_memory(Mode::Backtest).expect("basis data");
        let run_id = database
            .create_backtest_run(&NewBacktestRun {
                created_at: 1,
                started_at: 2,
                symbols: "btcidr,ethidr".to_string(),
                start_time: 100,
                end_time: 200,
                initial_equity_idr: Decimal::from(10_000_000),
                config_snapshot: "{}".to_string(),
            })
            .expect("run");
        database
            .insert_backtest_trade(&BacktestTradeRecord {
                id: 0,
                run_id,
                pair: "btcidr".to_string(),
                entry_time: 150,
                exit_time: 160,
                entry_price: Decimal::from(1000),
                exit_price: Decimal::from(1100),
                quantity: Decimal::from(10),
                pnl_idr: Decimal::from(1000),
                r_multiple: Decimal::from(2),
                fees_idr: Decimal::from(20),
                exit_reason: "TAKE_PROFIT".to_string(),
            })
            .expect("trade");
        database.finish_backtest_run(run_id, Decimal::from(10_001_000), 1, "{}").expect("selesai");
        let run = database.backtest_run(run_id).expect("ambil").expect("ada");
        assert_eq!(run.trades, 1);
        assert_eq!(run.final_equity_idr, Decimal::from(10_001_000));
        assert!(run.finished_at.is_some());
        let trades = database.backtest_trades(run_id).expect("trade");
        assert_eq!(trades.len(), 1);
        assert_eq!(trades[0].pair, "btcidr");
        assert_eq!(trades[0].exit_price, Decimal::from(1100));
        assert_eq!(trades[0].exit_reason, "TAKE_PROFIT");
    }
}
