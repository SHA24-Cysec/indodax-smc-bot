use std::collections::HashMap;
use std::sync::Arc;

use indodax_api::{
    MarketStream, Meter, PrivateClient, PrivateStream, PrivateStreamConfig, PrivateTokenClient, PublicClient,
    RateLimiter, Secret, TimeSync,
};
use indodax_engine::{Broker, EngineConfig, EngineDependencies, MarketData, PaperBroker, SharedState, TradingEngine};
use indodax_risk::Instrument;
use indodax_storage::{Database, MarketCache, Mode};
use indodax_tui::TuiOptions;
use rust_decimal::Decimal;
use tokio::sync::{mpsc, RwLock};

use crate::config::FileConfig;
use crate::error::AppError;

pub fn load_env_file(path: &std::path::Path) {
    let Ok(content) = std::fs::read_to_string(path) else {
        return;
    };
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some((key, value)) = trimmed.split_once('=') {
            let key = key.trim();
            let value = value.trim().trim_matches('"').trim_matches('\'');
            if std::env::var_os(key).is_none() {
                std::env::set_var(key, value);
            }
        }
    }
}

pub struct Credentials {
    pub key: Secret,
    pub secret: Secret,
}

impl Credentials {
    pub fn from_env() -> Result<Self, AppError> {
        let key = std::env::var("INDODAX_API_KEY").unwrap_or_default();
        let secret = std::env::var("INDODAX_API_SECRET").unwrap_or_default();
        if key.trim().is_empty() || secret.trim().is_empty() {
            return Err(AppError::LiveCredentialsMissing);
        }
        Ok(Credentials { key: Secret::new(key.trim().to_string()), secret: Secret::new(secret.trim().to_string()) })
    }

    pub fn hint(&self) -> String {
        let raw = String::from_utf8_lossy(self.key.expose()).to_string();
        if raw.len() <= 6 {
            "***".to_string()
        } else {
            format!("{}***", &raw[..4])
        }
    }
}

pub fn instruments_of(market: &MarketData, config: &EngineConfig) -> HashMap<String, Instrument> {
    let mut instruments = HashMap::new();
    for meta in market.pairs() {
        instruments.insert(
            meta.pair.clone(),
            Instrument {
                pair: meta.pair.clone(),
                quantity_step: meta.quantity_step,
                price_step: meta.price_step,
                min_quantity: meta.min_quantity,
                min_notional_idr: meta.min_notional_idr,
                fee_taker_percent: meta.fee_taker_percent.unwrap_or(config.risk.fallback_fee_taker_percent),
                fee_maker_percent: meta.fee_maker_percent.unwrap_or(config.risk.fallback_fee_maker_percent),
            },
        );
    }
    instruments
}

pub struct RunningBot {
    pub engine: TradingEngine,
    pub dashboard: indodax_tui::Dashboard,
    pub commands: mpsc::Sender<indodax_engine::EngineCommand>,
    pub market_stream: Option<MarketStream>,
    pub private_stream: Option<PrivateStream>,
}

