use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::Duration;

use indodax_api::{AccountInfo, MarketEvent, PrivateEvent};
use indodax_risk::{Instrument, OpenRisk, PortfolioState, RiskConfig, RiskGuard, SizingInput};
use indodax_smc::{Bias, Candle, Timeframe};
use indodax_storage::{Database, EquitySnapshot, FeeRecord, Mode, NewFill, NewOrder, NewPosition, SignalRecord};
use indodax_strategy::{EntryIntent, SmcStrategy, StrategyStatus};
use rust_decimal::Decimal;
use tokio::sync::{mpsc, RwLock};

use crate::broker::{Broker, FillEvent};
use crate::config::EngineConfig;
use crate::error::EngineError;
use crate::market::MarketData;
use crate::monitor::{self, ExitAction, MonitorConfig};
use crate::state::{
    AccountView, EngineCommand, EngineEvent, JournalView, OrderView, PositionView, ScannerRow, SharedState, SystemView,
    TradeView,
};
use crate::stats::{self, CompletedTrade, PerformanceStats};

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_millis() as i64)
        .unwrap_or(0)
}

pub struct PairContext {
    pub pair: String,
    pub symbol: String,
    pub strategy: SmcStrategy,
    pub cursor: Option<i64>,
    pub last_bias: Option<Bias>,
    pub rank: usize,
    pub volume_idr: Decimal,
    pub last_error: Option<String>,
}

pub struct PositionState {
    pub db_id: i64,
    pub pair: String,
    pub quantity: Decimal,
    pub entry_price: Decimal,
    pub stop_price: Decimal,
    pub take_profit: Decimal,
    pub initial_stop: Decimal,
    pub initial_risk_per_unit: Decimal,
    pub max_price: Decimal,
    pub trailing_active: bool,
    pub partial_taken: bool,
    pub opened_at: i64,
    pub fees_idr: Decimal,
    pub realized_idr: Decimal,
    pub order_block_key: Option<String>,
    pub atr: Option<Decimal>,
}

impl PositionState {
    pub fn monitored(&self) -> monitor::MonitoredPosition {
        monitor::MonitoredPosition {
            entry_price: self.entry_price,
            quantity: self.quantity,
            stop_price: self.stop_price,
            take_profit: self.take_profit,
            initial_risk_per_unit: self.initial_risk_per_unit,
            max_price: self.max_price,
            trailing_active: self.trailing_active,
            partial_taken: self.partial_taken,
        }
    }
}

#[derive(Debug, Clone)]
pub struct PendingEntry {
    pub pair: String,
    pub client_order_id: String,
    pub price: Decimal,
    pub quantity: Decimal,
    pub stop_price: Decimal,
    pub take_profit: Decimal,
    pub risk_idr: Decimal,
    pub risk_percent: Decimal,
    pub order_block_key: Option<String>,
    pub created_at: i64,
}

#[derive(Debug, Clone)]
pub struct PendingExit {
    pub pair: String,
    pub reason: String,
    pub quantity: Decimal,
    pub partial: bool,
}

enum Wake {
    Tick,
    Command(Option<EngineCommand>),
    Market(Option<MarketEvent>),
    Private(Option<PrivateEvent>),
}

async fn next_optional<T>(receiver: &mut Option<mpsc::Receiver<T>>) -> Option<T> {
    match receiver {
        Some(inner) => inner.recv().await,
        None => std::future::pending::<Option<T>>().await,
    }
}

pub struct EngineDependencies {
    pub config: EngineConfig,
    pub database: Database,
    pub market: MarketData,
    pub broker: Broker,
    pub shared: Arc<RwLock<SharedState>>,
    pub commands: mpsc::Receiver<EngineCommand>,
    pub market_events: Option<mpsc::Receiver<MarketEvent>>,
    pub private_events: Option<mpsc::Receiver<PrivateEvent>>,
    pub events: Option<mpsc::Sender<EngineEvent>>,
    pub api_key_hint: String,
}

pub struct TradingEngine {
    config: EngineConfig,
    database: Database,
    market: MarketData,
    broker: Broker,
    contexts: HashMap<String, PairContext>,
    positions: HashMap<String, PositionState>,
    pending_entries: HashMap<String, PendingEntry>,
    pending_exits: HashMap<String, PendingExit>,
    risk: RiskConfig,
    guard: RiskGuard,
    portfolio: PortfolioState,
    completed: Vec<CompletedTrade>,
    equity_curve: Vec<(i64, Decimal)>,
    drawdown_curve: Vec<(i64, Decimal)>,
    shared: Arc<RwLock<SharedState>>,
    commands: mpsc::Receiver<EngineCommand>,
    market_events: Option<mpsc::Receiver<MarketEvent>>,
    private_events: Option<mpsc::Receiver<PrivateEvent>>,
    events: Option<mpsc::Sender<EngineEvent>>,
    api_key_hint: String,
    account: Option<AccountInfo>,
    sequence: u64,
    started_at: i64,
    last_scan_at: i64,
    last_snapshot_at: i64,
    last_stats_at: i64,
    last_account_at: i64,
    market_stream_status: String,
    private_stream_status: String,
    warnings: Vec<String>,
    last_error: Option<String>,
    shutting_down: bool,
    journals: Vec<JournalView>,
    trades: Vec<TradeView>,
    stats: PerformanceStats,
    per_pair: BTreeMap<String, PerformanceStats>,
    monthly: BTreeMap<String, Decimal>,
    total_fees: Decimal,
}

impl TradingEngine {
    pub fn new(dependencies: EngineDependencies) -> Self {
        let config = dependencies.config;
        let risk = config.risk.clone();
        TradingEngine {
            config,
            database: dependencies.database,
            market: dependencies.market,
            broker: dependencies.broker,
            contexts: HashMap::new(),
            positions: HashMap::new(),
            pending_entries: HashMap::new(),
            pending_exits: HashMap::new(),
            risk,
            guard: RiskGuard::default(),
            portfolio: PortfolioState::default(),
            completed: Vec::new(),
            equity_curve: Vec::new(),
            drawdown_curve: Vec::new(),
            shared: dependencies.shared,
            commands: dependencies.commands,
            market_events: dependencies.market_events,
            private_events: dependencies.private_events,
            events: dependencies.events,
            api_key_hint: dependencies.api_key_hint,
            account: None,
            sequence: 0,
            started_at: now_ms(),
            last_scan_at: 0,
            last_snapshot_at: 0,
            last_stats_at: 0,
            last_account_at: 0,
            market_stream_status: "belum terhubung".to_string(),
            private_stream_status: "belum terhubung".to_string(),
            warnings: Vec::new(),
            last_error: None,
            shutting_down: false,
            journals: Vec::new(),
            trades: Vec::new(),
            stats: PerformanceStats::default(),
            per_pair: BTreeMap::new(),
            monthly: BTreeMap::new(),
            total_fees: Decimal::ZERO,
        }
    }

    pub async fn bootstrap(&mut self) -> Result<(), EngineError> {
        self.journal("INFO", "SISTEM", None, "memuat metadata pair dari bursa", None);
        let pair_count = self.market.load_pairs().await?;
        self.journal("INFO", "SISTEM", None, &format!("{pair_count} pair dimuat"), None);
        self.refresh_market_summaries().await?;
        self.database.set_state("mode", self.config.mode.as_str())?;
        self.database.set_state("risk_percent", &self.risk.risk_percent.to_string())?;
        self.load_positions_from_database()?;
        self.update_portfolio();
        let ranked = self.ranked_pairs();
        for (index, (pair, volume)) in ranked.iter().enumerate() {
            self.ensure_context(pair, index + 1, *volume)?;
        }
        for pair in self.positions.keys().cloned().collect::<Vec<_>>() {
            if !self.contexts.contains_key(&pair) {
                let volume = self.market.volume(&pair);
                self.ensure_context(&pair, 0, volume)?;
            }
        }
        self.warm_up().await?;
        if self.config.mode.is_live() {
            self.reconcile_live().await?;
        }
        self.refresh_statistics()?;
        self.publish_state().await?;
        self.notify(EngineEvent::Started { mode: self.config.mode });
        Ok(())
    }

