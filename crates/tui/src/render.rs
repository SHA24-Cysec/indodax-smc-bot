use indodax_engine::{PerformanceStats, SharedState};
use indodax_smc::Bias;
use indodax_storage::Mode;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Cell, Clear, Gauge, Paragraph, Row, Sparkline, Table, Wrap};
use ratatui::Frame;
use rust_decimal::Decimal;

use crate::format;
use crate::keys::Panel;

pub const ACCENT: Color = Color::Rgb(120, 220, 190);
pub const MUTED: Color = Color::Rgb(130, 140, 150);
pub const POSITIVE: Color = Color::Rgb(120, 220, 140);
pub const NEGATIVE: Color = Color::Rgb(240, 120, 120);
pub const WARNING: Color = Color::Rgb(245, 200, 90);

pub struct View<'a> {
    pub state: &'a SharedState,
    pub panel: Panel,
    pub scroll: usize,
    pub selection: usize,
    pub show_help: bool,
    pub now_ms: i64,
    pub message: Option<&'a str>,
}

fn signed_style(value: Decimal) -> Style {
    match value.cmp(&Decimal::ZERO) {
        std::cmp::Ordering::Greater => Style::default().fg(POSITIVE),
        std::cmp::Ordering::Less => Style::default().fg(NEGATIVE),
        std::cmp::Ordering::Equal => Style::default().fg(MUTED),
    }
}

fn bias_color(bias: Bias) -> Color {
    if bias.is_bullish() {
        POSITIVE
    } else if bias.is_bearish() {
        NEGATIVE
    } else {
        MUTED
    }
}

fn label_line(label: &str, value: String, style: Style) -> Line<'static> {
    Line::from(vec![Span::styled(format!("{label:<16}"), Style::default().fg(MUTED)), Span::styled(value, style)])
}

fn panel_block(title: &str, focused: bool) -> Block<'static> {
    let style = if focused { Style::default().fg(ACCENT) } else { Style::default().fg(MUTED) };
    Block::bordered().border_style(style).title(Span::styled(format!(" {title} "), style))
}

pub fn draw(frame: &mut Frame<'_>, view: &View<'_>) {
    let area = frame.area();
    let vertical = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(3), Constraint::Min(12), Constraint::Length(8), Constraint::Length(9)])
        .split(area);
    draw_header(frame, view, vertical[0]);

    let columns = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(32), Constraint::Percentage(38), Constraint::Percentage(30)])
        .split(vertical[1]);
    let left = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Percentage(46), Constraint::Percentage(54)])
        .split(columns[0]);
    let center = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Percentage(55), Constraint::Percentage(45)])
        .split(columns[1]);
    let right = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Percentage(55), Constraint::Percentage(45)])
        .split(columns[2]);

    draw_finance(frame, view, left[0]);
    draw_scanner(frame, view, left[1]);
    draw_positions(frame, view, center[0]);
    draw_orders(frame, view, center[1]);
    draw_statistics(frame, view, right[0]);
    draw_pair_statistics(frame, view, right[1]);
    draw_charts(frame, view, vertical[2]);
    draw_log(frame, view, vertical[3]);

    if view.show_help {
        draw_help(frame, area);
    }
}