pub async fn prepare_bot(
    file_config: &FileConfig,
    config: &EngineConfig,
    credentials: Option<Credentials>,
) -> Result<RunningBot, AppError> {
    let shared = Arc::new(RwLock::new(SharedState::default()));
    let (command_tx, command_rx) = mpsc::channel(64);
    let (event_tx, mut event_rx) = mpsc::channel(256);

    let limiter = Arc::new(RateLimiter::new());
    let meter = Arc::new(Meter::new());
    let public = Arc::new(PublicClient::new(config.public.clone(), Arc::clone(&limiter), Arc::clone(&meter))?);
    let time = Arc::new(TimeSync::new());

    std::fs::create_dir_all(&config.data_dir)
        .map_err(|error| AppError::Config(format!("gagal membuat direktori data: {error}")))?;
    let database = Database::open(config.mode, &config.database_path())?;
    let cache = if config.market_cache.enabled {
        if let Some(parent) = config.market_cache.path.parent() {
            std::fs::create_dir_all(parent).ok();
        }
        Some(MarketCache::open(&config.market_cache.path)?)
    } else {
        None
    };
    let mut market = MarketData::new(Arc::clone(&public), cache);
    let pairs = market.load_pairs().await?;
    if pairs == 0 {
        return Err(AppError::Config("daftar pair dari bursa kosong".to_string()));
    }

    let mut credential_hint = "mode paper tanpa kunci API".to_string();
    let broker = match config.mode {
        Mode::Live => {
            let credentials = credentials.ok_or(AppError::LiveCredentialsMissing)?;
            credential_hint = credentials.hint();
            let client = PrivateClient::new(
                config.private.clone(),
                credentials.key,
                credentials.secret,
                Arc::clone(&limiter),
                Arc::clone(&meter),
                Arc::clone(&time),
            )?;
            Broker::Live(indodax_engine::LiveBroker::new(client, instruments_of(&market, config)))
        }
        _ => Broker::Paper(PaperBroker::new(
            config.execution.initial_equity_idr,
            instruments_of(&market, config),
            config.execution.paper_slippage_percent,
        )),
    };

    let mut market_events = None;
    let mut market_stream = None;
    if file_config.websocket.market_enabled {
        let (stream, receiver) = MarketStream::start(config.market_stream.clone(), Arc::clone(&meter));
        if let Err(error) = stream.subscribe("market:summary-24h").await {
            tracing::warn!(kesalahan = %error, "gagal berlangganan ringkasan pasar");
        }
        market_events = Some(receiver);
        market_stream = Some(stream);
    }

    let mut private_events = None;
    let mut private_stream = None;
    if config.mode.is_live() && file_config.websocket.private_enabled {
        let credentials = Credentials::from_env()?;
        let token_client = PrivateTokenClient::new(
            PrivateStreamConfig { ws_url: config.private_stream.ws_url.clone(), ..config.private_stream.clone() },
            credentials.key,
            credentials.secret,
            Arc::clone(&meter),
        )?;
        let (stream, receiver) =
            PrivateStream::start(config.private_stream.clone(), Arc::new(token_client), Arc::clone(&meter));
        private_events = Some(receiver);
        private_stream = Some(stream);
    }

    let mut engine = TradingEngine::new(EngineDependencies {
        config: config.clone(),
        database,
        market,
        broker,
        shared: Arc::clone(&shared),
        commands: command_rx,
        market_events,
        private_events,
        events: Some(event_tx),
        api_key_hint: credential_hint,
    });

    tokio::spawn(async move {
        while let Some(event) = event_rx.recv().await {
            match event {
                indodax_engine::EngineEvent::Error(message) => tracing::error!(pesan = %message, "kesalahan engine"),
                indodax_engine::EngineEvent::Warning(message) => tracing::warn!(pesan = %message, "peringatan engine"),
                indodax_engine::EngineEvent::PositionClosed { pair, pnl_idr, reason } => {
                    tracing::info!(pair = %pair, alasan = %reason, pnl = %pnl_idr, "posisi ditutup");
                }
                indodax_engine::EngineEvent::Stopped => tracing::info!("engine berhenti"),
                other => tracing::debug!(kejadian = ?other, "kejadian engine"),
            }
        }
    });

    engine.bootstrap().await?;

    let dashboard = indodax_tui::Dashboard::new(
        Arc::clone(&shared),
        command_tx.clone(),
        TuiOptions {
            mode: config.mode,
            refresh_ms: file_config.dashboard.refresh_ms,
            risk_step: file_config.dashboard.risk_step.parse::<Decimal>().unwrap_or_else(|_| Decimal::new(25, 2)),
        },
    );

    Ok(RunningBot { engine, dashboard, commands: command_tx, market_stream, private_stream })
}
