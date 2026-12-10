use std::fmt;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::error::StorageError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Mode {
    Paper,
    Live,
    Backtest,
}

impl Mode {
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Paper => "paper",
            Mode::Live => "live",
            Mode::Backtest => "backtest",
        }
    }

    pub fn badge(self) -> &'static str {
        match self {
            Mode::Paper => "PAPER",
            Mode::Live => "LIVE",
            Mode::Backtest => "BACKTEST",
        }
    }

    pub fn path_in(self, directory: &Path) -> PathBuf {
        directory.join(format!("{}.db", self.as_str()))
    }

    pub fn is_live(self) -> bool {
        matches!(self, Mode::Live)
    }
}

impl fmt::Display for Mode {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl FromStr for Mode {
    type Err = StorageError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.to_ascii_lowercase().as_str() {
            "paper" => Ok(Mode::Paper),
            "live" => Ok(Mode::Live),
            "backtest" => Ok(Mode::Backtest),
            other => Err(StorageError::NotFound(format!("mode tidak dikenal: {other}"))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn database_paths_are_separated_per_mode() {
        let directory = Path::new("/tmp/data");
        assert_eq!(Mode::Paper.path_in(directory), PathBuf::from("/tmp/data/paper.db"));
        assert_eq!(Mode::Live.path_in(directory), PathBuf::from("/tmp/data/live.db"));
        assert_eq!(Mode::Backtest.path_in(directory), PathBuf::from("/tmp/data/backtest.db"));
    }

    #[test]
    fn badges_match_dashboard_requirements() {
        assert_eq!(Mode::Paper.badge(), "PAPER");
        assert_eq!(Mode::Live.badge(), "LIVE");
        assert_eq!(Mode::Backtest.badge(), "BACKTEST");
        assert!(Mode::Live.is_live());
    }

    #[test]
    fn parsing_round_trips() {
        for mode in [Mode::Paper, Mode::Live, Mode::Backtest] {
            assert_eq!(mode.as_str().parse::<Mode>().expect("parse"), mode);
        }
        assert!("tidak".parse::<Mode>().is_err());
    }
}