fn draw_header(frame: &mut Frame<'_>, view: &View<'_>, area: Rect) {
    let state = view.state;
    let mode = state.system.mode.unwrap_or(Mode::Paper);
    let mode_style = if mode.is_live() {
        Style::default().fg(Color::Black).bg(Color::Rgb(230, 90, 90)).add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(Color::Black).bg(ACCENT).add_modifier(Modifier::BOLD)
    };
    let status = if state.system.kill_switch {
        Span::styled(" KILL SWITCH ", Style::default().fg(Color::Black).bg(Color::Rgb(230, 90, 90)))
    } else if state.system.paused {
        Span::styled(" DIJEDA ", Style::default().fg(Color::Black).bg(WARNING))
    } else {
        Span::styled(" AKTIF ", Style::default().fg(Color::Black).bg(POSITIVE))
    };
    let line1 = Line::from(vec![
        Span::styled(" INDO SMC BOT ", Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)),
        Span::styled(format!(" {} ", mode.badge()), mode_style),
        Span::raw("  "),
        status,
        Span::raw("  "),
        Span::styled(format::clock(view.now_ms), Style::default().fg(Color::White)),
        Span::styled(
            format!("  aktif {}", format::duration(state.uptime_seconds(view.now_ms))),
            Style::default().fg(MUTED),
        ),
    ]);
    let meter = &state.system.meter;
    let line2 = Line::from(vec![
        Span::styled(" WS pasar ", Style::default().fg(MUTED)),
        Span::styled(format::truncate(&state.system.market_stream, 26), Style::default().fg(Color::White)),
        Span::styled("  WS privat ", Style::default().fg(MUTED)),
        Span::styled(format::truncate(&state.system.private_stream, 22), Style::default().fg(Color::White)),
        Span::styled("  latensi ", Style::default().fg(MUTED)),
        Span::styled(format!("{} ms", state.system.api_latency_ms), Style::default().fg(Color::White)),
        Span::styled("  bandwidth ", Style::default().fg(MUTED)),
        Span::styled(
            format!("masuk {} keluar {}", format::bytes(meter.bytes_in), format::bytes(meter.bytes_out)),
            Style::default().fg(Color::White),
        ),
        Span::styled("  permintaan/menit ", Style::default().fg(MUTED)),
        Span::styled(format!("{}", meter.requests_last_minute), Style::default().fg(Color::White)),
    ]);
    let warning = state
        .system
        .warnings
        .last()
        .or(state.system.last_error.as_ref())
        .map(|value| format::truncate(value, 130))
        .unwrap_or_else(|| "tidak ada peringatan".to_string());
    let line3 = Line::from(vec![
        Span::styled(" risiko global ", Style::default().fg(MUTED)),
        Span::styled(
            format::percent(state.system.risk_percent),
            Style::default().fg(if state.system.risk_percent > Decimal::from(2) { WARNING } else { ACCENT }),
        ),
        Span::styled("  risiko terbuka ", Style::default().fg(MUTED)),
        Span::styled(format::percent(state.account.open_risk_percent), Style::default().fg(Color::White)),
        Span::styled("  catatan ", Style::default().fg(MUTED)),
        Span::styled(warning, Style::default().fg(if state.system.warnings.is_empty() { MUTED } else { WARNING })),
        Span::styled(
            view.message.map(|value| format!("  {}", format::truncate(value, 40))).unwrap_or_default(),
            Style::default().fg(ACCENT),
        ),
    ]);
    let block = Block::bordered().border_style(Style::default().fg(ACCENT));
    frame.render_widget(Paragraph::new(vec![line1, line2, line3]).block(block), area);
}

fn draw_finance(frame: &mut Frame<'_>, view: &View<'_>, area: Rect) {
    let account = &view.state.account;
    let focused = view.panel == Panel::Keuangan;
    let lines = vec![
        label_line(
            "Ekuitas",
            format::idr(account.equity_idr),
            Style::default().fg(Color::White).add_modifier(Modifier::BOLD),
        ),
        label_line("Saldo bebas", format::idr(account.free_idr), Style::default().fg(Color::White)),
        label_line("Terkunci", format::idr(account.locked_idr), Style::default().fg(MUTED)),
        label_line("Nilai posisi", format::idr(account.position_value_idr), Style::default().fg(Color::White)),
        label_line(
            "Belum terealisasi",
            format::signed_idr(account.unrealized_pnl_idr),
            signed_style(account.unrealized_pnl_idr),
        ),
        label_line(
            "Hari ini",
            format::signed_idr(account.realized.today_idr),
            signed_style(account.realized.today_idr),
        ),
        label_line(
            "Minggu ini",
            format::signed_idr(account.realized.week_idr),
            signed_style(account.realized.week_idr),
        ),
        label_line(
            "Bulan ini",
            format::signed_idr(account.realized.month_idr),
            signed_style(account.realized.month_idr),
        ),
        label_line(
            "Total bersih",
            format::signed_idr(account.realized.total_idr),
            signed_style(account.realized.total_idr),
        ),
        label_line("Total fee", format::idr(account.total_fees_idr), Style::default().fg(WARNING)),
        label_line("Risiko terbuka", format::idr(account.open_risk_idr), Style::default().fg(Color::White)),
        label_line("Jumlah transaksi", format!("{}", account.realized.trades), Style::default().fg(Color::White)),
    ];
    frame.render_widget(Paragraph::new(lines).block(panel_block("Keuangan", focused)).wrap(Wrap { trim: true }), area);
}