    fn journal(&mut self, level: &str, category: &str, pair: Option<&str>, message: &str, context: Option<&str>) {
        if let Err(error) = self.database.insert_journal(level, category, pair, message, context) {
            self.warnings.push(format!("jurnal gagal ditulis: {error}"));
        }
        self.journals.push(JournalView {
            at: now_ms(),
            level: level.to_string(),
            category: category.to_string(),
            pair: pair.map(str::to_string),
            message: message.to_string(),
        });
        if self.journals.len() > 400 {
            let excess = self.journals.len() - 400;
            self.journals.drain(0..excess);
        }
        match level {
            "ERROR" => tracing::error!(kategori = category, "{}", message),
            "WARN" => tracing::warn!(kategori = category, "{}", message),
            _ => tracing::info!(kategori = category, "{}", message),
        }
    }

    fn notify(&self, event: EngineEvent) {
        if let Some(sender) = &self.events {
            let _ = sender.try_send(event);
        }
    }

    async fn refresh_market_summaries(&mut self) -> Result<(), EngineError> {
        match self.market.refresh_summaries().await {
            Ok(count) => {
                self.last_scan_at = now_ms();
                if count == 0 {
                    self.warnings.push("ringkasan pasar kosong, pemindai menunggu data".to_string());
                }
                Ok(())
            }
            Err(error) => {
                self.last_error = Some(format!("ringkasan pasar gagal: {error}"));
                self.warnings.push(format!("ringkasan pasar gagal: {error}"));
                Ok(())
            }
        }
    }

    fn ranked_pairs(&self) -> Vec<(String, Decimal)> {
        let mut ranked = self.market.ranked_idr_pairs(&self.config);
        if ranked.len() > self.config.scanner.max_pairs {
            ranked.truncate(self.config.scanner.max_pairs);
        }
        if self.config.scanner.watch_open_positions {
            for pair in self.positions.keys() {
                if !ranked.iter().any(|(value, _)| value == pair) {
                    ranked.push((pair.clone(), self.market.volume(pair)));
                }
            }
        }
        ranked
    }

    fn ensure_context(&mut self, pair: &str, rank: usize, volume: Decimal) -> Result<(), EngineError> {
        if let Some(context) = self.contexts.get_mut(pair) {
            context.rank = rank;
            context.volume_idr = volume;
            return Ok(());
        }
        let strategy = SmcStrategy::new(self.config.strategy.clone()).map_err(EngineError::Strategy)?;
        let symbol =
            self.market.pair(pair).map(|meta| meta.symbol.clone()).unwrap_or_else(|| pair.to_ascii_uppercase());
        self.contexts.insert(
            pair.to_string(),
            PairContext {
                pair: pair.to_string(),
                symbol,
                strategy,
                cursor: None,
                last_bias: None,
                rank,
                volume_idr: volume,
                last_error: None,
            },
        );
        Ok(())
    }

    fn load_positions_from_database(&mut self) -> Result<(), EngineError> {
        let open = self.database.open_positions()?;
        for record in &open {
            self.journal(
                "INFO",
                "POSISI",
                Some(&record.pair),
                &format!("memulihkan posisi terbuka, sisa kuantitas {}", record.remaining_quantity.normalize()),
                None,
            );
            self.positions.insert(
                record.pair.clone(),
                PositionState {
                    db_id: record.id,
                    pair: record.pair.clone(),
                    quantity: record.remaining_quantity,
                    entry_price: record.entry_price,
                    stop_price: record.stop_price,
                    take_profit: record.take_profit,
                    initial_stop: record.initial_stop,
                    initial_risk_per_unit: (record.entry_price - record.initial_stop).max(Decimal::ZERO),
                    max_price: record.max_price.max(record.entry_price),
                    trailing_active: record.trailing_active,
                    partial_taken: record.partial_taken,
                    opened_at: record.opened_at,
                    fees_idr: record.fees_idr,
                    realized_idr: record.realized_pnl_idr,
                    order_block_key: record.order_block_key.clone(),
                    atr: None,
                },
            );
        }
        let closed = self.database.closed_positions()?;
        for record in closed.iter().rev().take(500).rev() {
            let entry = record.entry_price;
            let initial_stop = record.initial_stop;
            let exit_price = record.exit_price.unwrap_or(entry);
            self.completed.push(CompletedTrade {
                pair: record.pair.clone(),
                pnl_idr: record.realized_pnl_idr,
                r_multiple: if entry > initial_stop {
                    (exit_price - entry) / (entry - initial_stop)
                } else {
                    Decimal::ZERO
                },
                fees_idr: record.fees_idr,
                closed_at: record.closed_at.unwrap_or(record.opened_at),
                exit_reason: record.note.clone().unwrap_or_else(|| "TIDAK DIKETAHUI".to_string()),
            });
        }
        self.equity_curve = self
            .database
            .equity_series(0)
            .map(|rows| rows.into_iter().map(|row| (row.at, row.equity_idr)).collect())
            .unwrap_or_default();
        self.drawdown_curve = stats::compute_drawdown_series(&self.equity_curve);
        self.total_fees = self.database.total_fees().unwrap_or(Decimal::ZERO);
        Ok(())
    }

    async fn warm_up(&mut self) -> Result<(), EngineError> {
        let now_seconds = now_ms() / 1000;
        let pairs: Vec<String> = self.contexts.keys().cloned().collect();
        for pair in pairs {
            if let Err(error) = self.warm_pair(&pair, now_seconds).await {
                self.warnings.push(format!("pemanasan {pair} gagal: {error}"));
                if let Some(context) = self.contexts.get_mut(&pair) {
                    context.last_error = Some(error.to_string());
                }
            }
        }
        Ok(())
    }

    async fn warm_pair(&mut self, pair: &str, now_seconds: i64) -> Result<(), EngineError> {
        let timeframe = self.config.strategy.timeframe;
        let candles =
            self.market.ensure_candles(pair, timeframe, self.config.execution.candle_lookback, now_seconds).await?;
        let mut blocks = Vec::new();
        let mut mitigations = Vec::new();
        let mut count = 0;
        {
            let Some(context) = self.contexts.get_mut(pair) else {
                return Ok(());
            };
            for candle in &candles {
                if let Ok(update) = context.strategy.on_entry_candle(*candle) {
                    for block in &update.events.new_swing_order_blocks {
                        blocks.push(block.clone());
                    }
                    for block in &update.events.new_internal_order_blocks {
                        blocks.push(block.clone());
                    }
                    for mitigated in &update.events.mitigated_swing_order_blocks {
                        mitigations.push((mitigated.order_block.clone(), mitigated.time));
                    }
                    for mitigated in &update.events.mitigated_internal_order_blocks {
                        mitigations.push((mitigated.order_block.clone(), mitigated.time));
                    }
                    context.last_bias = Some(update.bias);
                }
                context.cursor = Some(candle.open_time);
                count += 1;
            }
        }
        for block in blocks {
            self.database.upsert_order_block(pair, &block)?;
        }
        for (block, time) in mitigations {
            self.database.mitigate_order_block(pair, &block, time)?;
        }
        self.journal("INFO", "PEMANASAN", Some(pair), &format!("{count} candle {} diproses", timeframe.label()), None);
        Ok(())
    }

    async fn reconcile_live(&mut self) -> Result<(), EngineError> {
        if !self.broker.is_live() {
            return Ok(());
        }
        let mut orphan: Vec<(String, String)> = Vec::new();
        let mut account_result: Option<Result<AccountInfo, String>> = None;
        if let Broker::Live(live) = &self.broker {
            match live.client().open_orders(None).await {
                Ok(orders) => {
                    let stored: Vec<String> =
                        self.database.open_orders()?.into_iter().map(|order| order.client_order_id).collect();
                    for order in orders {
                        let known = order
                            .client_order_id
                            .as_ref()
                            .map(|value| stored.iter().any(|key| key == value))
                            .unwrap_or(false);
                        if let (false, Some(client_id)) = (known, order.client_order_id.clone()) {
                            orphan.push((order.symbol.clone(), client_id));
                        }
                    }
                }
                Err(error) => self.warnings.push(format!("gagal membaca order terbuka: {error}")),
            }
            account_result = Some(live.client().account(true).await.map_err(|error| error.to_string()));
        }
        let mut cancelled = 0_usize;
        for (symbol, client_order_id) in orphan {
            let outcome = if let Broker::Live(live) = &self.broker {
                live.cancel(&symbol, &client_order_id).await
            } else {
                Ok(())
            };
            match outcome {
                Ok(()) => cancelled += 1,
                Err(error) => self.warnings.push(format!("gagal membatalkan order asing: {error}")),
            }
        }
        if cancelled > 0 {
            self.journal("WARN", "REKONSILIASI", None, &format!("{cancelled} order asing dibatalkan"), None);
        }
        match account_result {
            Some(Ok(account)) => {
                self.journal(
                    "INFO",
                    "REKONSILIASI",
                    None,
                    &format!(
                        "saldo IDR bebas {}, terkunci {}",
                        account.free("idr").normalize(),
                        account.locked("idr").normalize()
                    ),
                    None,
                );
                self.account = Some(account);
                self.last_account_at = now_ms();
            }
            Some(Err(error)) => self.warnings.push(format!("gagal membaca akun: {error}")),
            None => {}
        }
        Ok(())
    }

