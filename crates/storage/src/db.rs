use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::{params, Connection, OptionalExtension};

use crate::error::StorageError;
use crate::mode::Mode;
use crate::models::BotStateEntry;

pub const SCHEMA_VERSION: i64 = 1;

const SCHEMA_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS meta (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS schema_version (
    version INTEGER PRIMARY KEY,
    applied_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS positions (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    pair TEXT NOT NULL,
    status TEXT NOT NULL,
    entry_price TEXT NOT NULL,
    quantity TEXT NOT NULL,
    remaining_quantity TEXT NOT NULL,
    stop_price TEXT NOT NULL,
    take_profit TEXT NOT NULL,
    initial_stop TEXT NOT NULL,
    opened_at INTEGER NOT NULL,
    closed_at INTEGER,
    exit_price TEXT,
    realized_pnl_idr TEXT NOT NULL DEFAULT '0',
    fees_idr TEXT NOT NULL DEFAULT '0',
    risk_idr TEXT NOT NULL,
    risk_percent TEXT NOT NULL,
    order_block_key TEXT,
    entry_order_id TEXT,
    exit_order_id TEXT,
    max_price TEXT NOT NULL DEFAULT '0',
    trailing_active INTEGER NOT NULL DEFAULT 0,
    partial_taken INTEGER NOT NULL DEFAULT 0,
    note TEXT
);
CREATE INDEX IF NOT EXISTS idx_positions_pair_status ON positions(pair, status);
CREATE INDEX IF NOT EXISTS idx_positions_opened ON positions(opened_at);

CREATE TABLE IF NOT EXISTS orders (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    pair TEXT NOT NULL,
    client_order_id TEXT NOT NULL UNIQUE,
    exchange_order_id TEXT,
    side TEXT NOT NULL,
    order_type TEXT NOT NULL,
    price TEXT,
    quantity TEXT,
    quote_quantity TEXT,
    status TEXT NOT NULL,
    purpose TEXT NOT NULL,
    position_id INTEGER,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_orders_status ON orders(status);
CREATE INDEX IF NOT EXISTS idx_orders_pair ON orders(pair);

CREATE TABLE IF NOT EXISTS fills (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    pair TEXT NOT NULL,
    order_id TEXT NOT NULL,
    trade_id TEXT,
    price TEXT NOT NULL,
    quantity TEXT NOT NULL,
    quote_quantity TEXT NOT NULL,
    fee_idr TEXT NOT NULL DEFAULT '0',
    fee_asset TEXT,
    is_maker INTEGER NOT NULL DEFAULT 0,
    position_id INTEGER,
    filled_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_fills_pair ON fills(pair, filled_at);

CREATE TABLE IF NOT EXISTS equity_snapshots (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    at INTEGER NOT NULL,
    equity_idr TEXT NOT NULL,
    free_idr TEXT NOT NULL,
    locked_idr TEXT NOT NULL,
    position_value_idr TEXT NOT NULL,
    unrealized_pnl_idr TEXT NOT NULL,
    realized_today_idr TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_equity_at ON equity_snapshots(at);

CREATE TABLE IF NOT EXISTS signals (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    pair TEXT NOT NULL,
    timeframe TEXT NOT NULL,
    kind TEXT NOT NULL,
    direction TEXT NOT NULL,
    level TEXT NOT NULL,
    price TEXT NOT NULL,
    at INTEGER NOT NULL,
    order_block_key TEXT,
    payload TEXT
);
CREATE INDEX IF NOT EXISTS idx_signals_at ON signals(at);

CREATE TABLE IF NOT EXISTS order_blocks (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    pair TEXT NOT NULL,
    bias TEXT NOT NULL,
    internal INTEGER NOT NULL,
    top TEXT NOT NULL,
    bottom TEXT NOT NULL,
    bar_time INTEGER NOT NULL,
    confirmed_time INTEGER NOT NULL,
    active INTEGER NOT NULL,
    mitigated_time INTEGER,
    UNIQUE(pair, bias, internal, bar_time)
);

CREATE TABLE IF NOT EXISTS journal (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    at INTEGER NOT NULL,
    level TEXT NOT NULL,
    category TEXT NOT NULL,
    pair TEXT,
    message TEXT NOT NULL,
    context TEXT
);
CREATE INDEX IF NOT EXISTS idx_journal_at ON journal(at);

CREATE TABLE IF NOT EXISTS fees (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    pair TEXT NOT NULL,
    order_id TEXT NOT NULL,
    trade_id TEXT,
    kind TEXT NOT NULL,
    taker INTEGER NOT NULL,
    amount_idr TEXT NOT NULL,
    at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS daily_pnl (
    date TEXT NOT NULL,
    realized_idr TEXT NOT NULL DEFAULT '0',
    fees_idr TEXT NOT NULL DEFAULT '0',
    trades INTEGER NOT NULL DEFAULT 0,
    equity_start_idr TEXT NOT NULL DEFAULT '0',
    equity_end_idr TEXT NOT NULL DEFAULT '0',
    PRIMARY KEY(date)
);

CREATE TABLE IF NOT EXISTS bot_state (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS backtest_runs (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    created_at INTEGER NOT NULL,
    started_at INTEGER NOT NULL,
    finished_at INTEGER,
    symbols TEXT NOT NULL,
    start_time INTEGER NOT NULL,
    end_time INTEGER NOT NULL,
    initial_equity_idr TEXT NOT NULL,
    final_equity_idr TEXT NOT NULL DEFAULT '0',
    trades INTEGER NOT NULL DEFAULT 0,
    config_snapshot TEXT NOT NULL,
    stats_json TEXT
);

CREATE TABLE IF NOT EXISTS backtest_trades (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    run_id INTEGER NOT NULL,
    pair TEXT NOT NULL,
    entry_time INTEGER NOT NULL,
    exit_time INTEGER NOT NULL,
    entry_price TEXT NOT NULL,
    exit_price TEXT NOT NULL,
    quantity TEXT NOT NULL,
    pnl_idr TEXT NOT NULL,
    r_multiple TEXT NOT NULL,
    fees_idr TEXT NOT NULL,
    exit_reason TEXT NOT NULL,
    FOREIGN KEY(run_id) REFERENCES backtest_runs(id)
);
CREATE INDEX IF NOT EXISTS idx_backtest_trades_run ON backtest_trades(run_id);
"#;

pub struct Database {
    connection: Connection,
    mode: Mode,
    path: PathBuf,
}

impl std::fmt::Debug for Database {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("Database").field("mode", &self.mode).field("path", &self.path).finish()
    }
}

impl Database {
    pub fn open(mode: Mode, path: &Path) -> Result<Self, StorageError> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }
        let connection = Connection::open(path)?;
        connection.pragma_update(None, "journal_mode", "WAL")?;
        connection.pragma_update(None, "synchronous", "NORMAL")?;
        connection.pragma_update(None, "foreign_keys", "ON")?;
        let database = Database { connection, mode, path: path.to_path_buf() };
        database.apply_schema()?;
        database.verify_owner()?;
        Ok(database)
    }

    pub fn open_in_memory(mode: Mode) -> Result<Self, StorageError> {
        let connection = Connection::open_in_memory()?;
        connection.pragma_update(None, "foreign_keys", "ON")?;
        let database = Database { connection, mode, path: PathBuf::from(":memory:") };
        database.apply_schema()?;
        database.verify_owner()?;
        Ok(database)
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn connection(&self) -> &Connection {
        &self.connection
    }

    pub fn connection_mut(&mut self) -> &mut Connection {
        &mut self.connection
    }

    fn apply_schema(&self) -> Result<(), StorageError> {
        self.connection.execute_batch(SCHEMA_SQL)?;
        let version: Option<i64> = self
            .connection
            .query_row("SELECT MAX(version) FROM schema_version", [], |row| row.get(0))
            .optional()?
            .flatten();
        let current = version.unwrap_or(0);
        if current < SCHEMA_VERSION {
            self.connection.execute(
                "INSERT OR REPLACE INTO schema_version (version, applied_at) VALUES (?1, ?2)",
                params![SCHEMA_VERSION, now_ms()],
            )?;
        }
        Ok(())
    }

    fn verify_owner(&self) -> Result<(), StorageError> {
        let owner: Option<String> = self
            .connection
            .query_row("SELECT value FROM meta WHERE key = 'owner_mode'", [], |row| row.get(0))
            .optional()?;
        match owner {
            Some(value) if value == self.mode.as_str() => Ok(()),
            Some(value) => Err(StorageError::ModeMismatch { owner: value, requested: self.mode.as_str().to_string() }),
            None => {
                let has_positions: i64 =
                    self.connection.query_row("SELECT COUNT(*) FROM positions", [], |row| row.get(0))?;
                if has_positions > 0 {
                    return Err(StorageError::MissingMode);
                }
                self.set_meta("owner_mode", self.mode.as_str())?;
                self.set_meta("created_at", &now_ms().to_string())?;
                Ok(())
            }
        }
    }

    pub fn set_meta(&self, key: &str, value: &str) -> Result<(), StorageError> {
        self.connection.execute(
            "INSERT INTO meta (key, value, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
            params![key, value, now_ms()],
        )?;
        Ok(())
    }

    pub fn get_meta(&self, key: &str) -> Result<Option<String>, StorageError> {
        let value = self
            .connection
            .query_row("SELECT value FROM meta WHERE key = ?1", params![key], |row| row.get(0))
            .optional()?;
        Ok(value)
    }

    pub fn set_state(&self, key: &str, value: &str) -> Result<(), StorageError> {
        self.connection.execute(
            "INSERT INTO bot_state (key, value, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
            params![key, value, now_ms()],
        )?;
        Ok(())
    }

    pub fn get_state(&self, key: &str) -> Result<Option<String>, StorageError> {
        let value = self
            .connection
            .query_row("SELECT value FROM bot_state WHERE key = ?1", params![key], |row| row.get(0))
            .optional()?;
        Ok(value)
    }

    pub fn get_state_entry(&self, key: &str) -> Result<Option<BotStateEntry>, StorageError> {
        let entry = self
            .connection
            .query_row("SELECT key, value, updated_at FROM bot_state WHERE key = ?1", params![key], |row| {
                Ok(BotStateEntry { key: row.get(0)?, value: row.get(1)?, updated_at: row.get(2)? })
            })
            .optional()?;
        Ok(entry)
    }

    pub fn schema_version(&self) -> Result<i64, StorageError> {
        let version: Option<i64> = self
            .connection
            .query_row("SELECT MAX(version) FROM schema_version", [], |row| row.get(0))
            .optional()?
            .flatten();
        Ok(version.unwrap_or(0))
    }

    pub fn checkpoint(&self) -> Result<(), StorageError> {
        self.connection.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
        Ok(())
    }
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile_shim::TempDir;

    mod tempfile_shim {
        use std::path::{Path, PathBuf};
        use std::time::{SystemTime, UNIX_EPOCH};

        pub struct TempDir {
            path: PathBuf,
        }

        impl TempDir {
            pub fn new(prefix: &str) -> Self {
                let unique = SystemTime::now().duration_since(UNIX_EPOCH).map(|value| value.as_nanos()).unwrap_or(0);
                let path = std::env::temp_dir().join(format!("{prefix}-{unique}"));
                std::fs::create_dir_all(&path).expect("direktori sementara");
                TempDir { path }
            }

            pub fn path(&self) -> &Path {
                &self.path
            }
        }

        impl Drop for TempDir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.path);
            }
        }
    }

    #[test]
    fn fresh_database_records_owner_mode() {
        let database = Database::open_in_memory(Mode::Paper).expect("basis data");
        assert_eq!(database.get_meta("owner_mode").expect("meta"), Some("paper".to_string()));
        assert_eq!(database.schema_version().expect("versi"), SCHEMA_VERSION);
        assert_eq!(database.mode(), Mode::Paper);
    }

    #[test]
    fn mode_mismatch_is_rejected() {
        let directory = TempDir::new("mode-uji");
        let path = directory.path().join("live.db");
        {
            let database = Database::open(Mode::Live, &path).expect("basis data");
            database.set_state("kunci", "nilai").expect("state");
        }
        let error = Database::open(Mode::Paper, &path).expect_err("harus menolak");
        assert!(matches!(error, StorageError::ModeMismatch { .. }));
    }

    #[test]
    fn state_round_trips() {
        let database = Database::open_in_memory(Mode::Paper).expect("basis data");
        database.set_state("risk_percent", "1.5").expect("tulis");
        assert_eq!(database.get_state("risk_percent").expect("baca"), Some("1.5".to_string()));
        let entry = database.get_state_entry("risk_percent").expect("entry").expect("ada");
        assert!(entry.updated_at > 0);
    }
}
