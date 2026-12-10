use std::path::{Path, PathBuf};

use clap::{Parser, Subcommand};
use indodax_storage::Mode;
use rust_decimal::Decimal;

mod backtest_cli;
mod config;
mod error;
mod setup;

use config::FileConfig;
use error::AppError;
use setup::RunningBot;

#[derive(Parser, Debug)]
#[command(
    name = "indodax-smc-bot",
    version,
    about = "Bot trading spot Indodax berbasis Smart Money Concepts",
    long_about = "Bot trading spot Indodax dengan sinyal Smart Money Concepts. Mode paper tidak membutuhkan kunci API. Mode live membutuhkan kunci API dan konfirmasi eksplisit."
)]
struct Cli {
    #[arg(long, value_name = "BERKAS", default_value = "config.toml")]
    config: PathBuf,
    #[arg(long, value_name = "MODE")]
    mode: Option<String>,
    #[arg(long)]
    headless: bool,
    #[arg(long)]
    check: bool,
    #[arg(long)]
    write_default_config: bool,
    #[arg(long)]
    symbols: Option<String>,
    #[arg(long)]
    from: Option<String>,
    #[arg(long)]
    to: Option<String>,
    #[arg(long)]
    export_csv: bool,
    #[arg(long)]
    fetch_only: bool,
    #[arg(long)]
    confirm_live: bool,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand, Debug)]
enum Command {
    Run,
    Backtest,
    Validate,
}

fn main() -> Result<(), AppError> {
    let cli = Cli::parse();
    if cli.write_default_config {
        let path = cli.config.clone();
        if path.exists() {
            return Err(AppError::Config(format!("berkas {} sudah ada", path.display())));
        }
        std::fs::write(&path, FileConfig::default_text())
            .map_err(|error| AppError::Config(format!("gagal menulis konfigurasi: {error}")))?;
        println!("konfigurasi contoh ditulis ke {}", path.display());
        return Ok(());
    }

    setup::load_env_file(Path::new(".env"));
    let mut file_config = if cli.config.exists() {
        FileConfig::load(&cli.config)?
    } else {
        println!("berkas konfigurasi tidak ditemukan, memakai nilai bawaan yang aman");
        FileConfig::default()
    };
    if let Some(mode) = &cli.mode {
        file_config.mode = mode.clone();
    }
    if let Some(symbols) = &cli.symbols {
        file_config.backtest.symbols = symbols.split(',').map(|value| value.trim().to_ascii_lowercase()).collect();
    }
    if let Some(from) = &cli.from {
        file_config.backtest.from = from.clone();
    }
    if let Some(to) = &cli.to {
        file_config.backtest.to = to.clone();
    }

    let engine_config = file_config.to_engine_config()?;
    if cli.check || matches!(cli.command, Some(Command::Validate)) {
        println!("konfigurasi valid untuk mode {}", engine_config.mode.badge());
        println!("berkas basis data: {}", engine_config.database_path().display());
        println!("risiko global: {}%", engine_config.risk.risk_percent);
        println!("mode entry: {}", engine_config.strategy.entry_mode.label());
        return Ok(());
    }

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .map_err(|error| AppError::Config(format!("gagal membuat runtime: {error}")))?;

    let is_backtest = engine_config.mode == Mode::Backtest || matches!(cli.command, Some(Command::Backtest));
    if is_backtest {
        return runtime.block_on(run_backtest_mode(&engine_config, &file_config, &cli));
    }

    if engine_config.mode == Mode::Live {
        require_live_confirmation(cli.confirm_live)?;
    }

    init_tracing(engine_config.mode)?;
    runtime.block_on(run_bot(&engine_config, &file_config, cli.headless))
}

