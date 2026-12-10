use std::str::FromStr;

use indodax_smc::Bias;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::error::StorageError;
use crate::mode::Mode;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PositionStatus {
    Open,
    Closed,
}

impl PositionStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            PositionStatus::Open => "OPEN",
            PositionStatus::Closed => "CLOSED",
        }
    }
}

impl FromStr for PositionStatus {
    type Err = StorageError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.to_ascii_uppercase().as_str() {
            "OPEN" => Ok(PositionStatus::Open),
            "CLOSED" => Ok(PositionStatus::Closed),
            other => Err(StorageError::Corrupt(format!("status posisi tidak dikenal: {other}"))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PositionRecord {
    pub id: i64,
    pub pair: String,
    pub status: PositionStatus,
    pub entry_price: Decimal,
    pub quantity: Decimal,
    pub remaining_quantity: Decimal,
    pub stop_price: Decimal,
    pub take_profit: Decimal,
    pub initial_stop: Decimal,
    pub opened_at: i64,
    pub closed_at: Option<i64>,
    pub exit_price: Option<Decimal>,
    pub realized_pnl_idr: Decimal,
    pub fees_idr: Decimal,
    pub risk_idr: Decimal,
    pub risk_percent: Decimal,
    pub order_block_key: Option<String>,
    pub entry_order_id: Option<String>,
    pub exit_order_id: Option<String>,
    pub max_price: Decimal,
    pub trailing_active: bool,
    pub partial_taken: bool,
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NewPosition {
    pub pair: String,
    pub entry_price: Decimal,
    pub quantity: Decimal,
    pub stop_price: Decimal,
    pub take_profit: Decimal,
    pub risk_idr: Decimal,
    pub risk_percent: Decimal,
    pub order_block_key: Option<String>,
    pub entry_order_id: Option<String>,
    pub opened_at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OrderRecord {
    pub id: i64,
    pub pair: String,
    pub client_order_id: String,
    pub exchange_order_id: Option<String>,
    pub side: String,
    pub order_type: String,
    pub price: Option<Decimal>,
    pub quantity: Option<Decimal>,
    pub quote_quantity: Option<Decimal>,
    pub status: String,
    pub purpose: String,
    pub position_id: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NewOrder {
    pub pair: String,
    pub client_order_id: String,
    pub side: String,
    pub order_type: String,
    pub price: Option<Decimal>,
    pub quantity: Option<Decimal>,
    pub quote_quantity: Option<Decimal>,
    pub status: String,
    pub purpose: String,
    pub position_id: Option<i64>,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FillRecord {
    pub id: i64,
    pub pair: String,
    pub order_id: String,
    pub trade_id: Option<String>,
    pub price: Decimal,
    pub quantity: Decimal,
    pub quote_quantity: Decimal,
    pub fee_idr: Decimal,
    pub fee_asset: Option<String>,
    pub is_maker: bool,
    pub position_id: Option<i64>,
    pub filled_at: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NewFill {
    pub pair: String,
    pub order_id: String,
    pub trade_id: Option<String>,
    pub price: Decimal,
    pub quantity: Decimal,
    pub quote_quantity: Decimal,
    pub fee_idr: Decimal,
    pub fee_asset: Option<String>,
    pub is_maker: bool,
    pub position_id: Option<i64>,
    pub filled_at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EquitySnapshot {
    pub id: i64,
    pub at: i64,
    pub equity_idr: Decimal,
    pub free_idr: Decimal,
    pub locked_idr: Decimal,
    pub position_value_idr: Decimal,
    pub unrealized_pnl_idr: Decimal,
    pub realized_today_idr: Decimal,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SignalRecord {
    pub id: i64,
    pub pair: String,
    pub timeframe: String,
    pub kind: String,
    pub direction: String,
    pub level: Decimal,
    pub price: Decimal,
    pub at: i64,
    pub order_block_key: Option<String>,
    pub payload: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OrderBlockRecord {
    pub id: i64,
    pub pair: String,
    pub bias: String,
    pub internal: bool,
    pub top: Decimal,
    pub bottom: Decimal,
    pub bar_time: i64,
    pub confirmed_time: i64,
    pub active: bool,
    pub mitigated_time: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JournalRecord {
    pub id: i64,
    pub at: i64,
    pub level: String,
    pub category: String,
    pub pair: Option<String>,
    pub message: String,
    pub context: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FeeRecord {
    pub id: i64,
    pub pair: String,
    pub order_id: String,
    pub trade_id: Option<String>,
    pub kind: String,
    pub taker: bool,
    pub amount_idr: Decimal,
    pub at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DailyPnlRecord {
    pub date: String,
    pub realized_idr: Decimal,
    pub fees_idr: Decimal,
    pub trades: i64,
    pub equity_start_idr: Decimal,
    pub equity_end_idr: Decimal,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RealizedSummary {
    pub today_idr: Decimal,
    pub week_idr: Decimal,
    pub month_idr: Decimal,
    pub total_idr: Decimal,
    pub total_fees_idr: Decimal,
    pub trades: i64,
}

impl RealizedSummary {
    pub fn net_total(&self) -> Decimal {
        self.total_idr - self.total_fees_idr
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BacktestRunRecord {
    pub id: i64,
    pub created_at: i64,
    pub started_at: i64,
    pub finished_at: Option<i64>,
    pub symbols: String,
    pub start_time: i64,
    pub end_time: i64,
    pub initial_equity_idr: Decimal,
    pub final_equity_idr: Decimal,
    pub trades: i64,
    pub config_snapshot: String,
    pub stats_json: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NewBacktestRun {
    pub created_at: i64,
    pub started_at: i64,
    pub symbols: String,
    pub start_time: i64,
    pub end_time: i64,
    pub initial_equity_idr: Decimal,
    pub config_snapshot: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BacktestTradeRecord {
    pub id: i64,
    pub run_id: i64,
    pub pair: String,
    pub entry_time: i64,
    pub exit_time: i64,
    pub entry_price: Decimal,
    pub exit_price: Decimal,
    pub quantity: Decimal,
    pub pnl_idr: Decimal,
    pub r_multiple: Decimal,
    pub fees_idr: Decimal,
    pub exit_reason: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BotStateEntry {
    pub key: String,
    pub value: String,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TradeCompletion {
    pub mode: Mode,
    pub pair: String,
    pub pnl_idr: Decimal,
    pub fees_idr: Decimal,
    pub r_multiple: Decimal,
    pub closed_at: i64,
    pub exit_reason: String,
}

pub fn bias_label(bias: Bias) -> &'static str {
    match bias {
        Bias::Bullish => "BULLISH",
        Bias::Bearish => "BEARISH",
        Bias::Neutral => "NEUTRAL",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn realized_summary_net_subtracts_fees() {
        let summary = RealizedSummary {
            today_idr: Decimal::from(10),
            ..RealizedSummary { total_idr: Decimal::from(100), total_fees_idr: Decimal::from(5), ..Default::default() }
        };
        assert_eq!(summary.net_total(), Decimal::from(95));
    }

    #[test]
    fn status_parsing_is_case_insensitive() {
        assert_eq!("open".parse::<PositionStatus>().expect("parse"), PositionStatus::Open);
        assert!("lainnya".parse::<PositionStatus>().is_err());
    }
}
