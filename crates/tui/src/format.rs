use chrono::{FixedOffset, Offset, TimeZone, Utc};
use rust_decimal::Decimal;

pub fn with_thousands(value: &str) -> String {
    let negative = value.starts_with('-');
    let body = value.trim_start_matches('-');
    let (integer, fraction) = match body.split_once('.') {
        Some((left, right)) => (left, Some(right)),
        None => (body, None),
    };
    let mut grouped = String::new();
    let digits: Vec<char> = integer.chars().collect();
    for (index, character) in digits.iter().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            grouped.push('.');
        }
        grouped.push(*character);
    }
    let mut result = String::new();
    if negative {
        result.push('-');
    }
    result.push_str(&grouped);
    if let Some(fraction) = fraction {
        if fraction.chars().any(|value| value != '0') {
            result.push(',');
            result.push_str(fraction);
        }
    }
    result
}

pub fn idr(value: Decimal) -> String {
    format!("Rp {}", with_thousands(&value.round_dp(0).normalize().to_string()))
}

pub fn compact_idr(value: Decimal) -> String {
    let absolute = value.abs();
    if absolute >= Decimal::from(1_000_000_000_i64) {
        format!(
            "Rp {} M",
            with_thousands(&(value / Decimal::from(1_000_000_000_i64)).round_dp(2).normalize().to_string())
        )
    } else if absolute >= Decimal::from(1_000_000_i64) {
        format!("Rp {} jt", with_thousands(&(value / Decimal::from(1_000_000_i64)).round_dp(2).normalize().to_string()))
    } else if absolute >= Decimal::from(1_000_i64) {
        format!("Rp {} rb", with_thousands(&(value / Decimal::from(1_000_i64)).round_dp(1).normalize().to_string()))
    } else {
        idr(value)
    }
}

pub fn price(value: Decimal) -> String {
    with_thousands(&value.round_dp(8).normalize().to_string())
}

pub fn quantity(value: Decimal) -> String {
    with_thousands(&value.round_dp(8).normalize().to_string())
}

pub fn decimal_short(value: Decimal, places: u32) -> String {
    with_thousands(&value.round_dp(places).normalize().to_string())
}

pub fn percent(value: Decimal) -> String {
    format!("{}%", decimal_short(value, 2))
}

pub fn signed_idr(value: Decimal) -> String {
    if value > Decimal::ZERO {
        format!("+{}", idr(value))
    } else {
        idr(value)
    }
}

pub fn signed_percent(value: Decimal) -> String {
    if value > Decimal::ZERO {
        format!("+{}%", decimal_short(value, 2))
    } else {
        format!("{}%", decimal_short(value, 2))
    }
}

pub fn clock(timestamp_ms: i64) -> String {
    let offset = FixedOffset::east_opt(7 * 3600).unwrap_or_else(|| Utc::now().fixed_offset().offset().fix());
    let seconds = timestamp_ms.div_euclid(1000);
    match offset.timestamp_opt(seconds, 0) {
        chrono::LocalResult::Single(value) => value.format("%Y-%m-%d %H:%M:%S").to_string(),
        _ => "-".to_string(),
    }
}

pub fn short_clock(timestamp_ms: i64) -> String {
    let offset = FixedOffset::east_opt(7 * 3600).unwrap_or_else(|| Utc::now().fixed_offset().offset().fix());
    let seconds = timestamp_ms.div_euclid(1000);
    match offset.timestamp_opt(seconds, 0) {
        chrono::LocalResult::Single(value) => value.format("%H:%M:%S").to_string(),
        _ => "-".to_string(),
    }
}

pub fn duration(seconds: i64) -> String {
    let total = seconds.max(0);
    let hours = total / 3600;
    let minutes = (total % 3600) / 60;
    let secs = total % 60;
    if hours > 0 {
        format!("{hours}j {minutes:02}m {secs:02}d")
    } else {
        format!("{minutes}m {secs:02}d")
    }
}

pub fn bytes(value: u64) -> String {
    let value = value as f64;
    if value >= 1_048_576.0 {
        format!("{:.1} MB", value / 1_048_576.0)
    } else if value >= 1024.0 {
        format!("{:.1} KB", value / 1024.0)
    } else {
        format!("{value:.0} B")
    }
}

pub fn truncate(text: &str, width: usize) -> String {
    if width == 0 {
        return String::new();
    }
    let characters: Vec<char> = text.chars().collect();
    if characters.len() <= width {
        text.to_string()
    } else if width <= 1 {
        "…".to_string()
    } else {
        let mut result: String = characters[..width - 1].iter().collect();
        result.push('…');
        result
    }
}

pub fn resample(values: &[(i64, Decimal)], target: usize) -> Vec<u64> {
    if values.is_empty() || target == 0 {
        return Vec::new();
    }
    let mut points = Vec::with_capacity(target);
    let step = (values.len() as f64 / target as f64).max(1.0);
    let mut index = 0.0_f64;
    while points.len() < target && (index as usize) < values.len() {
        let value = values[index as usize].1;
        points.push(value.round_dp(0).to_string().parse::<u64>().unwrap_or(0));
        index += step;
    }
    points
}

pub fn sparkline_bounds(values: &[u64]) -> (u64, u64) {
    if values.is_empty() {
        return (0, 1);
    }
    let minimum = *values.iter().min().unwrap_or(&0);
    let maximum = *values.iter().max().unwrap_or(&1);
    if minimum == maximum {
        return (minimum.saturating_sub(1), maximum + 1);
    }
    (minimum, maximum)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thousands_separator_uses_indonesian_style() {
        assert_eq!(with_thousands("1000000"), "1.000.000");
        assert_eq!(with_thousands("-1234.5"), "-1.234,5");
        assert_eq!(with_thousands("999"), "999");
        assert_eq!(with_thousands("1000"), "1.000");
    }

    #[test]
    fn idr_and_compact_formats_are_readable() {
        assert_eq!(idr(Decimal::from(10_000_000)), "Rp 10.000.000");
        assert_eq!(compact_idr(Decimal::from(2_500_000_000_i64)), "Rp 2,5 M");
        assert_eq!(compact_idr(Decimal::from(1_500_000)), "Rp 1,5 jt");
        assert_eq!(compact_idr(Decimal::from(25_000)), "Rp 25 rb");
    }

    #[test]
    fn signed_helpers_add_plus_for_gains() {
        assert_eq!(signed_idr(Decimal::from(5000)), "+Rp 5.000");
        assert_eq!(signed_idr(Decimal::from(-5000)), "Rp -5.000");
        assert_eq!(signed_percent(Decimal::new(125, 2)), "+1,25%");
    }

    #[test]
    fn clock_uses_jakarta_offset() {
        assert_eq!(clock(0), "1970-01-01 07:00:00");
        assert_eq!(short_clock(0), "07:00:00");
    }

    #[test]
    fn duration_and_bytes_are_human_readable() {
        assert_eq!(duration(3_725), "1j 02m 05d");
        assert_eq!(duration(125), "2m 05d");
        assert_eq!(bytes(2048), "2.0 KB");
        assert_eq!(bytes(512), "512 B");
    }

    #[test]
    fn truncate_keeps_width_limit() {
        assert_eq!(truncate("abcdef", 4), "abc…");
        assert_eq!(truncate("abc", 6), "abc");
        assert_eq!(truncate("abc", 0), "");
    }

    #[test]
    fn resample_reduces_points() {
        let values: Vec<(i64, Decimal)> = (0..100).map(|index| (index, Decimal::from(index))).collect();
        let points = resample(&values, 10);
        assert_eq!(points.len(), 10);
        assert_eq!(points[0], 0);
    }
}