fn require_live_confirmation(confirmed: bool) -> Result<(), AppError> {
    if !confirmed {
        println!("MODE LIVE memakai uang sungguhan dan dapat kehilangan modal.");
        println!("Jalankan ulang dengan --confirm-live jika Anda memahami risikonya.");
        return Err(AppError::LiveNotConfirmed);
    }
    if std::env::var("INDODAX_LIVE_ACK").map(|value| value != "YA").unwrap_or(true) {
        return Err(AppError::Config(
            "mode live memerlukan variabel lingkungan INDODAX_LIVE_ACK=YA sebagai konfirmasi tambahan".to_string(),
        ));
    }
    Ok(())
}

fn init_tracing(mode: Mode) -> Result<(), AppError> {
    std::fs::create_dir_all("logs").ok();
    let path = format!("logs/bot-{}.log", mode.as_str());
    let file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .map_err(|error| AppError::Config(format!("gagal membuka log {path}: {error}")))?;
    let subscriber = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info,indodax_engine=info")),
        )
        .with_writer(std::sync::Mutex::new(file))
        .with_ansi(false)
        .finish();
    tracing::subscriber::set_global_default(subscriber)
        .map_err(|error| AppError::Config(format!("gagal menyiapkan log: {error}")))?;
    Ok(())
}

async fn run_bot(
    config: &indodax_engine::EngineConfig,
    file_config: &FileConfig,
    headless: bool,
) -> Result<(), AppError> {
    let credentials = if config.mode == Mode::Live { Some(setup::Credentials::from_env()?) } else { None };
    let bot = setup::prepare_bot(file_config, config, credentials).await?;
    println!("bot dimulai pada mode {}", config.mode.badge());
    println!("basis data: {}", config.database_path().display());

    if headless {
        let setup::RunningBot { mut engine, commands, market_stream, private_stream, .. } = bot;
        let shutdown = tokio::signal::ctrl_c();
        tokio::select! {
            result = engine.run() => result?,
            _ = shutdown => {
                let _ = commands.send(indodax_engine::EngineCommand::Shutdown).await;
                let _ = engine.run().await;
            }
        }
        drop(market_stream);
        drop(private_stream);
        return Ok(());
    }

    let RunningBot { engine, dashboard, commands, market_stream, private_stream, .. } = bot;
    let engine_task = tokio::spawn(async move {
        let mut engine = engine;
        let result = engine.run().await;
        drop(market_stream);
        drop(private_stream);
        let _ = commands;
        result
    });
    let ui = tokio::task::spawn_blocking(move || dashboard.run());
    let ui_result = ui.await.map_err(|error| AppError::Config(format!("dashboard berhenti: {error}")))?;
    ui_result.map_err(|error| AppError::Config(error.to_string()))?;
    match engine_task.await {
        Ok(Ok(())) => {}
        Ok(Err(error)) => return Err(AppError::Engine(error)),
        Err(error) => return Err(AppError::Config(format!("engine berhenti: {error}"))),
    }
    println!("bot berhenti dengan rapi");
    Ok(())
}

async fn run_backtest_mode(
    config: &indodax_engine::EngineConfig,
    file_config: &FileConfig,
    cli: &Cli,
) -> Result<(), AppError> {
    init_tracing(Mode::Backtest)?;
    let (from, to) = file_config.backtest_window()?;
    let export_dir = PathBuf::from(&file_config.backtest.export_dir);
    let symbols = cli
        .symbols
        .as_ref()
        .map(|value| value.split(',').map(|item| item.trim().to_ascii_lowercase()).collect())
        .unwrap_or_else(|| file_config.backtest.symbols.clone());
    let options = backtest_cli::BacktestOptions {
        symbols,
        from,
        to,
        export_csv: cli.export_csv,
        export_dir,
        fetch_only: cli.fetch_only,
    };
    let report = backtest_cli::run(config, file_config, &options).await?;
    if !cli.fetch_only {
        backtest_cli::print_report(&report);
    }
    Ok(())
}

#[allow(dead_code)]
fn risk_of(value: &str) -> Option<Decimal> {
    value.parse::<Decimal>().ok()
}
