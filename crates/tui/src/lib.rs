pub mod format;
pub mod keys;
pub mod render;

use std::collections::HashMap;
use std::io;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossterm::event::{self, Event};
use indodax_engine::{EngineCommand, SharedState};
use indodax_storage::Mode;
use ratatui::backend::CrosstermBackend;
use ratatui::Terminal;
use rust_decimal::Decimal;
use thiserror::Error;
use tokio::sync::{mpsc, RwLock};

use crate::keys::{interpret, Panel, UiAction};
use crate::render::View;

#[derive(Debug, Error)]
pub enum TuiError {
    #[error("kesalahan terminal: {0}")]
    Io(#[from] io::Error),
    #[error("kanal perintah engine tertutup")]
    ChannelClosed,
}

#[derive(Debug, Clone)]
pub struct TuiOptions {
    pub mode: Mode,
    pub refresh_ms: u64,
    pub risk_step: Decimal,
}

impl Default for TuiOptions {
    fn default() -> Self {
        TuiOptions { mode: Mode::Paper, refresh_ms: 250, risk_step: Decimal::new(25, 2) }
    }
}

pub struct UiState {
    pub panel: Panel,
    pub scroll: HashMap<Panel, usize>,
    pub selection: usize,
    pub show_help: bool,
    pub message: Option<String>,
    pub message_at: Option<Instant>,
    pub running: bool,
}

impl Default for UiState {
    fn default() -> Self {
        UiState {
            panel: Panel::Keuangan,
            scroll: HashMap::new(),
            selection: 0,
            show_help: false,
            message: None,
            message_at: None,
            running: true,
        }
    }
}

impl UiState {
    fn set_message(&mut self, text: impl Into<String>) {
        self.message = Some(text.into());
        self.message_at = Some(Instant::now());
    }

    fn scroll_for(&self) -> usize {
        self.scroll.get(&self.panel).copied().unwrap_or(0)
    }

    fn adjust_scroll(&mut self, delta: isize) {
        let current = self.scroll_for() as isize;
        let next = (current + delta).max(0) as usize;
        self.scroll.insert(self.panel, next);
    }
}

pub struct Dashboard {
    state: Arc<RwLock<SharedState>>,
    commands: mpsc::Sender<EngineCommand>,
    options: TuiOptions,
    ui: UiState,
}

impl Dashboard {
    pub fn new(state: Arc<RwLock<SharedState>>, commands: mpsc::Sender<EngineCommand>, options: TuiOptions) -> Self {
        Dashboard { state, commands, options, ui: UiState::default() }
    }

    pub fn run(mut self) -> Result<(), TuiError> {
        let mut terminal = ratatui::init();
        let result = self.event_loop(&mut terminal);
        ratatui::restore();
        result
    }

    fn event_loop(&mut self, terminal: &mut Terminal<CrosstermBackend<io::Stdout>>) -> Result<(), TuiError> {
        while self.ui.running {
            terminal.draw(|frame| {
                let snapshot = match self.state.try_read() {
                    Ok(guard) => guard.clone(),
                    Err(_) => return,
                };
                let view = View {
                    state: &snapshot,
                    panel: self.ui.panel,
                    scroll: self.ui.scroll_for(),
                    selection: self.ui.selection,
                    show_help: self.ui.show_help,
                    now_ms: indodax_engine::now_ms(),
                    message: self.ui.message.as_deref(),
                };
                render::draw(frame, &view);
            })?;

            if event::poll(Duration::from_millis(self.options.refresh_ms))? {
                if let Event::Key(key) = event::read()? {
                    if key.kind == event::KeyEventKind::Press {
                        self.handle(interpret(key))?;
                    }
                }
            }

            if let Some(at) = self.ui.message_at {
                if at.elapsed() > Duration::from_secs(6) {
                    self.ui.message = None;
                    self.ui.message_at = None;
                }
            }
        }
        Ok(())
    }

