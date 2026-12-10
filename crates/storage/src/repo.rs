use std::collections::BTreeMap;

use indodax_smc::OrderBlock;
use rusqlite::{params, OptionalExtension, Row};
use rust_decimal::Decimal;

use crate::db::{now_ms, Database};
use crate::error::StorageError;
use crate::models::*;
use crate::parse_decimal;

fn get_decimal(row: &Row<'_>, index: usize) -> rusqlite::Result<Decimal> {
    let value: String = row.get(index)?;
    Ok(parse_decimal(&value))
}

fn get_optional_decimal(row: &Row<'_>, index: usize) -> rusqlite::Result<Option<Decimal>> {
    let value: Option<String> = row.get(index)?;
    Ok(value.map(|item| parse_decimal(&item)))
}

fn text(value: Decimal) -> String {
    value.normalize().to_string()
}

impl Database {
    pub fn insert_position(&self, position: &NewPosition) -> Result<i64, StorageError> {
        self.connection().execute(
            "INSERT INTO positions (pair, status, entry_price, quantity, remaining_quantity, stop_price,
                take_profit, initial_stop, opened_at, risk_idr, risk_percent, order_block_key,
                entry_order_id, max_price, realized_pnl_idr, fees_idr)
             VALUES (?1, 'OPEN', ?2, ?3, ?3, ?4, ?5, ?4, ?6, ?7, ?8, ?9, ?10, ?2, '0', '0')",
            params![
                position.pair.to_ascii_lowercase(),
                text(position.entry_price),
                text(position.quantity),
                text(position.stop_price),
                text(position.take_profit),
                position.opened_at,
                text(position.risk_idr),
                text(position.risk_percent),
                position.order_block_key,
                position.entry_order_id,
            ],
        )?;
        Ok(self.connection().last_insert_rowid())
    }

    pub fn position_by_id(&self, id: i64) -> Result<Option<PositionRecord>, StorageError> {
        let position = self
            .connection()
            .query_row(
                "SELECT id, pair, status, entry_price, quantity, remaining_quantity, stop_price, take_profit,
                        initial_stop, opened_at, closed_at, exit_price, realized_pnl_idr, fees_idr, risk_idr,
                        risk_percent, order_block_key, entry_order_id, exit_order_id, max_price, trailing_active,
                        partial_taken, note
                 FROM positions WHERE id = ?1",
                params![id],
                map_position,
            )
            .optional()?;
        position.transpose()
    }

    pub fn open_positions(&self) -> Result<Vec<PositionRecord>, StorageError> {
        let mut statement = self.connection().prepare(
            "SELECT id, pair, status, entry_price, quantity, remaining_quantity, stop_price, take_profit,
                    initial_stop, opened_at, closed_at, exit_price, realized_pnl_idr, fees_idr, risk_idr,
                    risk_percent, order_block_key, entry_order_id, exit_order_id, max_price, trailing_active,
                    partial_taken, note
             FROM positions WHERE status = 'OPEN' ORDER BY opened_at ASC",
        )?;
        let rows = statement.query_map([], map_position)?;
        let mut result = Vec::new();
        for row in rows {
            result.push(row??);
        }
        Ok(result)
    }

    pub fn open_position_by_pair(&self, pair: &str) -> Result<Option<PositionRecord>, StorageError> {
        let position = self
            .connection()
            .query_row(
                "SELECT id, pair, status, entry_price, quantity, remaining_quantity, stop_price, take_profit,
                        initial_stop, opened_at, closed_at, exit_price, realized_pnl_idr, fees_idr, risk_idr,
                        risk_percent, order_block_key, entry_order_id, exit_order_id, max_price, trailing_active,
                        partial_taken, note
                 FROM positions WHERE status = 'OPEN' AND pair = ?1 ORDER BY opened_at DESC LIMIT 1",
                params![pair.to_ascii_lowercase()],
                map_position,
            )
            .optional()?;
        position.transpose()
    }

    pub fn closed_positions(&self) -> Result<Vec<PositionRecord>, StorageError> {
        let mut statement = self.connection().prepare(
            "SELECT id, pair, status, entry_price, quantity, remaining_quantity, stop_price, take_profit,
                    initial_stop, opened_at, closed_at, exit_price, realized_pnl_idr, fees_idr, risk_idr,
                    risk_percent, order_block_key, entry_order_id, exit_order_id, max_price, trailing_active,
                    partial_taken, note
             FROM positions WHERE status = 'CLOSED' ORDER BY closed_at ASC",
        )?;
        let rows = statement.query_map([], map_position)?;
        let mut result = Vec::new();
        for row in rows {
            result.push(row??);
        }
        Ok(result)
    }

    pub fn update_position_tracking(
        &self,
        id: i64,
        max_price: Decimal,
        stop_price: Decimal,
        trailing_active: bool,
    ) -> Result<(), StorageError> {
        self.connection().execute(
            "UPDATE positions SET max_price = ?2, stop_price = ?3, trailing_active = ?4 WHERE id = ?1",
            params![id, text(max_price), text(stop_price), trailing_active as i64],
        )?;
        Ok(())
    }

    pub fn mark_partial_taken(
        &self,
        id: i64,
        remaining_quantity: Decimal,
        pnl_idr: Decimal,
        fee_idr: Decimal,
    ) -> Result<(), StorageError> {
        self.connection().execute(
            "UPDATE positions SET partial_taken = 1, remaining_quantity = ?2,
                realized_pnl_idr = ?3, fees_idr = ?4 WHERE id = ?1",
            params![id, text(remaining_quantity), text(pnl_idr), text(fee_idr)],
        )?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn close_position(
        &self,
        id: i64,
        exit_price: Decimal,
        realized_pnl_idr: Decimal,
        fees_idr: Decimal,
        closed_at: i64,
        exit_order_id: Option<&str>,
        note: Option<&str>,
    ) -> Result<(), StorageError> {
        self.connection().execute(
            "UPDATE positions SET status = 'CLOSED', exit_price = ?2, realized_pnl_idr = ?3, fees_idr = ?4,
                closed_at = ?5, exit_order_id = ?6, remaining_quantity = '0', note = COALESCE(?7, note)
             WHERE id = ?1",
            params![id, text(exit_price), text(realized_pnl_idr), text(fees_idr), closed_at, exit_order_id, note],
        )?;
        Ok(())
    }

    pub fn insert_order(&self, order: &NewOrder) -> Result<i64, StorageError> {
        self.connection().execute(
            "INSERT INTO orders (pair, client_order_id, side, order_type, price, quantity, quote_quantity,
                status, purpose, position_id, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?11)
             ON CONFLICT(client_order_id) DO UPDATE SET status = excluded.status, updated_at = excluded.updated_at",
            params![
                order.pair.to_ascii_lowercase(),
                order.client_order_id,
                order.side,
                order.order_type,
                order.price.map(text),
                order.quantity.map(text),
                order.quote_quantity.map(text),
                order.status,
                order.purpose,
                order.position_id,
                order.created_at,
            ],
        )?;
        Ok(self.connection().last_insert_rowid())
    }

    pub fn update_order_status(
        &self,
        client_order_id: &str,
        status: &str,
        exchange_order_id: Option<&str>,
    ) -> Result<(), StorageError> {
        self.connection().execute(
            "UPDATE orders SET status = ?2, exchange_order_id = COALESCE(?3, exchange_order_id), updated_at = ?4
             WHERE client_order_id = ?1",
            params![client_order_id, status, exchange_order_id, now_ms()],
        )?;
        Ok(())
    }

    pub fn order_by_client_id(&self, client_order_id: &str) -> Result<Option<OrderRecord>, StorageError> {
        let record = self
            .connection()
            .query_row(
                "SELECT id, pair, client_order_id, exchange_order_id, side, order_type, price, quantity,
                        quote_quantity, status, purpose, position_id, created_at, updated_at
                 FROM orders WHERE client_order_id = ?1",
                params![client_order_id],
                map_order,
            )
            .optional()?;
        record.transpose()
    }

    pub fn open_orders(&self) -> Result<Vec<OrderRecord>, StorageError> {
        let mut statement = self.connection().prepare(
            "SELECT id, pair, client_order_id, exchange_order_id, side, order_type, price, quantity,
                    quote_quantity, status, purpose, position_id, created_at, updated_at
             FROM orders WHERE status IN ('NEW', 'PARTIALLY_FILLED') ORDER BY created_at ASC",
        )?;
        let rows = statement.query_map([], map_order)?;
        let mut result = Vec::new();
        for row in rows {
            result.push(row??);
        }
        Ok(result)
    }

    pub fn recent_orders(&self, limit: usize) -> Result<Vec<OrderRecord>, StorageError> {
        let mut statement = self.connection().prepare(
            "SELECT id, pair, client_order_id, exchange_order_id, side, order_type, price, quantity,
                    quote_quantity, status, purpose, position_id, created_at, updated_at
             FROM orders ORDER BY created_at DESC LIMIT ?1",
        )?;
        let rows = statement.query_map(params![limit as i64], map_order)?;
        let mut result = Vec::new();
        for row in rows {
            result.push(row??);
        }
        Ok(result)
    }

    pub fn insert_fill(&self, fill: &NewFill) -> Result<i64, StorageError> {
        self.connection().execute(
            "INSERT INTO fills (pair, order_id, trade_id, price, quantity, quote_quantity, fee_idr, fee_asset,
                is_maker, position_id, filled_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                fill.pair.to_ascii_lowercase(),
                fill.order_id,
                fill.trade_id,
                text(fill.price),
                text(fill.quantity),
                text(fill.quote_quantity),
                text(fill.fee_idr),
                fill.fee_asset,
                fill.is_maker as i64,
                fill.position_id,
                fill.filled_at,
            ],
        )?;
        Ok(self.connection().last_insert_rowid())
    }

    pub fn fills_for_position(&self, position_id: i64) -> Result<Vec<FillRecord>, StorageError> {
        let mut statement = self.connection().prepare(
            "SELECT id, pair, order_id, trade_id, price, quantity, quote_quantity, fee_idr, fee_asset, is_maker,
                    position_id, filled_at
             FROM fills WHERE position_id = ?1 ORDER BY filled_at ASC",
        )?;
        let rows = statement.query_map(params![position_id], map_fill)?;
        let mut result = Vec::new();
        for row in rows {
            result.push(row??);
        }
        Ok(result)
    }

    pub fn recent_fills(&self, limit: usize) -> Result<Vec<FillRecord>, StorageError> {
        let mut statement = self.connection().prepare(
            "SELECT id, pair, order_id, trade_id, price, quantity, quote_quantity, fee_idr, fee_asset, is_maker,
                    position_id, filled_at
             FROM fills ORDER BY filled_at DESC LIMIT ?1",
        )?;
        let rows = statement.query_map(params![limit as i64], map_fill)?;
        let mut result = Vec::new();
        for row in rows {
            result.push(row??);
        }
        Ok(result)
    }

    pub fn insert_equity(&self, snapshot: &EquitySnapshot) -> Result<(), StorageError> {
        self.connection().execute(
            "INSERT INTO equity_snapshots (at, equity_idr, free_idr, locked_idr, position_value_idr,
                unrealized_pnl_idr, realized_today_idr)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                snapshot.at,
                text(snapshot.equity_idr),
                text(snapshot.free_idr),
                text(snapshot.locked_idr),
                text(snapshot.position_value_idr),
                text(snapshot.unrealized_pnl_idr),
                text(snapshot.realized_today_idr),
            ],
        )?;
        Ok(())
    }

    pub fn equity_series(&self, since: i64) -> Result<Vec<EquitySnapshot>, StorageError> {
        let mut statement = self.connection().prepare(
            "SELECT id, at, equity_idr, free_idr, locked_idr, position_value_idr, unrealized_pnl_idr,
                    realized_today_idr
             FROM equity_snapshots WHERE at >= ?1 ORDER BY at ASC",
        )?;
        let rows = statement.query_map(params![since], |row| {
            Ok(EquitySnapshot {
                id: row.get(0)?,
                at: row.get(1)?,
                equity_idr: get_decimal(row, 2)?,
                free_idr: get_decimal(row, 3)?,
                locked_idr: get_decimal(row, 4)?,
                position_value_idr: get_decimal(row, 5)?,
                unrealized_pnl_idr: get_decimal(row, 6)?,
                realized_today_idr: get_decimal(row, 7)?,
            })
        })?;
        let mut result = Vec::new();
        for row in rows {
            result.push(row?);
        }
        Ok(result)
    }

    pub fn latest_equity(&self) -> Result<Option<EquitySnapshot>, StorageError> {
        let record = self
            .connection()
            .query_row(
                "SELECT id, at, equity_idr, free_idr, locked_idr, position_value_idr, unrealized_pnl_idr,
                        realized_today_idr
                 FROM equity_snapshots ORDER BY at DESC LIMIT 1",
                [],
                |row| {
                    Ok(EquitySnapshot {
                        id: row.get(0)?,
                        at: row.get(1)?,
                        equity_idr: get_decimal(row, 2)?,
                        free_idr: get_decimal(row, 3)?,
                        locked_idr: get_decimal(row, 4)?,
                        position_value_idr: get_decimal(row, 5)?,
                        unrealized_pnl_idr: get_decimal(row, 6)?,
                        realized_today_idr: get_decimal(row, 7)?,
                    })
                },
            )
            .optional()?;
        Ok(record)
    }

    pub fn insert_signal(&self, signal: &SignalRecord) -> Result<i64, StorageError> {
        self.connection().execute(
            "INSERT INTO signals (pair, timeframe, kind, direction, level, price, at, order_block_key, payload)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                signal.pair.to_ascii_lowercase(),
                signal.timeframe,
                signal.kind,
                signal.direction,
                text(signal.level),
                text(signal.price),
                signal.at,
                signal.order_block_key,
                signal.payload,
            ],
        )?;
        Ok(self.connection().last_insert_rowid())
    }

    pub fn recent_signals(&self, limit: usize) -> Result<Vec<SignalRecord>, StorageError> {
        let mut statement = self.connection().prepare(
            "SELECT id, pair, timeframe, kind, direction, level, price, at, order_block_key, payload
             FROM signals ORDER BY at DESC LIMIT ?1",
        )?;
        let rows = statement.query_map(params![limit as i64], |row| {
            Ok(SignalRecord {
                id: row.get(0)?,
                pair: row.get(1)?,
                timeframe: row.get(2)?,
                kind: row.get(3)?,
                direction: row.get(4)?,
                level: get_decimal(row, 5)?,
                price: get_decimal(row, 6)?,
                at: row.get(7)?,
                order_block_key: row.get(8)?,
                payload: row.get(9)?,
            })
        })?;
        let mut result = Vec::new();
        for row in rows {
            result.push(row?);
        }
        Ok(result)
    }

    pub fn upsert_order_block(&self, pair: &str, block: &OrderBlock) -> Result<(), StorageError> {
        self.connection().execute(
            "INSERT INTO order_blocks (pair, bias, internal, top, bottom, bar_time, confirmed_time, active)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 1)
             ON CONFLICT(pair, bias, internal, bar_time) DO UPDATE SET top = excluded.top,
                bottom = excluded.bottom, confirmed_time = excluded.confirmed_time, active = 1, mitigated_time = NULL",
            params![
                pair.to_ascii_lowercase(),
                bias_label(block.bias),
                block.internal as i64,
                text(block.top),
                text(block.bottom),
                block.bar_time,
                block.confirmed_time,
            ],
        )?;
        Ok(())
    }

    pub fn mitigate_order_block(&self, pair: &str, block: &OrderBlock, at: i64) -> Result<(), StorageError> {
        self.connection().execute(
            "UPDATE order_blocks SET active = 0, mitigated_time = ?3
             WHERE pair = ?1 AND bias = ?2 AND internal = ?4 AND bar_time = ?5",
            params![pair.to_ascii_lowercase(), bias_label(block.bias), at, block.internal as i64, block.bar_time],
        )?;
        Ok(())
    }

    pub fn active_order_blocks(&self, pair: &str) -> Result<Vec<OrderBlockRecord>, StorageError> {
        let mut statement = self.connection().prepare(
            "SELECT id, pair, bias, internal, top, bottom, bar_time, confirmed_time, active, mitigated_time
             FROM order_blocks WHERE pair = ?1 AND active = 1 ORDER BY bar_time DESC",
        )?;
        let rows = statement.query_map(params![pair.to_ascii_lowercase()], |row| {
            Ok(OrderBlockRecord {
                id: row.get(0)?,
                pair: row.get(1)?,
                bias: row.get(2)?,
                internal: row.get::<_, i64>(3)? != 0,
                top: get_decimal(row, 4)?,
                bottom: get_decimal(row, 5)?,
                bar_time: row.get(6)?,
                confirmed_time: row.get(7)?,
                active: row.get::<_, i64>(8)? != 0,
                mitigated_time: row.get(9)?,
            })
        })?;
        let mut result = Vec::new();
        for row in rows {
            result.push(row?);
        }
        Ok(result)
    }

    pub fn insert_journal(
        &self,
        level: &str,
        category: &str,
        pair: Option<&str>,
        message: &str,
        context: Option<&str>,
    ) -> Result<(), StorageError> {
        self.connection().execute(
            "INSERT INTO journal (at, level, category, pair, message, context) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![now_ms(), level, category, pair.map(|value| value.to_ascii_lowercase()), message, context],
        )?;
        Ok(())
    }

    pub fn recent_journal(&self, limit: usize) -> Result<Vec<JournalRecord>, StorageError> {
        let mut statement = self.connection().prepare(
            "SELECT id, at, level, category, pair, message, context FROM journal ORDER BY at DESC, id DESC LIMIT ?1",
        )?;
        let rows = statement.query_map(params![limit as i64], |row| {
            Ok(JournalRecord {
                id: row.get(0)?,
                at: row.get(1)?,
                level: row.get(2)?,
                category: row.get(3)?,
                pair: row.get(4)?,
                message: row.get(5)?,
                context: row.get(6)?,
            })
        })?;
        let mut result = Vec::new();
        for row in rows {
            result.push(row?);
        }
        Ok(result)
    }

    pub fn insert_fee(&self, fee: &FeeRecord) -> Result<(), StorageError> {
        self.connection().execute(
            "INSERT INTO fees (pair, order_id, trade_id, kind, taker, amount_idr, at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                fee.pair.to_ascii_lowercase(),
                fee.order_id,
                fee.trade_id,
                fee.kind,
                fee.taker as i64,
                text(fee.amount_idr),
                fee.at
            ],
        )?;
        Ok(())
    }

    pub fn total_fees(&self) -> Result<Decimal, StorageError> {
        let mut statement = self.connection().prepare("SELECT amount_idr FROM fees")?;
        let rows = statement.query_map([], |row| get_decimal(row, 0))?;
        let mut total = Decimal::ZERO;
        for row in rows {
            total += row?;
        }
        Ok(total)
    }

    pub fn add_daily_pnl(
        &self,
        date: &str,
        realized_delta: Decimal,
        fee_delta: Decimal,
        trade_delta: i64,
    ) -> Result<(), StorageError> {
        let existing: Option<(String, String, i64)> = self
            .connection()
            .query_row("SELECT realized_idr, fees_idr, trades FROM daily_pnl WHERE date = ?1", params![date], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .optional()?;
        let (realized, fees, trades) = match existing {
            Some((realized, fees, trades)) => {
                (parse_decimal(&realized) + realized_delta, parse_decimal(&fees) + fee_delta, trades + trade_delta)
            }
            None => (realized_delta, fee_delta, trade_delta),
        };
        self.connection().execute(
            "INSERT INTO daily_pnl (date, realized_idr, fees_idr, trades) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(date) DO UPDATE SET realized_idr = excluded.realized_idr,
                fees_idr = excluded.fees_idr, trades = excluded.trades",
            params![date, text(realized), text(fees), trades],
        )?;
        Ok(())
    }

    pub fn daily_pnl_series(&self) -> Result<Vec<(String, Decimal, i64)>, StorageError> {
        let mut statement =
            self.connection().prepare("SELECT date, realized_idr, trades FROM daily_pnl ORDER BY date ASC")?;
        let rows = statement
            .query_map([], |row| Ok((row.get::<_, String>(0)?, get_decimal(row, 1)?, row.get::<_, i64>(2)?)))?;
        let mut result = Vec::new();
        for row in rows {
            result.push(row?);
        }
        Ok(result)
    }

    pub fn realized_summary(
        &self,
        day_start_ms: i64,
        week_start_ms: i64,
        month_start_ms: i64,
    ) -> Result<RealizedSummary, StorageError> {
        let mut summary = RealizedSummary::default();
        for position in self.closed_positions()? {
            let Some(closed_at) = position.closed_at else {
                continue;
            };
            summary.total_idr += position.realized_pnl_idr;
            summary.total_fees_idr += position.fees_idr;
            summary.trades += 1;
            if closed_at >= month_start_ms {
                summary.month_idr += position.realized_pnl_idr;
            }
            if closed_at >= week_start_ms {
                summary.week_idr += position.realized_pnl_idr;
            }
            if closed_at >= day_start_ms {
                summary.today_idr += position.realized_pnl_idr;
            }
        }
        Ok(summary)
    }

    pub fn monthly_returns(&self) -> Result<BTreeMap<String, Decimal>, StorageError> {
        let mut result: BTreeMap<String, Decimal> = BTreeMap::new();
        for position in self.closed_positions()? {
            let Some(closed_at) = position.closed_at else {
                continue;
            };
            let key = month_key(closed_at);
            *result.entry(key).or_insert(Decimal::ZERO) += position.realized_pnl_idr;
        }
        Ok(result)
    }

    pub fn per_pair_statistics(&self) -> Result<BTreeMap<String, (i64, Decimal)>, StorageError> {
        let mut result: BTreeMap<String, (i64, Decimal)> = BTreeMap::new();
        for position in self.closed_positions()? {
            let entry = result.entry(position.pair.clone()).or_insert((0, Decimal::ZERO));
            entry.0 += 1;
            entry.1 += position.realized_pnl_idr;
        }
        Ok(result)
    }

    pub fn purge_orders_except(&self, keep_status: &[&str]) -> Result<usize, StorageError> {
        let placeholders = keep_status.iter().map(|_| "?").collect::<Vec<_>>().join(", ");
        let query = format!("DELETE FROM orders WHERE status NOT IN ({placeholders})");
        let mut statement = self.connection().prepare(&query)?;
        let params: Vec<&dyn rusqlite::ToSql> = keep_status.iter().map(|value| value as &dyn rusqlite::ToSql).collect();
        let removed = statement.execute(params.as_slice())?;
        Ok(removed)
    }

    pub fn pending_order_exists(&self, pair: &str, purpose: &str) -> Result<bool, StorageError> {
        let count: i64 = self.connection().query_row(
            "SELECT COUNT(*) FROM orders WHERE pair = ?1 AND purpose = ?2 AND status IN ('NEW', 'PARTIALLY_FILLED')",
            params![pair.to_ascii_lowercase(), purpose],
            |row| row.get(0),
        )?;
        Ok(count > 0)
    }
}

