use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Panel {
    Keuangan,
    Posisi,
    Pemindai,
    Order,
    Statistik,
    Grafik,
    Log,
}

impl Panel {
    pub const ALL: [Panel; 7] =
        [Panel::Keuangan, Panel::Posisi, Panel::Pemindai, Panel::Order, Panel::Statistik, Panel::Grafik, Panel::Log];

    pub fn label(self) -> &'static str {
        match self {
            Panel::Keuangan => "Keuangan",
            Panel::Posisi => "Posisi",
            Panel::Pemindai => "Pemindai",
            Panel::Order => "Order dan Transaksi",
            Panel::Statistik => "Statistik",
            Panel::Grafik => "Ekuitas",
            Panel::Log => "Log",
        }
    }

    pub fn index(self) -> usize {
        Panel::ALL.iter().position(|value| *value == self).unwrap_or(0)
    }

    pub fn next(self) -> Panel {
        Panel::ALL[(self.index() + 1) % Panel::ALL.len()]
    }

    pub fn previous(self) -> Panel {
        Panel::ALL[(self.index() + Panel::ALL.len() - 1) % Panel::ALL.len()]
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum UiAction {
    None,
    Quit,
    NextPanel,
    PreviousPanel,
    ScrollUp,
    ScrollDown,
    TogglePause,
    KillSwitch,
    Refresh,
    ToggleHelp,
    RiskUp,
    RiskDown,
    CoinRiskUp,
    CoinRiskDown,
    SelectNext,
    SelectPrevious,
}

pub fn interpret(key: KeyEvent) -> UiAction {
    if key.modifiers.contains(KeyModifiers::CONTROL) && matches!(key.code, KeyCode::Char('c') | KeyCode::Char('C')) {
        return UiAction::Quit;
    }
    match key.code {
        KeyCode::Char('q') | KeyCode::Char('Q') => UiAction::Quit,
        KeyCode::Tab => UiAction::NextPanel,
        KeyCode::BackTab => UiAction::PreviousPanel,
        KeyCode::Right => UiAction::NextPanel,
        KeyCode::Left => UiAction::PreviousPanel,
        KeyCode::Up => UiAction::ScrollUp,
        KeyCode::Down => UiAction::ScrollDown,
        KeyCode::Char('r') | KeyCode::Char('R') => UiAction::Refresh,
        KeyCode::Char('p') | KeyCode::Char('P') => UiAction::TogglePause,
        KeyCode::Char('k') | KeyCode::Char('K') => UiAction::KillSwitch,
        KeyCode::Char('?') => UiAction::ToggleHelp,
        KeyCode::Char('+') | KeyCode::Char('=') => UiAction::RiskUp,
        KeyCode::Char('-') | KeyCode::Char('_') => UiAction::RiskDown,
        KeyCode::Char('c') => UiAction::CoinRiskUp,
        KeyCode::Char('C') => UiAction::CoinRiskDown,
        KeyCode::Char('j') => UiAction::ScrollDown,
        KeyCode::Char('n') => UiAction::SelectNext,
        KeyCode::Char('m') => UiAction::SelectPrevious,
        _ => UiAction::None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    #[test]
    fn tab_cycles_panels_forward_and_backward() {
        let panel = Panel::Keuangan;
        assert_eq!(panel.next(), Panel::Posisi);
        assert_eq!(Panel::Log.next(), Panel::Keuangan);
        assert_eq!(Panel::Keuangan.previous(), Panel::Log);
        assert_eq!(Panel::ALL.len(), 7);
    }

    #[test]
    fn key_bindings_map_to_actions() {
        assert_eq!(interpret(key(KeyCode::Tab)), UiAction::NextPanel);
        assert_eq!(interpret(key(KeyCode::BackTab)), UiAction::PreviousPanel);
        assert_eq!(interpret(key(KeyCode::Left)), UiAction::PreviousPanel);
        assert_eq!(interpret(key(KeyCode::Right)), UiAction::NextPanel);
        assert_eq!(interpret(key(KeyCode::Char('q'))), UiAction::Quit);
        assert_eq!(interpret(key(KeyCode::Char('p'))), UiAction::TogglePause);
        assert_eq!(interpret(key(KeyCode::Char('k'))), UiAction::KillSwitch);
        assert_eq!(interpret(key(KeyCode::Char('r'))), UiAction::Refresh);
        assert_eq!(interpret(key(KeyCode::Char('?'))), UiAction::ToggleHelp);
        assert_eq!(interpret(key(KeyCode::Up)), UiAction::ScrollUp);
        assert_eq!(interpret(key(KeyCode::Down)), UiAction::ScrollDown);
        assert_eq!(interpret(key(KeyCode::Char('+'))), UiAction::RiskUp);
        assert_eq!(interpret(key(KeyCode::Char('-'))), UiAction::RiskDown);
        assert_eq!(interpret(key(KeyCode::Char('c'))), UiAction::CoinRiskUp);
        assert_eq!(interpret(key(KeyCode::Char('C'))), UiAction::CoinRiskDown);
    }

    #[test]
    fn control_c_quits() {
        let event = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
        assert_eq!(interpret(event), UiAction::Quit);
    }

    #[test]
    fn unknown_key_is_ignored() {
        assert_eq!(interpret(key(KeyCode::Char('z'))), UiAction::None);
    }
}