    fn handle(&mut self, action: UiAction) -> Result<(), TuiError> {
        match action {
            UiAction::Quit => {
                let _ = self.commands.try_send(EngineCommand::Shutdown);
                self.ui.running = false;
            }
            UiAction::NextPanel => self.ui.panel = self.ui.panel.next(),
            UiAction::PreviousPanel => self.ui.panel = self.ui.panel.previous(),
            UiAction::ScrollUp => self.ui.adjust_scroll(-1),
            UiAction::ScrollDown => self.ui.adjust_scroll(1),
            UiAction::ToggleHelp => self.ui.show_help = !self.ui.show_help,
            UiAction::Refresh => match self.commands.try_send(EngineCommand::RefreshNow) {
                Ok(()) => self.ui.set_message("permintaan muat ulang dikirim"),
                Err(_) => self.ui.set_message("kanal perintah tidak tersedia"),
            },
            UiAction::TogglePause => match self.commands.try_send(EngineCommand::TogglePause) {
                Ok(()) => self.ui.set_message("perintah jeda dikirim"),
                Err(_) => self.ui.set_message("kanal perintah tidak tersedia"),
            },
            UiAction::KillSwitch => match self.commands.try_send(EngineCommand::EngageKillSwitch) {
                Ok(()) => self.ui.set_message("kill switch diaktifkan, order dibatalkan"),
                Err(_) => self.ui.set_message("kanal perintah tidak tersedia"),
            },
            UiAction::RiskUp | UiAction::RiskDown => {
                let current = self.state.try_read().map(|guard| guard.system.risk_percent).unwrap_or(Decimal::ZERO);
                let delta = if action == UiAction::RiskUp { self.options.risk_step } else { -self.options.risk_step };
                let target = (current + delta).max(Decimal::ZERO);
                match self.commands.try_send(EngineCommand::SetGlobalRisk(target)) {
                    Ok(()) => self.ui.set_message(format!("risiko global menjadi {}%", target)),
                    Err(_) => self.ui.set_message("kanal perintah tidak tersedia"),
                }
            }
            UiAction::CoinRiskUp | UiAction::CoinRiskDown => {
                let snapshot = self.state.try_read().ok().map(|guard| guard.clone());
                let Some(snapshot) = snapshot else {
                    return Ok(());
                };
                let Some(row) = snapshot.scanner.get(self.ui.selection) else {
                    self.ui.set_message("tidak ada pair terpilih");
                    return Ok(());
                };
                let pair = row.pair.clone();
                let current = snapshot.system.risk_percent;
                let delta =
                    if action == UiAction::CoinRiskUp { self.options.risk_step } else { -self.options.risk_step };
                let target = (current + delta).max(Decimal::ZERO);
                match self.commands.try_send(EngineCommand::SetCoinRisk { pair: pair.clone(), risk_percent: target }) {
                    Ok(()) => self.ui.set_message(format!("risiko {pair} menjadi {}%", target)),
                    Err(_) => self.ui.set_message("kanal perintah tidak tersedia"),
                }
            }
            UiAction::SelectNext => {
                let total = self.state.try_read().map(|guard| guard.scanner.len()).unwrap_or(0);
                if total > 0 {
                    self.ui.selection = (self.ui.selection + 1) % total;
                }
            }
            UiAction::SelectPrevious => {
                let total = self.state.try_read().map(|guard| guard.scanner.len()).unwrap_or(0);
                if total > 0 {
                    self.ui.selection = (self.ui.selection + total - 1) % total;
                }
            }
            UiAction::None => {}
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scroll_never_becomes_negative() {
        let mut ui = UiState::default();
        ui.adjust_scroll(-5);
        assert_eq!(ui.scroll_for(), 0);
        ui.adjust_scroll(3);
        assert_eq!(ui.scroll_for(), 3);
        ui.panel = Panel::Log;
        assert_eq!(ui.scroll_for(), 0);
    }

    #[test]
    fn messages_expire_metadata_is_tracked() {
        let mut ui = UiState::default();
        ui.set_message("halo");
        assert_eq!(ui.message.as_deref(), Some("halo"));
        assert!(ui.message_at.is_some());
    }

    #[test]
    fn default_options_use_quarter_percent_step() {
        let options = TuiOptions::default();
        assert_eq!(options.risk_step, Decimal::new(25, 2));
        assert_eq!(options.refresh_ms, 250);
    }
}