fn month_key(timestamp_ms: i64) -> String {
    let seconds = timestamp_ms.div_euclid(1000);
    let days = seconds.div_euclid(86_400);
    let (year, month) = civil_from_days(days);
    format!("{year:04}-{month:02}")
}

fn civil_from_days(days: i64) -> (i64, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let mut year = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    if month <= 2 {
        year += 1;
    }
    (year, month)
}

fn map_position(row: &Row<'_>) -> rusqlite::Result<Result<PositionRecord, StorageError>> {
    let status_text: String = row.get(2)?;
    let status = match status_text.parse::<PositionStatus>() {
        Ok(value) => value,
        Err(error) => return Ok(Err(error)),
    };
    Ok(Ok(PositionRecord {
        id: row.get(0)?,
        pair: row.get(1)?,
        status,
        entry_price: get_decimal(row, 3)?,
        quantity: get_decimal(row, 4)?,
        remaining_quantity: get_decimal(row, 5)?,
        stop_price: get_decimal(row, 6)?,
        take_profit: get_decimal(row, 7)?,
        initial_stop: get_decimal(row, 8)?,
        opened_at: row.get(9)?,
        closed_at: row.get(10)?,
        exit_price: get_optional_decimal(row, 11)?,
        realized_pnl_idr: get_decimal(row, 12)?,
        fees_idr: get_decimal(row, 13)?,
        risk_idr: get_decimal(row, 14)?,
        risk_percent: get_decimal(row, 15)?,
        order_block_key: row.get(16)?,
        entry_order_id: row.get(17)?,
        exit_order_id: row.get(18)?,
        max_price: get_decimal(row, 19)?,
        trailing_active: row.get::<_, i64>(20)? != 0,
        partial_taken: row.get::<_, i64>(21)? != 0,
        note: row.get(22)?,
    }))
}