fn draw_scanner(frame: &mut Frame<'_>, view: &View<'_>, area: Rect) {
    let focused = view.panel == Panel::Pemindai;
    let rows_data = &view.state.scanner;
    let bias_header = view
        .state
        .config_snapshot
        .get("timeframe")
        .map(|value| format!("BIAS {value}"))
        .unwrap_or_else(|| "BIAS".to_string());
    let header = Row::new(vec!["#", "PAIR", "HARGA", "VOL 24J", bias_header.as_str(), "STRUKTUR", "STATUS"])
        .style(Style::default().fg(MUTED).add_modifier(Modifier::BOLD));
    let mut rows: Vec<Row<'_>> = Vec::new();
    let offset = view.scroll.min(rows_data.len().saturating_sub(1));
    for (index, item) in rows_data.iter().enumerate().skip(offset).take(area.height.saturating_sub(2) as usize) {
        let marker = if item.has_position { Span::styled("*", Style::default().fg(ACCENT)) } else { Span::raw(" ") };
        let bias = Span::styled(item.bias.label().to_string(), Style::default().fg(bias_color(item.bias)));
        let distance = item.distance_percent.map(format::percent).unwrap_or_else(|| "-".to_string());
        rows.push(Row::new(vec![
            Cell::from(Span::styled(
                format!("{}{}", item.rank, if index == view.selection { ">" } else { " " }),
                Style::default().fg(MUTED),
            )),
            Cell::from(Line::from(vec![marker, Span::raw(item.pair.to_ascii_uppercase())])),
            Cell::from(format::price(item.last_price)),
            Cell::from(format::compact_idr(item.volume_idr_24h)),
            Cell::from(bias),
            Cell::from(format!("{} ({})", format::truncate(&item.structure, 14), distance)),
            Cell::from(Span::styled(format::truncate(&item.status, 16), Style::default().fg(ACCENT))),
        ]));
    }
    let table = Table::new(
        rows,
        [
            Constraint::Length(3),
            Constraint::Length(10),
            Constraint::Length(11),
            Constraint::Length(9),
            Constraint::Length(8),
            Constraint::Length(20),
            Constraint::Min(10),
        ],
    )
    .header(header)
    .block(panel_block(&format!("Pemindai ({})", rows_data.len()), focused));
    frame.render_widget(table, area);
}

fn draw_positions(frame: &mut Frame<'_>, view: &View<'_>, area: Rect) {
    let focused = view.panel == Panel::Posisi;
    let positions = &view.state.positions;
    let header = Row::new(vec!["PAIR", "QTY", "ENTRY", "LAST", "SL", "TP", "PNL", "R"])
        .style(Style::default().fg(MUTED).add_modifier(Modifier::BOLD));
    let rows: Vec<Row<'_>> = positions
        .iter()
        .map(|position| {
            Row::new(vec![
                Cell::from(position.pair.to_ascii_uppercase()),
                Cell::from(format::quantity(position.quantity)),
                Cell::from(format::price(position.entry_price)),
                Cell::from(format::price(position.last_price)),
                Cell::from(format::price(position.stop_price)),
                Cell::from(format::price(position.take_profit)),
                Cell::from(Span::styled(format::signed_idr(position.pnl_idr), signed_style(position.pnl_idr))),
                Cell::from(Span::styled(
                    format::decimal_short(position.r_multiple, 2),
                    signed_style(position.r_multiple),
                )),
            ])
        })
        .collect();
    let title = if positions.is_empty() {
        "Posisi terbuka (kosong)".to_string()
    } else {
        format!("Posisi terbuka ({})", positions.len())
    };
    let table = Table::new(
        rows,
        [
            Constraint::Length(9),
            Constraint::Length(10),
            Constraint::Length(11),
            Constraint::Length(11),
            Constraint::Length(11),
            Constraint::Length(11),
            Constraint::Length(13),
            Constraint::Length(6),
        ],
    )
    .header(header)
    .block(panel_block(&title, focused));
    frame.render_widget(table, area);
}

