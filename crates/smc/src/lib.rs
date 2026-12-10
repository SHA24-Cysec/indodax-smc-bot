pub mod candle;
pub mod config;
pub mod engine;
pub mod indicators;
pub mod types;

pub use candle::{Candle, Timeframe};
pub use config::{OrderBlockFilter, OrderBlockMitigation, SmcConfig};
pub use engine::{SmcEngine, SmcError};
pub use types::{
    BarEvents, Bias, EqualLevel, MitigatedOrderBlock, OrderBlock, PremiumDiscountZones, SmcSnapshot, StructureEvent,
    StructureKind, ZoneKind,
};

pub const ATTRIBUTION_NOTICE: &str = concat!(
    "Modul ini adalah port Rust dari indikator Smart Money Concepts [LuxAlgo] karya LuxAlgo, ",
    "https://id.tradingview.com/script/CnB3fSph-Smart-Money-Concepts-SMC-LuxAlgo/, ",
    "dilisensikan di bawah Creative Commons Attribution-NonCommercial-ShareAlike 4.0 International ",
    "(CC BY-NC-SA 4.0), https://creativecommons.org/licenses/by-nc-sa/4.0/. ",
    "Penggunaan komersial atas karya turunan ini memerlukan izin dari pemegang hak cipta asli."
);

pub const ATTRIBUTION_OWNER: &str = "LuxAlgo";
pub const ATTRIBUTION_LICENSE: &str = "CC BY-NC-SA 4.0";
pub const ATTRIBUTION_SOURCE: &str = "https://id.tradingview.com/script/CnB3fSph-Smart-Money-Concepts-SMC-LuxAlgo/";

#[cfg(test)]
mod attribution_tests {
    use super::*;

    #[test]
    fn attribution_is_present_and_complete() {
        assert!(ATTRIBUTION_NOTICE.contains("LuxAlgo"));
        assert!(ATTRIBUTION_NOTICE.contains("CC BY-NC-SA 4.0"));
        assert!(ATTRIBUTION_NOTICE.contains("creativecommons.org"));
        assert_eq!(ATTRIBUTION_OWNER, "LuxAlgo");
        assert_eq!(ATTRIBUTION_LICENSE, "CC BY-NC-SA 4.0");
        assert!(ATTRIBUTION_SOURCE.starts_with("https://"));
    }
}