fn map_order(row: &Row<'_>) -> rusqlite::Result<Result<OrderRecord, StorageError>> {
    Ok(Ok(OrderRecord {
        id: row.get(0)?,
        pair: row.get(1)?,
        client_order_id: row.get(2)?,
        exchange_order_id: row.get(3)?,
        side: row.get(4)?,
        order_type: row.get(5)?,
        price: get_optional_decimal(row, 6)?,
        quantity: get_optional_decimal(row, 7)?,
        quote_quantity: get_optional_decimal(row, 8)?,
        status: row.get(9)?,
        purpose: row.get(10)?,
        position_id: row.get(11)?,
        created_at: row.get(12)?,
        updated_at: row.get(13)?,
    }))
}

fn map_fill(row: &Row<'_>) -> rusqlite::Result<Result<FillRecord, StorageError>> {
    Ok(Ok(FillRecord {
        id: row.get(0)?,
        pair: row.get(1)?,
        order_id: row.get(2)?,
        trade_id: row.get(3)?,
        price: get_decimal(row, 4)?,
        quantity: get_decimal(row, 5)?,
        quote_quantity: get_decimal(row, 6)?,
        fee_idr: get_decimal(row, 7)?,
        fee_asset: row.get(8)?,
        is_maker: row.get::<_, i64>(9)? != 0,
        position_id: row.get(10)?,
        filled_at: row.get(11)?,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mode::Mode;
    use indodax_smc::Bias;

    fn database() -> Database {
        Database::open_in_memory(Mode::Paper).expect("basis data")
    }

    fn new_position() -> NewPosition {
        NewPosition {
            pair: "btcidr".to_string(),
            entry_price: Decimal::from(1_000_000),
            quantity: Decimal::new(15, 2),
            stop_price: Decimal::from(950_000),
            take_profit: Decimal::from(1_100_000),
            risk_idr: Decimal::from(100_000),
            risk_percent: Decimal::ONE,
            order_block_key: Some("BULLISH-1-2".to_string()),
            entry_order_id: Some("btcidr-buy-1".to_string()),
            opened_at: 1_700_000_000_000,
        }
    }

    #[test]
    fn position_lifecycle_is_persisted() {
        let database = database();
        let id = database.insert_position(&new_position()).expect("simpan");
        let open = database.open_positions().expect("buka");
        assert_eq!(open.len(), 1);
        assert_eq!(open[0].pair, "btcidr");
        assert_eq!(open[0].remaining_quantity, Decimal::new(15, 2));
        assert!(database.open_position_by_pair("BTCIDR").expect("cari").is_some());

        database
            .close_position(
                id,
                Decimal::from(1_050_000),
                Decimal::from(75_000),
                Decimal::from(3_000),
                1_700_100_000_000,
                Some("sell-1"),
                Some("take profit"),
            )
            .expect("tutup");
        assert!(database.open_positions().expect("buka").is_empty());
        let closed = database.closed_positions().expect("tertutup");
        assert_eq!(closed.len(), 1);
        assert_eq!(closed[0].realized_pnl_idr, Decimal::from(75_000));
        assert_eq!(closed[0].remaining_quantity, Decimal::ZERO);
    }

    #[test]
    fn orders_are_unique_by_client_id() {
        let database = database();
        let order = NewOrder {
            pair: "btcidr".to_string(),
            client_order_id: "btcidr-buy-1".to_string(),
            side: "BUY".to_string(),
            order_type: "LIMIT".to_string(),
            price: Some(Decimal::from(1_000_000)),
            quantity: Some(Decimal::new(1, 1)),
            quote_quantity: None,
            status: "NEW".to_string(),
            purpose: "ENTRY".to_string(),
            position_id: None,
            created_at: 1,
        };
        database.insert_order(&order).expect("simpan");
        database.insert_order(&order).expect("idempoten");
        assert_eq!(database.open_orders().expect("buka").len(), 1);
        database.update_order_status("btcidr-buy-1", "FILLED", Some("6423")).expect("ubah");
        assert!(database.open_orders().expect("buka").is_empty());
        let record = database.order_by_client_id("btcidr-buy-1").expect("cari").expect("ada");
        assert_eq!(record.exchange_order_id, Some("6423".to_string()));
        assert_eq!(record.status, "FILLED");
    }

    #[test]
    fn realized_summary_splits_time_windows() {
        let database = database();
        let mut first = new_position();
        first.opened_at = 1_700_000_000_000;
        let id = database.insert_position(&first).expect("simpan");
        database
            .close_position(
                id,
                Decimal::from(1_050_000),
                Decimal::from(50_000),
                Decimal::from(1_000),
                1_700_050_000_000,
                None,
                None,
            )
            .expect("tutup");

        let summary = database.realized_summary(1_700_050_000_000, 0, 0).expect("ringkasan");
        assert_eq!(summary.today_idr, Decimal::from(50_000));
        assert_eq!(summary.total_idr, Decimal::from(50_000));
        assert_eq!(summary.total_fees_idr, Decimal::from(1_000));
        assert_eq!(summary.trades, 1);
        assert_eq!(summary.net_total(), Decimal::from(49_000));
    }

    #[test]
    fn order_blocks_are_upserted_and_mitigated() {
        let database = database();
        let block = OrderBlock {
            raw_high: Decimal::from(101),
            raw_low: Decimal::from(99),
            top: Decimal::from(101),
            bottom: Decimal::from(99),
            bar_time: 1_700_000_000,
            bar_index: 7,
            bias: Bias::Bullish,
            internal: false,
            confirmed_time: 1_700_000_900,
        };
        database.upsert_order_block("btcidr", &block).expect("simpan");
        database.upsert_order_block("btcidr", &block).expect("upsert");
        assert_eq!(database.active_order_blocks("btcidr").expect("aktif").len(), 1);
        database.mitigate_order_block("btcidr", &block, 1_700_001_800).expect("mitigasi");
        assert!(database.active_order_blocks("btcidr").expect("aktif").is_empty());
    }

    #[test]
    fn journal_and_fees_are_recorded() {
        let database = database();
        database.insert_journal("INFO", "SISTEM", Some("btcidr"), "bot mulai", None).expect("jurnal");
        assert_eq!(database.recent_journal(10).expect("jurnal").len(), 1);
        database
            .insert_fee(&FeeRecord {
                id: 0,
                pair: "btcidr".to_string(),
                order_id: "1".to_string(),
                trade_id: None,
                kind: "TAKER".to_string(),
                taker: true,
                amount_idr: Decimal::from(1_500),
                at: 1,
            })
            .expect("fee");
        assert_eq!(database.total_fees().expect("total"), Decimal::from(1_500));
    }

    #[test]
    fn monthly_key_uses_calendar_month() {
        assert_eq!(month_key(1_700_000_000_000), "2023-11");
        assert_eq!(month_key(0), "1970-01");
    }
}