fn draw_orders(frame: &mut Frame<'_>, view: &View<'_>, area: Rect) {
    let focused = view.panel == Panel::Order;
    let split = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(5), Constraint::Min(3)])
        .split(area);
    let header = Row::new(vec!["PAIR", "ID", "TIPE", "HARGA", "QTY", "STATUS"])
        .style(Style::default().fg(MUTED).add_modifier(Modifier::BOLD));
    let rows: Vec<Row<'_>> = view
        .state
        .orders
        .iter()
        .take(3)
        .map(|order| {
            Row::new(vec![
                Cell::from(order.pair.to_ascii_uppercase()),
                Cell::from(format::truncate(&order.client_order_id, 22)),
                Cell::from(order.order_type.clone()),
                Cell::from(order.price.map(format::price).unwrap_or_else(|| "pasar".to_string())),
                Cell::from(order.quantity.map(format::quantity).unwrap_or_else(|| "-".to_string())),
                Cell::from(Span::styled(order.status.clone(), Style::default().fg(WARNING))),
            ])
        })
        .collect();
    let table = Table::new(
        rows,
        [
            Constraint::Length(9),
            Constraint::Length(24),
            Constraint::Length(7),
            Constraint::Length(12),
            Constraint::Length(11),
            Constraint::Min(8),
        ],
    )
    .header(header)
    .block(panel_block(&format!("Order aktif ({})", view.state.orders.len()), focused));
    frame.render_widget(table, split[0]);

    let lines: Vec<Line<'_>> = view
        .state
        .trades
        .iter()
        .rev()
        .take(split[1].height.saturating_sub(2) as usize)
        .map(|trade| {
            Line::from(vec![
                Span::styled(format!("{} ", format::short_clock(trade.at)), Style::default().fg(MUTED)),
                Span::styled(format!("{:<9}", trade.pair.to_ascii_uppercase()), Style::default().fg(Color::White)),
                Span::styled(format!("{} ", format::truncate(&trade.reason, 18)), Style::default().fg(ACCENT)),
                Span::styled(
                    format!("{} x {} ", format::price(trade.price), format::quantity(trade.quantity)),
                    Style::default().fg(Color::White),
                ),
                Span::styled(
                    format!("fee {}", format::idr(trade.fee_idr)),
                    Style::default().fg(if trade.is_maker { MUTED } else { WARNING }),
                ),
            ])
        })
        .collect();
    frame.render_widget(Paragraph::new(lines).block(panel_block("Transaksi terakhir", false)), split[1]);
}

fn performance_lines(stats: &PerformanceStats) -> Vec<Line<'static>> {
    let profit_factor = if stats.profit_factor.is_infinite() {
        "tak terhingga".to_string()
    } else {
        format!("{:.2}", stats.profit_factor)
    };
    vec![
        label_line("Transaksi", format!("{}", stats.trades), Style::default().fg(Color::White)),
        label_line("Menang / kalah", format!("{} / {}", stats.wins, stats.losses), Style::default().fg(Color::White)),
        label_line("Rasio menang", format!("{:.2}%", stats.win_rate), Style::default().fg(ACCENT)),
        label_line("Profit factor", profit_factor, Style::default().fg(ACCENT)),
        label_line("Ekspektasi", format::signed_idr(stats.expectancy_idr), signed_style(stats.expectancy_idr)),
        label_line("Rata-rata R", format!("{:.2}", stats.average_r), Style::default().fg(Color::White)),
        label_line("Laba kotor", format::idr(stats.gross_profit), Style::default().fg(POSITIVE)),
        label_line("Rugi kotor", format::idr(stats.gross_loss), Style::default().fg(NEGATIVE)),
        label_line("Drawdown maks", format::idr(stats.max_drawdown_idr), Style::default().fg(NEGATIVE)),
        label_line("Drawdown %", format!("{:.2}%", stats.max_drawdown_percent), Style::default().fg(NEGATIVE)),
        label_line("Sharpe", format!("{:.2}", stats.sharpe), Style::default().fg(Color::White)),
        label_line("Total fee", format::idr(stats.total_fees_idr), Style::default().fg(WARNING)),
    ]
}