    pub async fn run(&mut self) -> Result<(), EngineError> {
        let mut ticker = tokio::time::interval(Duration::from_millis(self.config.execution.tick_interval_ms));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            let wake = {
                tokio::select! {
                    _ = ticker.tick() => Wake::Tick,
                    command = self.commands.recv() => Wake::Command(command),
                    event = next_optional(&mut self.market_events) => Wake::Market(event),
                    event = next_optional(&mut self.private_events) => Wake::Private(event),
                }
            };
            match wake {
                Wake::Tick => {
                    if let Err(error) = self.on_tick().await {
                        self.last_error = Some(error.to_string());
                        self.journal("ERROR", "SISTEM", None, &format!("kesalahan siklus: {error}"), None);
                    }
                }
                Wake::Command(Some(EngineCommand::Shutdown)) | Wake::Command(None) => {
                    self.shutting_down = true;
                }
                Wake::Command(Some(command)) => self.on_command(command).await?,
                Wake::Market(Some(event)) => self.on_market_event(event),
                Wake::Market(None) => self.market_events = None,
                Wake::Private(Some(event)) => self.on_private_event(event)?,
                Wake::Private(None) => self.private_events = None,
            }
            if self.shutting_down {
                self.shutdown().await?;
                return Ok(());
            }
        }
    }

    async fn shutdown(&mut self) -> Result<(), EngineError> {
        self.journal("INFO", "SISTEM", None, "menghentikan bot dan menyimpan status terakhir", None);
        self.database.set_state("last_shutdown_ms", &now_ms().to_string())?;
        self.database.set_state("risk_percent", &self.risk.risk_percent.to_string())?;
        self.write_snapshot()?;
        self.publish_state().await?;
        self.database.checkpoint()?;
        self.notify(EngineEvent::Stopped);
        Ok(())
    }

    async fn on_command(&mut self, command: EngineCommand) -> Result<(), EngineError> {
        match command {
            EngineCommand::SetGlobalRisk(value) => match self.risk.set_global_risk(value) {
                Ok(()) => {
                    self.database.set_state("risk_percent", &value.to_string())?;
                    self.journal("INFO", "RISIKO", None, &format!("risiko global diubah menjadi {value}%"), None);
                }
                Err(error) => self.warnings.push(error.to_string()),
            },
            EngineCommand::SetCoinRisk { pair, risk_percent } => match self.risk.set_coin_risk(&pair, risk_percent) {
                Ok(()) => {
                    self.database.set_state(&format!("risk_percent_{pair}"), &risk_percent.to_string())?;
                    self.journal(
                        "INFO",
                        "RISIKO",
                        Some(&pair),
                        &format!("risiko pair diubah menjadi {risk_percent}%"),
                        None,
                    );
                }
                Err(error) => self.warnings.push(error.to_string()),
            },
            EngineCommand::TogglePause => {
                let paused = self.guard.toggle_pause();
                self.database.set_state("paused", if paused { "1" } else { "0" })?;
                self.journal("WARN", "KENDALI", None, if paused { "bot dijeda" } else { "bot dilanjutkan" }, None);
            }
            EngineCommand::EngageKillSwitch => {
                self.guard.engage_kill_switch();
                self.database.set_state("kill_switch", "1")?;
                self.journal("WARN", "KENDALI", None, "kill switch aktif, seluruh order terbuka dibatalkan", None);
                self.cancel_all_pending().await?;
            }
            EngineCommand::ReleaseKillSwitch => {
                self.guard.release_kill_switch();
                self.database.set_state("kill_switch", "0")?;
                self.journal("WARN", "KENDALI", None, "kill switch dilepas", None);
            }
            EngineCommand::RefreshNow => {
                self.last_scan_at = 0;
                self.last_error = None;
            }
            EngineCommand::Shutdown => self.shutting_down = true,
        }
        self.publish_state().await?;
        Ok(())
    }

    async fn cancel_all_pending(&mut self) -> Result<(), EngineError> {
        let pending: Vec<(String, String)> =
            self.pending_entries.values().map(|entry| (entry.pair.clone(), entry.client_order_id.clone())).collect();
        for (pair, client_order_id) in pending {
            match self.broker.cancel(&pair, &client_order_id).await {
                Ok(()) => {
                    self.database.update_order_status(&client_order_id, "CANCELLED", None)?;
                    self.pending_entries.remove(&client_order_id);
                }
                Err(error) => self.warnings.push(format!("gagal membatalkan {client_order_id}: {error}")),
            }
        }
        Ok(())
    }

    fn on_market_event(&mut self, event: MarketEvent) {
        match &event {
            MarketEvent::Connected { url } => self.market_stream_status = format!("terhubung ke {url}"),
            MarketEvent::Authenticated => self.market_stream_status = "terautentikasi".to_string(),
            MarketEvent::Disconnected { reason, .. } => self.market_stream_status = format!("terputus: {reason}"),
            MarketEvent::Failure(message) => {
                self.market_stream_status = format!("gangguan: {message}");
                self.warnings.push(message.clone());
            }
            _ => {}
        }
        self.market.apply_market_event(&event);
    }

    fn on_private_event(&mut self, event: PrivateEvent) -> Result<(), EngineError> {
        match event {
            PrivateEvent::Connected => self.private_stream_status = "terhubung".to_string(),
            PrivateEvent::Authenticated => self.private_stream_status = "terautentikasi".to_string(),
            PrivateEvent::Subscribed { channel } => self.private_stream_status = format!("kanal {channel}"),
            PrivateEvent::Disconnected { reason } => self.private_stream_status = format!("terputus: {reason}"),
            PrivateEvent::Failure(message) => {
                self.private_stream_status = format!("gangguan: {message}");
                self.warnings.push(message);
            }
            PrivateEvent::OrderUpdate(update) => {
                let payload = update.order;
                let Some(client_order_id) = payload.client_order_id.clone() else {
                    return Ok(());
                };
                let status = payload.status.to_ascii_uppercase();
                if matches!(status.as_str(), "CANCELLED" | "REJECTED" | "EXPIRED") {
                    return self.handle_order_cancelled(&client_order_id, &status);
                }
                let tracked = self.pending_entries.contains_key(&client_order_id)
                    || self.pending_exits.contains_key(&client_order_id);
                if !tracked {
                    return Ok(());
                }
                let executed = payload.executed_qty.unwrap_or(Decimal::ZERO);
                let original = payload.orig_qty.unwrap_or(Decimal::ZERO);
                let filled = executed > Decimal::ZERO && (original <= Decimal::ZERO || executed >= original);
                if !filled {
                    self.database.update_order_status(&client_order_id, &payload.status, Some(&payload.order_id))?;
                    return Ok(());
                }
                let price = payload.price.unwrap_or(Decimal::ZERO);
                let fee = payload
                    .fill_information
                    .as_ref()
                    .map(|information| information.total_cost())
                    .unwrap_or(Decimal::ZERO);
                let is_maker = payload.fill_information.as_ref().map(|value| value.is_maker()).unwrap_or(false);
                let purpose = self.purpose_of(&client_order_id);
                let fill = FillEvent {
                    pair: payload.symbol.to_ascii_lowercase(),
                    client_order_id,
                    exchange_order_id: Some(payload.order_id.clone()),
                    price,
                    quantity: executed,
                    quote_quantity: price * executed,
                    fee_idr: fee,
                    is_maker,
                    at: payload.transaction_time.unwrap_or_else(now_ms),
                    purpose,
                };
                self.handle_fill(fill)?;
            }
        }
        Ok(())
    }

    fn purpose_of(&self, client_order_id: &str) -> String {
        if self.pending_entries.contains_key(client_order_id) {
            "ENTRY".to_string()
        } else if let Some(exit) = self.pending_exits.get(client_order_id) {
            exit.reason.clone()
        } else {
            "UNKNOWN".to_string()
        }
    }

    fn handle_order_cancelled(&mut self, client_order_id: &str, status: &str) -> Result<(), EngineError> {
        self.database.update_order_status(client_order_id, status, None)?;
        if let Some(entry) = self.pending_entries.remove(client_order_id) {
            self.journal("WARN", "ORDER", Some(&entry.pair), &format!("order beli dibatalkan bursa ({status})"), None);
        }
        self.pending_exits.remove(client_order_id);
        Ok(())
    }

    async fn on_tick(&mut self) -> Result<(), EngineError> {
        let now = now_ms();
        if self.config.scanner.enabled && now - self.last_scan_at >= self.config.scanner.summary_fallback_ms as i64 {
            self.refresh_market_summaries().await?;
            self.refresh_rankings()?;
        }
        self.update_portfolio();
        self.settle_paper_fills()?;
        for pair in self.priority_pairs() {
            if let Err(error) = self.process_pair(&pair).await {
                if let Some(context) = self.contexts.get_mut(&pair) {
                    context.last_error = Some(error.to_string());
                }
                self.last_error = Some(format!("{pair}: {error}"));
            }

            if self.guard.kill_switch {
                break;
            }
        }
        self.expire_pending_entries().await?;
        if self.config.mode.is_live() && now - self.last_account_at >= 30_000 {
            self.refresh_account().await?;
        }
        if now - self.last_snapshot_at >= self.config.execution.snapshot_interval_ms as i64 {
            self.write_snapshot()?;
            self.last_snapshot_at = now;
        }
        if now - self.last_stats_at >= 15_000 {
            self.refresh_statistics()?;
            self.last_stats_at = now;
        }
        self.publish_state().await?;
        Ok(())
    }

    fn refresh_rankings(&mut self) -> Result<(), EngineError> {
        let ranked = self.ranked_pairs();
        for (index, (pair, volume)) in ranked.iter().enumerate() {
            self.ensure_context(pair, index + 1, *volume)?;
        }
        let mut stale: Vec<String> = self
            .contexts
            .keys()
            .filter(|pair| !ranked.iter().any(|(value, _)| value == *pair))
            .filter(|pair| !self.positions.contains_key(*pair))
            .filter(|pair| !self.pending_entries.values().any(|entry| entry.pair == **pair))
            .cloned()
            .collect();
        stale.sort();
        for pair in stale {
            self.contexts.remove(&pair);
        }
        Ok(())
    }

    fn priority_pairs(&self) -> Vec<String> {
        let mut entries: Vec<(u8, usize, String)> = self
            .contexts
            .values()
            .map(|context| {
                let score = if self.positions.contains_key(&context.pair) {
                    0_u8
                } else if context.strategy.active_setup().is_some() {
                    1
                } else {
                    2
                };
                (score, context.rank, context.pair.clone())
            })
            .collect();
        entries.sort();
        entries.into_iter().map(|(_, _, pair)| pair).collect()
    }

    fn settle_paper_fills(&mut self) -> Result<(), EngineError> {
        let mut fills = Vec::new();
        if let Some(paper) = self.broker.paper_mut() {
            let pairs: Vec<String> = self.pending_entries.values().map(|entry| entry.pair.clone()).collect();
            for pair in pairs {
                if let Some(price) = self.market.price(&pair) {
                    fills.extend(paper.on_price(&pair, price, now_ms()));
                }
            }
        }
        for fill in fills {
            self.handle_fill(fill)?;
        }
        Ok(())
    }

    fn handle_fill(&mut self, fill: FillEvent) -> Result<(), EngineError> {
        let position_id = self.positions.get(&fill.pair).map(|position| position.db_id);
        self.database.update_order_status(&fill.client_order_id, "FILLED", fill.exchange_order_id.as_deref())?;
        self.database.insert_fill(&NewFill {
            pair: fill.pair.clone(),
            order_id: fill.exchange_order_id.clone().unwrap_or_else(|| fill.client_order_id.clone()),
            trade_id: None,
            price: fill.price,
            quantity: fill.quantity,
            quote_quantity: fill.quote_quantity,
            fee_idr: fill.fee_idr,
            fee_asset: Some("IDR".to_string()),
            is_maker: fill.is_maker,
            position_id,
            filled_at: fill.at,
        })?;
        self.database.insert_fee(&FeeRecord {
            id: 0,
            pair: fill.pair.clone(),
            order_id: fill.client_order_id.clone(),
            trade_id: None,
            kind: if fill.is_maker { "MAKER".to_string() } else { "TAKER".to_string() },
            taker: !fill.is_maker,
            amount_idr: fill.fee_idr,
            at: fill.at,
        })?;
        self.total_fees += fill.fee_idr;
        self.trades.push(TradeView {
            pair: fill.pair.clone(),
            price: fill.price,
            quantity: fill.quantity,
            quote_quantity: fill.quote_quantity,
            fee_idr: fill.fee_idr,
            is_maker: fill.is_maker,
            at: fill.at,
            reason: fill.purpose.clone(),
        });
        if self.trades.len() > 200 {
            let excess = self.trades.len() - 200;
            self.trades.drain(0..excess);
        }
        if fill.is_entry() {
            self.open_position_from_fill(fill)
        } else {
            self.close_position_from_fill(fill)
        }
    }

    fn open_position_from_fill(&mut self, fill: FillEvent) -> Result<(), EngineError> {
        let Some(pending) = self.pending_entries.remove(&fill.client_order_id) else {
            self.journal("WARN", "ORDER", Some(&fill.pair), "pengisian tidak dikenal diabaikan", None);
            return Ok(());
        };
        let db_id = self.database.insert_position(&NewPosition {
            pair: fill.pair.clone(),
            entry_price: fill.price,
            quantity: fill.quantity,
            stop_price: pending.stop_price,
            take_profit: pending.take_profit,
            risk_idr: pending.risk_idr,
            risk_percent: pending.risk_percent,
            order_block_key: pending.order_block_key.clone(),
            entry_order_id: Some(fill.client_order_id.clone()),
            opened_at: fill.at,
        })?;
        self.positions.insert(
            fill.pair.clone(),
            PositionState {
                db_id,
                pair: fill.pair.clone(),
                quantity: fill.quantity,
                entry_price: fill.price,
                stop_price: pending.stop_price,
                take_profit: pending.take_profit,
                initial_stop: pending.stop_price,
                initial_risk_per_unit: (fill.price - pending.stop_price).max(Decimal::ZERO),
                max_price: fill.price,
                trailing_active: false,
                partial_taken: false,
                opened_at: fill.at,
                fees_idr: fill.fee_idr,
                realized_idr: Decimal::ZERO,
                order_block_key: pending.order_block_key.clone(),
                atr: None,
            },
        );
        self.journal(
            "INFO",
            "POSISI",
            Some(&fill.pair),
            &format!(
                "posisi dibuka {} pada {}, SL {}, TP {}",
                fill.quantity.normalize(),
                fill.price.normalize(),
                pending.stop_price.normalize(),
                pending.take_profit.normalize()
            ),
            None,
        );
        self.update_portfolio();
        self.notify(EngineEvent::PositionOpened {
            pair: fill.pair.clone(),
            quantity: fill.quantity,
            entry_price: fill.price,
        });
        Ok(())
    }

    fn close_position_from_fill(&mut self, fill: FillEvent) -> Result<(), EngineError> {
        let Some(exit) = self.pending_exits.remove(&fill.client_order_id) else {
            self.journal("WARN", "ORDER", Some(&fill.pair), "pengisian keluar tidak dikenal", None);
            return Ok(());
        };
        let Some(position) = self.positions.get_mut(&fill.pair) else {
            return Ok(());
        };
        let total_fees = position.fees_idr + fill.fee_idr;
        let pnl = (fill.price - position.entry_price) * fill.quantity - total_fees;
        let r_multiple = monitor::r_multiple(&position.monitored(), fill.price);
        let entry_price = position.entry_price;
        let initial_stop = position.initial_stop;
        let db_id = position.db_id;

        if exit.partial {
            position.quantity -= fill.quantity;
            position.partial_taken = true;
            position.fees_idr = total_fees;
            position.realized_idr += pnl;
            let remaining = position.quantity;
            let accumulated = position.realized_idr;
            self.database.mark_partial_taken(db_id, remaining, accumulated, total_fees)?;
            self.journal(
                "INFO",
                "POSISI",
                Some(&fill.pair),
                &format!("partial take profit {} pada {}", fill.quantity.normalize(), fill.price.normalize()),
                None,
            );
            return Ok(());
        }

        self.database.close_position(
            db_id,
            fill.price,
            pnl,
            total_fees,
            fill.at,
            Some(&fill.client_order_id),
            Some(&exit.reason),
        )?;
        self.positions.remove(&fill.pair);
        self.completed.push(CompletedTrade {
            pair: fill.pair.clone(),
            pnl_idr: pnl,
            r_multiple: if entry_price > initial_stop {
                (fill.price - entry_price) / (entry_price - initial_stop)
            } else {
                Decimal::ZERO
            },
            fees_idr: total_fees,
            closed_at: fill.at,
            exit_reason: exit.reason.clone(),
        });
        self.database.add_daily_pnl(&stats::day_key(fill.at), pnl, fill.fee_idr, 1)?;
        if let Some(context) = self.contexts.get_mut(&fill.pair) {
            context.strategy.clear_setup();
            let index = context.strategy.bar_count();
            context.strategy.register_exit(index);
        }
        self.journal(
            "INFO",
            "POSISI",
            Some(&fill.pair),
            &format!(
                "posisi ditutup, alasan {}, harga {}, PnL {}, R {}",
                exit.reason,
                fill.price.normalize(),
                pnl.normalize(),
                r_multiple.round_dp(2)
            ),
            None,
        );
        self.update_portfolio();
        self.notify(EngineEvent::PositionClosed { pair: fill.pair.clone(), pnl_idr: pnl, reason: exit.reason });
        Ok(())
    }

    async fn expire_pending_entries(&mut self) -> Result<(), EngineError> {
        let ttl_ms =
            self.config.execution.entry_order_ttl_bars as i64 * self.config.strategy.timeframe.seconds() * 1000;
        let now = now_ms();
        let expired: Vec<(String, String)> = self
            .pending_entries
            .values()
            .filter(|entry| now - entry.created_at >= ttl_ms)
            .map(|entry| (entry.pair.clone(), entry.client_order_id.clone()))
            .collect();
        for (pair, client_order_id) in expired {
            match self.broker.cancel(&pair, &client_order_id).await {
                Ok(()) => {
                    self.database.update_order_status(&client_order_id, "CANCELLED", None)?;
                    self.pending_entries.remove(&client_order_id);
                    self.journal("INFO", "ORDER", Some(&pair), "order beli kedaluwarsa dan dibatalkan", None);
                }
                Err(error) => self.warnings.push(format!("gagal membatalkan order kedaluwarsa: {error}")),
            }
        }
        Ok(())
    }

    async fn process_pair(&mut self, pair: &str) -> Result<(), EngineError> {
        let now_seconds = now_ms() / 1000;
        let timeframe = self.config.strategy.timeframe;
        let candles =
            self.market.ensure_candles(pair, timeframe, self.config.execution.candle_lookback, now_seconds).await?;
        let cursor = self.contexts.get(pair).and_then(|context| context.cursor);
        for candle in candles {
            if cursor.map(|value| candle.open_time > value).unwrap_or(true) {
                self.on_entry_candle(pair, candle).await?;
            }
        }
        Ok(())
    }

    async fn on_entry_candle(&mut self, pair: &str, candle: Candle) -> Result<(), EngineError> {
        let update = match self.contexts.get_mut(pair) {
            Some(context) => {
                let result = context.strategy.on_entry_candle(candle);
                context.cursor = Some(candle.open_time);
                match result {
                    Ok(value) => value,
                    Err(error) => return Err(EngineError::Strategy(error)),
                }
            }
            None => return Ok(()),
        };

        let bias_changed = self
            .contexts
            .get_mut(pair)
            .map(|context| {
                let changed = context.last_bias != Some(update.bias);
                if changed {
                    context.last_bias = Some(update.bias);
                }
                changed
            })
            .unwrap_or(false);
        if bias_changed {
            self.database.insert_signal(&SignalRecord {
                id: 0,
                pair: pair.to_string(),
                timeframe: self.config.strategy.timeframe.label().to_string(),
                kind: "BIAS".to_string(),
                direction: update.bias.label().to_string(),
                level: update.events.close,
                price: update.events.close,
                at: candle.open_time * 1000,
                order_block_key: None,
                payload: None,
            })?;
        }

        for structure in update.events.swing_structures.iter().chain(update.events.internal_structures.iter()) {
            self.database.insert_signal(&SignalRecord {
                id: 0,
                pair: pair.to_string(),
                timeframe: self.config.strategy.timeframe.label().to_string(),
                kind: structure.kind.label().to_string(),
                direction: structure.direction.label().to_string(),
                level: structure.level,
                price: update.events.close,
                at: structure.break_time * 1000,
                order_block_key: None,
                payload: None,
            })?;
            self.journal(
                "INFO",
                "SINYAL",
                Some(pair),
                &format!(
                    "{} {} di level {}",
                    structure.kind.label(),
                    structure.direction.label(),
                    structure.level.normalize()
                ),
                None,
            );
        }
        for block in &update.events.new_swing_order_blocks {
            self.database.upsert_order_block(pair, block)?;
        }
        for block in &update.events.new_internal_order_blocks {
            self.database.upsert_order_block(pair, block)?;
        }
        for mitigated in &update.events.mitigated_swing_order_blocks {
            self.database.mitigate_order_block(pair, &mitigated.order_block, mitigated.time)?;
        }
        for mitigated in &update.events.mitigated_internal_order_blocks {
            self.database.mitigate_order_block(pair, &mitigated.order_block, mitigated.time)?;
        }

        if self.positions.contains_key(pair) {
            let closed_by_monitor = self.monitor_position(pair, candle, update.events.atr).await?;
            if closed_by_monitor {
                return Ok(());
            }
            let position_block_key = self.positions.get(pair).and_then(|position| position.order_block_key.clone());
            if let Some((reason, price)) =
                monitor::signal_exit_reason(&update, position_block_key.as_deref(), &self.config.strategy)
            {
                self.request_exit(pair, reason, price).await?;
                return Ok(());
            }
            return Ok(());
        }

        if let Some(intent) = update.entry {
            if self.guard.may_open_new_position() {
                self.open_entry(pair, intent, update.events.atr).await?;
            }
        }
        Ok(())
    }

    async fn monitor_position(
        &mut self,
        pair: &str,
        candle: Candle,
        atr: Option<Decimal>,
    ) -> Result<bool, EngineError> {
        let Some(position) = self.positions.get(pair) else {
            return Ok(false);
        };
        let config = MonitorConfig {
            partial: self.config.strategy.partial_take_profit,
            trailing: self.config.strategy.trailing,
            atr,
        };
        let outcome = monitor::evaluate(&candle, &position.monitored(), &config);
        let db_id = position.db_id;
        self.database.update_position_tracking(
            db_id,
            outcome.max_price,
            outcome.stop_price,
            outcome.trailing_active,
        )?;
        if let Some(position) = self.positions.get_mut(pair) {
            position.max_price = outcome.max_price;
            position.stop_price = outcome.stop_price;
            position.trailing_active = outcome.trailing_active;
            position.partial_taken = outcome.partial_taken;
            position.atr = atr;
        }
        match outcome.exit {
            Some(ExitAction::PartialTakeProfit { price, quantity, .. }) => {
                self.request_partial_exit(pair, "PARTIAL_TAKE_PROFIT", price, quantity).await?;
                Ok(true)
            }
            Some(action) => {
                let reason = action.reason();
                self.request_exit(pair, reason, action.price()).await?;
                Ok(true)
            }
            None => Ok(false),
        }
    }

    async fn open_entry(&mut self, pair: &str, intent: EntryIntent, atr: Option<Decimal>) -> Result<(), EngineError> {
        if self.positions.contains_key(pair) || self.pending_entries.values().any(|entry| entry.pair == pair) {
            return Ok(());
        }
        if self.config.execution.max_open_positions > 0
            && self.positions.len() >= self.config.execution.max_open_positions
        {
            self.journal("WARN", "RISIKO", Some(pair), "batas jumlah posisi terbuka tercapai", None);
            return Ok(());
        }
        let Some(meta) = self.market.pair(pair) else {
            return Err(EngineError::UnknownPair(pair.to_string()));
        };
        let instrument = Instrument {
            pair: meta.pair.clone(),
            quantity_step: meta.quantity_step,
            price_step: meta.price_step,
            min_quantity: meta.min_quantity,
            min_notional_idr: meta.min_notional_idr,
            fee_taker_percent: meta.fee_taker_percent.unwrap_or(self.risk.fallback_fee_taker_percent),
            fee_maker_percent: meta.fee_maker_percent.unwrap_or(self.risk.fallback_fee_maker_percent),
        };
        let equity = self.current_equity();
        if equity <= Decimal::ZERO {
            self.journal("WARN", "RISIKO", Some(pair), "ekuitas belum tersedia, order ditunda", None);
            return Ok(());
        }
        let input = SizingInput {
            equity_idr: equity,
            free_idr: self.current_free_idr(),
            entry_price: intent.fill_price,
            stop_price: intent.setup.stop_price,
            risk_percent: self.risk.risk_percent_for(pair),
            instrument,
            use_maker_fee: true,
            max_notional_idr: None,
        };
        let size = match indodax_risk::sizing::size_position(&input) {
            Ok(value) => value,
            Err(error) => {
                self.journal("WARN", "RISIKO", Some(pair), &format!("ukuran posisi ditolak: {error}"), None);
                return Ok(());
            }
        };
        if self.portfolio.exceeds_total_risk(&self.risk) && self.risk.block_above_max_total_risk {
            self.journal("WARN", "RISIKO", Some(pair), "total risiko terbuka melebihi batas, order ditolak", None);
            return Ok(());
        }
        self.sequence += 1;
        let client_order_id = crate::instrument::client_order_id(pair, "entry", self.sequence);
        self.database.insert_order(&NewOrder {
            pair: pair.to_ascii_lowercase(),
            client_order_id: client_order_id.clone(),
            side: "BUY".to_string(),
            order_type: "LIMIT".to_string(),
            price: Some(intent.fill_price),
            quantity: Some(size.quantity),
            quote_quantity: None,
            status: "NEW".to_string(),
            purpose: "ENTRY".to_string(),
            position_id: None,
            created_at: now_ms(),
        })?;
        let placement =
            self.broker.place_limit_buy(pair, intent.fill_price, size.quantity, &client_order_id, now_ms()).await;
        match placement {
            Ok(_) => {
                self.pending_entries.insert(
                    client_order_id.clone(),
                    PendingEntry {
                        pair: pair.to_ascii_lowercase(),
                        client_order_id: client_order_id.clone(),
                        price: intent.fill_price,
                        quantity: size.quantity,
                        stop_price: intent.setup.stop_price,
                        take_profit: intent.setup.take_profit,
                        risk_idr: size.risk_idr,
                        risk_percent: size.risk_percent_actual,
                        order_block_key: Some(intent.setup.order_block.key()),
                        created_at: now_ms(),
                    },
                );
                self.journal(
                    "INFO",
                    "ORDER",
                    Some(pair),
                    &format!(
                        "pasang order beli {} pada {}, SL {}, TP {}, RR {}, risiko {}",
                        size.quantity.normalize(),
                        intent.fill_price.normalize(),
                        intent.setup.stop_price.normalize(),
                        intent.setup.take_profit.normalize(),
                        intent.setup.risk_reward.round_dp(2),
                        size.risk_idr.normalize()
                    ),
                    atr.map(|value| format!("atr={}", value.round_dp(2))).as_deref(),
                );
                self.notify(EngineEvent::OrderPlaced { pair: pair.to_string(), client_order_id });
            }
            Err(error) => {
                self.database.update_order_status(&client_order_id, "REJECTED", None)?;
                self.journal("ERROR", "ORDER", Some(pair), &format!("order ditolak: {error}"), None);
            }
        }
        Ok(())
    }

    async fn request_exit(&mut self, pair: &str, reason: &str, price_hint: Decimal) -> Result<(), EngineError> {
        let Some(position) = self.positions.get(pair) else {
            return Ok(());
        };
        let quantity = position.quantity;
        let position_id = position.db_id;
        self.sequence += 1;
        let client_order_id = crate::instrument::client_order_id(pair, "exit", self.sequence);
        self.pending_exits.insert(
            client_order_id.clone(),
            PendingExit { pair: pair.to_string(), reason: reason.to_string(), quantity, partial: false },
        );
        self.database.insert_order(&NewOrder {
            pair: pair.to_string(),
            client_order_id: client_order_id.clone(),
            side: "SELL".to_string(),
            order_type: "MARKET".to_string(),
            price: None,
            quantity: Some(quantity),
            quote_quantity: None,
            status: "NEW".to_string(),
            purpose: reason.to_string(),
            position_id: Some(position_id),
            created_at: now_ms(),
        })?;
        match self.broker.market_sell(pair, quantity, price_hint, &client_order_id, reason, now_ms()).await {
            Ok((_, Some(fill))) => {
                self.handle_fill(fill)?;
                Ok(())
            }
            Ok((_, None)) => Ok(()),
            Err(error) => {
                self.pending_exits.remove(&client_order_id);
                self.database.update_order_status(&client_order_id, "REJECTED", None)?;
                self.journal("ERROR", "ORDER", Some(pair), &format!("gagal menutup posisi: {error}"), None);
                Ok(())
            }
        }
    }

    async fn request_partial_exit(
        &mut self,
        pair: &str,
        reason: &str,
        price_hint: Decimal,
        quantity: Decimal,
    ) -> Result<(), EngineError> {
        let Some(position) = self.positions.get(pair) else {
            return Ok(());
        };
        let position_id = position.db_id;
        self.sequence += 1;
        let client_order_id = crate::instrument::client_order_id(pair, "partial", self.sequence);
        self.pending_exits.insert(
            client_order_id.clone(),
            PendingExit { pair: pair.to_string(), reason: reason.to_string(), quantity, partial: true },
        );
        self.database.insert_order(&NewOrder {
            pair: pair.to_string(),
            client_order_id: client_order_id.clone(),
            side: "SELL".to_string(),
            order_type: "MARKET".to_string(),
            price: None,
            quantity: Some(quantity),
            quote_quantity: None,
            status: "NEW".to_string(),
            purpose: reason.to_string(),
            position_id: Some(position_id),
            created_at: now_ms(),
        })?;
        let outcome = self.broker.market_sell(pair, quantity, price_hint, &client_order_id, reason, now_ms()).await;
        match outcome {
            Ok((_, Some(fill))) => self.handle_fill(fill),
            Ok((_, None)) => Ok(()),
            Err(error) => {
                self.pending_exits.remove(&client_order_id);
                self.database.update_order_status(&client_order_id, "REJECTED", None)?;
                self.journal("ERROR", "ORDER", Some(pair), &format!("gagal menjual sebagian: {error}"), None);
                Ok(())
            }
        }
    }

    async fn refresh_account(&mut self) -> Result<(), EngineError> {
        let Broker::Live(live) = &self.broker else {
            return Ok(());
        };
        match live.client().account(true).await {
            Ok(account) => {
                self.account = Some(account);
                self.last_account_at = now_ms();
            }
            Err(error) => self.warnings.push(format!("gagal memperbarui akun: {error}")),
        }
        Ok(())
    }

    fn update_portfolio(&mut self) {
        self.portfolio.equity_idr = self.current_equity();
        self.portfolio.free_idr = self.current_free_idr();
        self.portfolio.locked_idr = self.current_locked_idr();
        self.portfolio.positions = self
            .positions
            .values()
            .map(|position| OpenRisk {
                pair: position.pair.clone(),
                risk_idr: (position.entry_price - position.initial_stop).max(Decimal::ZERO) * position.quantity,
                risk_percent: self.risk.risk_percent_for(&position.pair),
                quantity: position.quantity,
                entry_price: position.entry_price,
                stop_price: position.stop_price,
                notional_idr: position.entry_price * position.quantity,
            })
            .collect();
    }

    fn current_equity(&self) -> Decimal {
        match &self.broker {
            Broker::Paper(paper) => paper.equity(&self.market.snapshot().prices),
            Broker::Live(_) => {
                let Some(account) = &self.account else {
                    return Decimal::ZERO;
                };
                let mut total = account.free("idr") + account.locked("idr");
                for pair in self.positions.keys() {
                    let asset = pair.trim_end_matches("idr");
                    let price = self.market.price(pair).unwrap_or(Decimal::ZERO);
                    total += account.free(asset) * price;
                }
                total
            }
        }
    }

    fn current_free_idr(&self) -> Decimal {
        match &self.broker {
            Broker::Paper(paper) => paper.free_idr(),
            Broker::Live(_) => self.account.as_ref().map(|account| account.free("idr")).unwrap_or(Decimal::ZERO),
        }
    }

    fn current_locked_idr(&self) -> Decimal {
        match &self.broker {
            Broker::Paper(paper) => paper.locked_idr(),
            Broker::Live(_) => self.account.as_ref().map(|account| account.locked("idr")).unwrap_or(Decimal::ZERO),
        }
    }

    fn position_value(&self) -> Decimal {
        self.positions
            .values()
            .map(|position| {
                let price = self.market.price(&position.pair).unwrap_or(position.entry_price);
                price * position.quantity
            })
            .sum()
    }

    fn unrealized_pnl(&self) -> Decimal {
        self.positions
            .values()
            .map(|position| {
                let price = self.market.price(&position.pair).unwrap_or(position.entry_price);
                (price - position.entry_price) * position.quantity
            })
            .sum()
    }

    fn write_snapshot(&mut self) -> Result<(), EngineError> {
        let now = now_ms();
        let realized_today: Decimal = self
            .completed
            .iter()
            .filter(|trade| stats::day_key(trade.closed_at) == stats::day_key(now))
            .map(|trade| trade.pnl_idr)
            .sum();
        let snapshot = EquitySnapshot {
            id: 0,
            at: now,
            equity_idr: self.current_equity(),
            free_idr: self.current_free_idr(),
            locked_idr: self.current_locked_idr(),
            position_value_idr: self.position_value(),
            unrealized_pnl_idr: self.unrealized_pnl(),
            realized_today_idr: realized_today,
        };
        self.database.insert_equity(&snapshot)?;
        self.equity_curve.push((snapshot.at, snapshot.equity_idr));
        if self.equity_curve.len() > 20_000 {
            self.equity_curve.drain(0..5_000);
        }
        self.drawdown_curve = stats::compute_drawdown_series(&self.equity_curve);
        Ok(())
    }

    fn refresh_statistics(&mut self) -> Result<(), EngineError> {
        self.stats = stats::compute_stats(&self.completed, &self.equity_curve);
        self.per_pair = stats::grouped_stats(&self.completed);
        self.monthly = stats::monthly_returns(&self.completed);
        self.total_fees = self.database.total_fees()?;
        Ok(())
    }

    fn realized_summary(&self) -> Result<indodax_storage::RealizedSummary, EngineError> {
        let now = now_ms();
        Ok(self.database.realized_summary(
            stats::day_start_ms(now),
            stats::week_start_ms(now),
            stats::month_start_ms(now),
        )?)
    }

    async fn publish_state(&mut self) -> Result<(), EngineError> {
        let now = now_ms();
        let equity = self.current_equity();
        let account = AccountView {
            equity_idr: equity,
            free_idr: self.current_free_idr(),
            locked_idr: self.current_locked_idr(),
            position_value_idr: self.position_value(),
            unrealized_pnl_idr: self.unrealized_pnl(),
            realized: self.realized_summary()?,
            total_fees_idr: self.total_fees,
            open_risk_idr: self.portfolio.total_risk_idr(),
            open_risk_percent: self.portfolio.total_risk_percent(),
        };
        let meter = self.market_meter_snapshot();
        let mut warnings = self.warnings.clone();
        if warnings.len() > 20 {
            let excess = warnings.len() - 20;
            warnings.drain(0..excess);
        }
        if self.risk.risk_percent > self.risk.warn_risk_percent {
            warnings.push(format!(
                "risiko global {}% di atas ambang aman {}",
                self.risk.risk_percent, self.risk.warn_risk_percent
            ));
        }
        if self.portfolio.exceeds_total_risk(&self.risk) {
            warnings.push(format!(
                "total risiko terbuka {}% melewati batas {}%",
                self.portfolio.total_risk_percent().round_dp(2),
                self.risk.max_total_open_risk_percent
            ));
        }
        let system = SystemView {
            mode: Some(self.config.mode),
            started_at: self.started_at,
            api_latency_ms: meter.latency_ms_last,
            rate_limit_usage: (meter.requests_last_minute as f64 / 180.0 * 100.0).min(100.0),
            market_stream: self.market_stream_status.clone(),
            private_stream: self.private_stream_status.clone(),
            meter,
            paused: self.guard.paused,
            kill_switch: self.guard.kill_switch,
            risk_percent: self.risk.risk_percent,
            warnings,
            last_error: self.last_error.clone(),
            scanning: self.config.scanner.enabled,
            candle_cache_enabled: self.market.cache_enabled(),
        };
        let prices = self.market.snapshot().prices.clone();
        let positions: Vec<PositionView> = self
            .positions
            .values()
            .map(|position| {
                let price = prices.get(&position.pair).copied().unwrap_or(position.entry_price);
                PositionView {
                    pair: position.pair.clone(),
                    quantity: position.quantity,
                    entry_price: position.entry_price,
                    last_price: price,
                    stop_price: position.stop_price,
                    take_profit: position.take_profit,
                    pnl_idr: (price - position.entry_price) * position.quantity,
                    pnl_percent: if position.entry_price > Decimal::ZERO {
                        (price - position.entry_price) / position.entry_price * Decimal::from(100)
                    } else {
                        Decimal::ZERO
                    },
                    r_multiple: monitor::r_multiple(&position.monitored(), price),
                    opened_at: position.opened_at,
                    risk_idr: (position.entry_price - position.initial_stop).max(Decimal::ZERO) * position.quantity,
                    trailing_active: position.trailing_active,
                    partial_taken: position.partial_taken,
                }
            })
            .collect();

        let mut scanner: Vec<ScannerRow> = self
            .contexts
            .values()
            .map(|context| {
                let snapshot = context.strategy.snapshot();
                let status = snapshot.status.unwrap_or(StrategyStatus::NoSetup);
                ScannerRow {
                    pair: context.pair.clone(),
                    rank: context.rank,
                    volume_idr_24h: context.volume_idr,
                    last_price: snapshot.last_price.or_else(|| prices.get(&context.pair).copied()).unwrap_or_default(),
                    bias: snapshot.bias,
                    bias_ready: snapshot.bias_ready,
                    internal_bias: snapshot.internal_bias,
                    structure: snapshot
                        .last_structure
                        .as_ref()
                        .map(|event| format!("{} {}", event.kind.label(), event.direction.label()))
                        .unwrap_or_else(|| "-".to_string()),
                    nearest_order_block: snapshot.nearest_order_block.clone(),
                    distance_percent: snapshot.distance_percent,
                    status: status.label().to_string(),
                    has_position: self.positions.contains_key(&context.pair),
                }
            })
            .collect();
        scanner.sort_by_key(|row| (row.rank == 0, row.rank));

        let orders: Vec<OrderView> = self
            .database
            .open_orders()?
            .into_iter()
            .map(|order| OrderView {
                pair: order.pair,
                client_order_id: order.client_order_id,
                side: order.side,
                order_type: order.order_type,
                price: order.price,
                quantity: order.quantity,
                status: order.status,
                purpose: order.purpose,
                created_at: order.created_at,
            })
            .collect();

        let config_snapshot = self.config_snapshot();
        let mut guard = self.shared.write().await;
        guard.account = account;
        guard.system = system;
        guard.positions = positions;
        guard.scanner = scanner;
        guard.orders = orders;
        guard.trades = self.trades.clone();
        guard.stats = self.stats.clone();
        guard.per_pair = self.per_pair.clone();
        guard.monthly = self.monthly.clone();
        guard.equity_curve = self.equity_curve.clone();
        guard.drawdown_curve = self.drawdown_curve.clone();
        guard.journal = self.journals.clone();
        guard.config_snapshot = config_snapshot;
        drop(guard);

        if self.config.mode.is_live() && self.account.is_none() {
            self.warnings.push("saldo akun belum terbaca pada mode live".to_string());
        }
        let _ = now;
        Ok(())
    }

    fn market_meter_snapshot(&self) -> indodax_api::MeterSnapshot {
        self.market.meter_snapshot()
    }

    fn config_snapshot(&self) -> BTreeMap<String, String> {
        let mut map = BTreeMap::new();
        map.insert("mode".to_string(), self.config.mode.badge().to_string());
        map.insert("entry_mode".to_string(), self.config.strategy.entry_mode.label().to_string());
        map.insert("risk_percent".to_string(), self.risk.risk_percent.to_string());
        map.insert("risk_reward".to_string(), self.config.strategy.risk_reward.to_string());
        map.insert("stop_buffer_atr".to_string(), self.config.strategy.stop_buffer_atr.to_string());
        map.insert("timeframe".to_string(), self.config.strategy.timeframe.label().to_string());
        map.insert("max_pairs".to_string(), self.config.scanner.max_pairs.to_string());
        map.insert("minimum_volume_idr".to_string(), self.config.scanner.min_volume_idr_24h.to_string());
        map.insert("api_key".to_string(), self.api_key_hint.clone());
        map.insert("database".to_string(), self.config.database_path().display().to_string());
        map
    }

    pub fn shared_state(&self) -> Arc<RwLock<SharedState>> {
        Arc::clone(&self.shared)
    }

    pub fn bias_label(bias: Bias) -> &'static str {
        bias.label()
    }

    pub fn timeframe(&self) -> Timeframe {
        self.config.strategy.timeframe
    }

    pub fn mode(&self) -> Mode {
        self.config.mode
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::broker::PaperBroker;
    use crate::stats::day_key;
    use indodax_api::{Meter, PublicClient};
    use indodax_risk::Instrument;
    use indodax_storage::Mode;
    use std::collections::HashMap;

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

    fn build_engine() -> TradingEngine {
        let mut config = EngineConfig::default();
        config.strategy.smc = indodax_smc::SmcConfig {
            swing_length: 3,
            internal_length: 2,
            atr_length: 3,
            ..indodax_smc::SmcConfig::default()
        };
        let limiter = Arc::new(indodax_api::RateLimiter::new());
        let meter = Arc::new(Meter::new());
        let public = Arc::new(
            PublicClient::new(indodax_api::PublicConfig::default(), Arc::clone(&limiter), Arc::clone(&meter))
                .expect("klien"),
        );
        let mut instruments = HashMap::new();
        instruments.insert("btcidr".to_string(), instrument());
        let broker = Broker::Paper(PaperBroker::new(Decimal::from(10_000_000), instruments, Decimal::ZERO));
        let (command_tx, command_rx) = mpsc::channel(8);
        let engine = TradingEngine::new(EngineDependencies {
            config,
            database: Database::open_in_memory(Mode::Paper).expect("basis data"),
            market: MarketData::new(public, None),
            broker,
            shared: Arc::new(RwLock::new(SharedState::default())),
            commands: command_rx,
            market_events: None,
            private_events: None,
            events: None,
            api_key_hint: "uji".to_string(),
        });
        drop(command_tx);
        engine
    }

    #[test]
    fn day_key_matches_iso_date() {
        assert_eq!(day_key(1_700_000_000_000), "2023-11-14");
    }

    #[test]
    fn now_ms_is_positive() {
        assert!(now_ms() > 1_600_000_000_000);
    }

    fn candle(open_time: i64, open: i64, high: i64, low: i64, close: i64) -> Candle {
        Candle::new(
            open_time,
            Decimal::from(open),
            Decimal::from(high),
            Decimal::from(low),
            Decimal::from(close),
            Decimal::from(10),
        )
    }

    fn scale(value: i64) -> i64 {
        value * 10_000
    }

    fn other_block_series() -> Vec<Candle> {
        let raw = [
            (100, 101, 99, 100),
            (100, 102, 100, 101),
            (101, 103, 101, 102),
            (102, 104, 102, 103),
            (103, 105, 103, 104),
            (104, 104, 101, 102),
            (102, 102, 100, 101),
            (101, 101, 99, 100),
            (100, 107, 100, 106),
            (106, 106, 102, 103),
            (103, 104, 102, 103),
            (103, 107, 103, 105),
            (105, 109, 105, 108),
            (108, 109, 103, 104),
            (104, 109, 104, 105),
            (105, 110, 104, 106),
            (106, 107, 104, 105),
            (105, 106, 103, 104),
            (105, 112, 105, 111),
            (104, 105, 102, 103),
        ];
        raw.iter()
            .enumerate()
            .map(|(index, values)| {
                candle(
                    1_700_000_000 + index as i64 * 900,
                    scale(values.0),
                    scale(values.1),
                    scale(values.2),
                    scale(values.3),
                )
            })
            .collect()
    }

    fn setup_position(engine: &mut TradingEngine, order_block_key: &str) {
        engine.pending_entries.insert(
            "btcidr-entry-1".to_string(),
            PendingEntry {
                pair: "btcidr".to_string(),
                client_order_id: "btcidr-entry-1".to_string(),
                price: Decimal::from(1_035_000),
                quantity: Decimal::from(2),
                stop_price: Decimal::from(scale(90)),
                take_profit: Decimal::from(scale(120)),
                risk_idr: Decimal::from(270_000),
                risk_percent: Decimal::ONE,
                order_block_key: Some(order_block_key.to_string()),
                created_at: 1,
            },
        );
        let fills = {
            let paper = engine.broker.paper_mut().expect("paper");
            paper
                .place_limit_buy("btcidr", Decimal::from(1_035_000), Decimal::from(2), "btcidr-entry-1", 1)
                .expect("order");
            paper.on_price("btcidr", Decimal::from(1_035_000), 2)
        };
        let fill = fills.into_iter().next().expect("pengisian");
        engine.handle_fill(fill).expect("posisi");
    }

    #[tokio::test]
    async fn position_exits_when_its_order_block_is_mitigated() {
        let mut engine = build_engine();
        engine.ensure_context("btcidr", 1, Decimal::from(1_000_000_000)).expect("konteks");
        setup_position(&mut engine, "Bullish-1700007200-8");
        for value in other_block_series().into_iter().take(19) {
            engine.on_entry_candle("btcidr", value).await.expect("candle");
        }
        assert_eq!(engine.positions.len(), 1, "posisi harus tetap terbuka sampai bloknya sendiri termitigasi");
        let cancel = candle(1_700_000_000 + 19 * 900, scale(104), scale(105), scale(99), scale(100));
        engine.on_entry_candle("btcidr", cancel).await.expect("candle");
        assert!(engine.positions.is_empty(), "posisi harus ditutup saat order block miliknya termitigasi");
        assert_eq!(engine.completed.len(), 1);
        assert_eq!(engine.completed[0].exit_reason, "ORDER_BLOCK_MITIGATED");
    }

    #[tokio::test]
    async fn mitigation_of_other_block_keeps_position_open() {
        let mut engine = build_engine();
        engine.ensure_context("btcidr", 1, Decimal::from(1_000_000_000)).expect("konteks");
        setup_position(&mut engine, "Bullish-1700007200-8");
        for value in other_block_series() {
            engine.on_entry_candle("btcidr", value).await.expect("candle");
        }
        assert_eq!(engine.positions.len(), 1, "mitigasi blok lain tidak boleh menutup posisi");
        assert!(engine.completed.is_empty());
    }

    #[test]
    fn entry_and_exit_fills_update_database_and_positions() {
        let mut engine = build_engine();
        engine.pending_entries.insert(
            "btcidr-entry-1".to_string(),
            PendingEntry {
                pair: "btcidr".to_string(),
                client_order_id: "btcidr-entry-1".to_string(),
                price: Decimal::from(100_000),
                quantity: Decimal::from(10),
                stop_price: Decimal::from(95_000),
                take_profit: Decimal::from(110_000),
                risk_idr: Decimal::from(50_000),
                risk_percent: Decimal::ONE,
                order_block_key: Some("ob".to_string()),
                created_at: 1,
            },
        );
        engine
            .handle_fill(FillEvent {
                pair: "btcidr".to_string(),
                client_order_id: "btcidr-entry-1".to_string(),
                exchange_order_id: Some("1".to_string()),
                price: Decimal::from(100_000),
                quantity: Decimal::from(10),
                quote_quantity: Decimal::from(1_000_000),
                fee_idr: Decimal::from(1_000),
                is_maker: true,
                at: 1_000,
                purpose: "ENTRY".to_string(),
            })
            .expect("pengisian masuk");
        assert_eq!(engine.positions.len(), 1);
        assert_eq!(engine.database.open_positions().expect("posisi").len(), 1);
        assert_eq!(engine.total_fees, Decimal::from(1_000));

        engine.pending_exits.insert(
            "btcidr-exit-2".to_string(),
            PendingExit {
                pair: "btcidr".to_string(),
                reason: "TAKE_PROFIT".to_string(),
                quantity: Decimal::from(10),
                partial: false,
            },
        );
        engine
            .handle_fill(FillEvent {
                pair: "btcidr".to_string(),
                client_order_id: "btcidr-exit-2".to_string(),
                exchange_order_id: Some("2".to_string()),
                price: Decimal::from(110_000),
                quantity: Decimal::from(10),
                quote_quantity: Decimal::from(1_100_000),
                fee_idr: Decimal::from(2_200),
                is_maker: false,
                at: 2_000,
                purpose: "TAKE_PROFIT".to_string(),
            })
            .expect("pengisian keluar");
        assert!(engine.positions.is_empty());
        assert_eq!(engine.completed.len(), 1);
        assert_eq!(engine.completed[0].pnl_idr, Decimal::from(96_800));
        assert_eq!(engine.database.open_positions().expect("posisi").len(), 0);
        assert_eq!(engine.database.closed_positions().expect("riwayat").len(), 1);
    }
}
