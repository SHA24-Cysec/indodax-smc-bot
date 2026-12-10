use std::path::Path;

use indodax_smc::{Candle, Timeframe};
use rusqlite::{params, Connection, OptionalExtension};
use rust_decimal::Decimal;

use crate::error::StorageError;
use crate::parse_decimal;

const CACHE_SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS candles (
    pair TEXT NOT NULL,
    timeframe TEXT NOT NULL,
    open_time INTEGER NOT NULL,
    open TEXT NOT NULL,
    high TEXT NOT NULL,
    low TEXT NOT NULL,
    close TEXT NOT NULL,
    volume TEXT NOT NULL,
    PRIMARY KEY(pair, timeframe, open_time)
);
CREATE INDEX IF NOT EXISTS idx_candles_pair_tf ON candles(pair, timeframe, open_time);

CREATE TABLE IF NOT EXISTS cache_meta (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
"#;

pub struct MarketCache {
    connection: Connection,
}

impl MarketCache {
    pub fn open(path: &Path) -> Result<Self, StorageError> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let connection = Connection::open(path)?;
        connection.pragma_update(None, "journal_mode", "WAL")?;
        connection.pragma_update(None, "synchronous", "NORMAL")?;
        connection.execute_batch(CACHE_SCHEMA)?;
        Ok(MarketCache { connection })
    }

    pub fn open_in_memory() -> Result<Self, StorageError> {
        let connection = Connection::open_in_memory()?;
        connection.execute_batch(CACHE_SCHEMA)?;
        Ok(MarketCache { connection })
    }

    pub fn upsert(&mut self, pair: &str, timeframe: Timeframe, candle: &Candle) -> Result<(), StorageError> {
        let transaction = self.connection.transaction()?;
        {
            let mut statement = transaction.prepare(
                "INSERT INTO candles (pair, timeframe, open_time, open, high, low, close, volume)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                 ON CONFLICT(pair, timeframe, open_time) DO UPDATE SET open = excluded.open,
                    high = excluded.high, low = excluded.low, close = excluded.close, volume = excluded.volume",
            )?;
            statement.execute(params![
                pair.to_ascii_lowercase(),
                timeframe.api_value(),
                candle.open_time,
                candle.open.normalize().to_string(),
                candle.high.normalize().to_string(),
                candle.low.normalize().to_string(),
                candle.close.normalize().to_string(),
                candle.volume.normalize().to_string(),
            ])?;
        }
        transaction.commit()?;
        Ok(())
    }

    pub fn upsert_many(&mut self, pair: &str, timeframe: Timeframe, candles: &[Candle]) -> Result<usize, StorageError> {
        let transaction = self.connection.transaction()?;
        let mut written = 0_usize;
        {
            let mut statement = transaction.prepare(
                "INSERT INTO candles (pair, timeframe, open_time, open, high, low, close, volume)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                 ON CONFLICT(pair, timeframe, open_time) DO UPDATE SET open = excluded.open,
                    high = excluded.high, low = excluded.low, close = excluded.close, volume = excluded.volume",
            )?;
            for candle in candles {
                statement.execute(params![
                    pair.to_ascii_lowercase(),
                    timeframe.api_value(),
                    candle.open_time,
                    candle.open.normalize().to_string(),
                    candle.high.normalize().to_string(),
                    candle.low.normalize().to_string(),
                    candle.close.normalize().to_string(),
                    candle.volume.normalize().to_string(),
                ])?;
                written += 1;
            }
        }
        transaction.commit()?;
        Ok(written)
    }

    pub fn last_open_time(&self, pair: &str, timeframe: Timeframe) -> Result<Option<i64>, StorageError> {
        let value: Option<i64> = self
            .connection
            .query_row(
                "SELECT MAX(open_time) FROM candles WHERE pair = ?1 AND timeframe = ?2",
                params![pair.to_ascii_lowercase(), timeframe.api_value()],
                |row| row.get(0),
            )
            .optional()?
            .flatten();
        Ok(value)
    }

    pub fn candle_count(&self, pair: &str, timeframe: Timeframe) -> Result<i64, StorageError> {
        let count: i64 = self.connection.query_row(
            "SELECT COUNT(*) FROM candles WHERE pair = ?1 AND timeframe = ?2",
            params![pair.to_ascii_lowercase(), timeframe.api_value()],
            |row| row.get(0),
        )?;
        Ok(count)
    }

    pub fn range(&self, pair: &str, timeframe: Timeframe, from: i64, to: i64) -> Result<Vec<Candle>, StorageError> {
        let mut statement = self.connection.prepare(
            "SELECT open_time, open, high, low, close, volume FROM candles
             WHERE pair = ?1 AND timeframe = ?2 AND open_time >= ?3 AND open_time <= ?4 ORDER BY open_time ASC",
        )?;
        let rows = statement.query_map(params![pair.to_ascii_lowercase(), timeframe.api_value(), from, to], |row| {
            let open_time: i64 = row.get(0)?;
            let open: String = row.get(1)?;
            let high: String = row.get(2)?;
            let low: String = row.get(3)?;
            let close: String = row.get(4)?;
            let volume: String = row.get(5)?;
            Ok(Candle::new(
                open_time,
                parse_decimal(&open),
                parse_decimal(&high),
                parse_decimal(&low),
                parse_decimal(&close),
                parse_decimal(&volume),
            ))
        })?;
        let mut result = Vec::new();
        for row in rows {
            result.push(row?);
        }
        Ok(result)
    }

    pub fn latest(&self, pair: &str, timeframe: Timeframe, limit: usize) -> Result<Vec<Candle>, StorageError> {
        let mut statement = self.connection.prepare(
            "SELECT open_time, open, high, low, close, volume FROM candles
             WHERE pair = ?1 AND timeframe = ?2 ORDER BY open_time DESC LIMIT ?3",
        )?;
        let rows =
            statement.query_map(params![pair.to_ascii_lowercase(), timeframe.api_value(), limit as i64], |row| {
                let open_time: i64 = row.get(0)?;
                let open: String = row.get(1)?;
                let high: String = row.get(2)?;
                let low: String = row.get(3)?;
                let close: String = row.get(4)?;
                let volume: String = row.get(5)?;
                Ok(Candle::new(
                    open_time,
                    parse_decimal(&open),
                    parse_decimal(&high),
                    parse_decimal(&low),
                    parse_decimal(&close),
                    parse_decimal(&volume),
                ))
            })?;
        let mut result = Vec::new();
        for row in rows {
            result.push(row?);
        }
        result.reverse();
        Ok(result)
    }

    pub fn set_meta(&self, key: &str, value: &str) -> Result<(), StorageError> {
        self.connection.execute(
            "INSERT INTO cache_meta (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    pub fn get_meta(&self, key: &str) -> Result<Option<String>, StorageError> {
        let value = self
            .connection
            .query_row("SELECT value FROM cache_meta WHERE key = ?1", params![key], |row| row.get(0))
            .optional()?;
        Ok(value)
    }

    pub fn total_bytes_hint(&self) -> Result<Decimal, StorageError> {
        let count: i64 = self.connection.query_row("SELECT COUNT(*) FROM candles", [], |row| row.get(0))?;
        Ok(Decimal::from(count) * Decimal::from(120))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candle(open_time: i64, close: i64) -> Candle {
        Candle::new(
            open_time,
            Decimal::from(close),
            Decimal::from(close + 1),
            Decimal::from(close - 1),
            Decimal::from(close),
            Decimal::from(10),
        )
    }

    #[test]
    fn upsert_and_range_query_round_trip() {
        let mut cache = MarketCache::open_in_memory().expect("cache");
        cache.upsert("btcidr", Timeframe::M15, &candle(100, 5)).expect("simpan");
        cache.upsert("btcidr", Timeframe::M15, &candle(100, 6)).expect("perbarui");
        cache.upsert("btcidr", Timeframe::M15, &candle(1_000, 7)).expect("simpan");
        let rows = cache.range("BTCIDR", Timeframe::M15, 0, 10_000).expect("rentang");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].close, Decimal::from(6));
        assert_eq!(cache.candle_count("btcidr", Timeframe::M15).expect("hitung"), 2);
        assert_eq!(cache.last_open_time("btcidr", Timeframe::M15).expect("akhir"), Some(1_000));
    }

    #[test]
    fn latest_returns_ascending_order() {
        let mut cache = MarketCache::open_in_memory().expect("cache");
        for index in 0..5 {
            cache.upsert("ethidr", Timeframe::H4, &candle(index * 14_400, index)).expect("simpan");
        }
        let rows = cache.latest("ethidr", Timeframe::H4, 3).expect("terakhir");
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].open_time, 2 * 14_400);
        assert_eq!(rows[2].open_time, 4 * 14_400);
    }

    #[test]
    fn meta_round_trips() {
        let cache = MarketCache::open_in_memory().expect("cache");
        cache.set_meta("last_refresh", "123").expect("meta");
        assert_eq!(cache.get_meta("last_refresh").expect("meta"), Some("123".to_string()));
    }
}