fn draw_statistics(frame: &mut Frame<'_>, view: &View<'_>, area: Rect) {
    let focused = view.panel == Panel::Statistik;
    frame.render_widget(
        Paragraph::new(performance_lines(&view.state.stats))
            .block(panel_block("Statistik performa", focused))
            .wrap(Wrap { trim: true }),
        area,
    );
}

fn draw_pair_statistics(frame: &mut Frame<'_>, view: &View<'_>, area: Rect) {
    let header = Row::new(vec!["PAIR", "N", "MENANG", "PF", "PNL"])
        .style(Style::default().fg(MUTED).add_modifier(Modifier::BOLD));
    let rows: Vec<Row<'_>> = view
        .state
        .per_pair
        .iter()
        .take(area.height.saturating_sub(2) as usize)
        .map(|(pair, stats)| {
            Row::new(vec![
                Cell::from(pair.clone()),
                Cell::from(format!("{}", stats.trades)),
                Cell::from(format!("{:.1}%", stats.win_rate)),
                Cell::from(if stats.profit_factor.is_infinite() {
                    "∞".to_string()
                } else {
                    format!("{:.2}", stats.profit_factor)
                }),
                Cell::from(Span::styled(format::compact_idr(stats.net_pnl_idr), signed_style(stats.net_pnl_idr))),
            ])
        })
        .collect();
    let table = Table::new(
        rows,
        [
            Constraint::Length(9),
            Constraint::Length(4),
            Constraint::Length(8),
            Constraint::Length(6),
            Constraint::Min(10),
        ],
    )
    .header(header)
    .block(panel_block("Per pair", false));
    frame.render_widget(table, area);
}

fn draw_charts(frame: &mut Frame<'_>, view: &View<'_>, area: Rect) {
    let focused = view.panel == Panel::Grafik;
    let split = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(65), Constraint::Percentage(35)])
        .split(area);

    let equity_points = format::resample(&view.state.equity_curve, split[0].width.saturating_sub(2) as usize);
    let (minimum, maximum) = format::sparkline_bounds(&equity_points);
    let equity_title = format!(
        "Ekuitas  min {}  maks {}  terakhir {}",
        format::compact_idr(Decimal::from(minimum)),
        format::compact_idr(Decimal::from(maximum)),
        view.state.equity_curve.last().map(|value| format::compact_idr(value.1)).unwrap_or_else(|| "-".to_string())
    );
    frame.render_widget(
        Sparkline::default()
            .block(panel_block(&equity_title, focused))
            .data(&equity_points)
            .max(maximum.max(1))
            .style(Style::default().fg(ACCENT)),
        split[0],
    );

    let drawdown_values: Vec<(i64, Decimal)> =
        view.state.drawdown_curve.iter().map(|(at, value)| (*at, *value)).collect();
    let drawdown_points = format::resample(&drawdown_values, split[1].width.saturating_sub(2) as usize);
    let (_, drawdown_max) = format::sparkline_bounds(&drawdown_points);
    let months: Vec<String> = view
        .state
        .monthly
        .iter()
        .rev()
        .take(3)
        .map(|(key, value)| format!("{key} {}", format::signed_idr(*value)))
        .collect();
    let title =
        if months.is_empty() { "Drawdown".to_string() } else { format!("Drawdown  bulan {}", months.join("  ")) };
    frame.render_widget(
        Sparkline::default()
            .block(panel_block(&title, false))
            .data(&drawdown_points)
            .max(drawdown_max.max(1))
            .style(Style::default().fg(NEGATIVE)),
        split[1],
    );
}

fn draw_log(frame: &mut Frame<'_>, view: &View<'_>, area: Rect) {
    let focused = view.panel == Panel::Log;
    let meter = &view.state.system.meter;
    let quota = Gauge::default()
        .block(panel_block("Log dan bandwidth", focused))
        .gauge_style(Style::default().fg(ACCENT))
        .ratio((view.state.system.rate_limit_usage / 100.0).clamp(0.0, 1.0))
        .label(format!(
            "kuota {:.0}%  masuk {}  keluar {}  permintaan {}",
            view.state.system.rate_limit_usage,
            format::bytes(meter.bytes_in),
            format::bytes(meter.bytes_out),
            meter.requests
        ));
    let split = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(3), Constraint::Min(3)])
        .split(area);
    frame.render_widget(quota, split[0]);

    let limit = split[1].height.saturating_sub(2) as usize;
    let entries = &view.state.journal;
    let offset = view.scroll.min(entries.len().saturating_sub(1));
    let start = entries.len().saturating_sub(offset + limit);
    let lines: Vec<Line<'_>> = entries
        .iter()
        .skip(start)
        .take(limit)
        .map(|entry| {
            let color = match entry.level.as_str() {
                "ERROR" => NEGATIVE,
                "WARN" => WARNING,
                _ => MUTED,
            };
            Line::from(vec![
                Span::styled(format!("{} ", format::short_clock(entry.at)), Style::default().fg(MUTED)),
                Span::styled(format!("{:<5} ", entry.level), Style::default().fg(color)),
                Span::styled(format!("{:<12} ", format::truncate(&entry.category, 12)), Style::default().fg(ACCENT)),
                Span::styled(
                    entry.pair.as_ref().map(|pair| format!("{:<8} ", pair.to_ascii_uppercase())).unwrap_or_default(),
                    Style::default().fg(Color::White),
                ),
                Span::raw(format::truncate(&entry.message, split[1].width.saturating_sub(40) as usize)),
            ])
        })
        .collect();
    frame.render_widget(Paragraph::new(lines), split[1]);
}

fn draw_help(frame: &mut Frame<'_>, area: Rect) {
    let width = area.width.min(70);
    let height = 20.min(area.height);
    let popup = Rect {
        x: area.x + (area.width.saturating_sub(width)) / 2,
        y: area.y + (area.height.saturating_sub(height)) / 2,
        width,
        height,
    };
    frame.render_widget(Clear, popup);
    let lines = vec![
        Line::from(Span::styled("Tombol pintas", Style::default().fg(ACCENT).add_modifier(Modifier::BOLD))),
        Line::from("Tab, panah kiri/kanan   pindah panel"),
        Line::from("Panah atas/bawah        gulir panel"),
        Line::from("n / m                   pilih pair pada pemindai"),
        Line::from("+ / -                   ubah risiko global 0,25%"),
        Line::from("c / C                   ubah risiko pair 0,25%"),
        Line::from("p                       jeda atau lanjutkan bot"),
        Line::from("k                       kill switch dan batalkan order"),
        Line::from("r                       paksa muat ulang data pasar"),
        Line::from("?                       tampilkan atau tutup bantuan"),
        Line::from("q                       keluar dengan rapi"),
        Line::from(""),
        Line::from(Span::styled("Bot ini hanya membuka posisi beli pada pasar spot.", Style::default().fg(WARNING))),
        Line::from(Span::styled(
            "Tidak ada jaminan keuntungan, risiko kehilangan modal nyata.",
            Style::default().fg(WARNING),
        )),
    ];
    frame.render_widget(
        Paragraph::new(lines)
            .block(Block::bordered().border_style(Style::default().fg(ACCENT)).title(" Bantuan "))
            .wrap(Wrap { trim: true }),
        popup,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signed_style_uses_direction_colors() {
        assert_eq!(signed_style(Decimal::from(10)).fg, Some(POSITIVE));
        assert_eq!(signed_style(Decimal::from(-10)).fg, Some(NEGATIVE));
        assert_eq!(signed_style(Decimal::ZERO).fg, Some(MUTED));
    }

    #[test]
    fn bias_colors_follow_direction() {
        assert_eq!(bias_color(Bias::Bullish), POSITIVE);
        assert_eq!(bias_color(Bias::Bearish), NEGATIVE);
        assert_eq!(bias_color(Bias::Neutral), MUTED);
    }
}
