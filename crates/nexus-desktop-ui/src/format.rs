//! One home for number, money, size and time text.
//!
//! Search here before you add a formatter. Two functions below that look alike on purpose differ in what they
//! print (decimals, suffixes, rounding); each says where it is used. Merging them would change what people see,
//! so that is a design question, not a cleanup.

use std::time::Duration;

// ---------- counts ----------

/// A string of digits with thousands split: `"1234567"` as `1,234,567`.
pub fn thousands(digits: &str) -> String {
    let mut out = String::new();
    for (ix, digit) in digits.chars().enumerate() {
        if ix > 0 && (digits.len() - ix).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// A count with thousands split: `12,340`. Pages, billing and usage use it.
pub fn count(value: u64) -> String {
    thousands(&value.to_string())
}

// ---------- compact counts (tokens) ----------

/// `1.2k`, `34k`, `1.5M`: a token count at a glance. One decimal under 10k, none to 999k, then millions.
/// Used by the model line, Code's session summaries and the Agents tool facts.
pub fn compact(n: u64) -> String {
    let trim = |value: String| value.strip_suffix(".0").map(String::from).unwrap_or(value);
    match n {
        0..=999 => n.to_string(),
        1000..=999_999 => {
            let k = n as f64 / 1000.;
            format!("{}k", trim(format!("{k:.*}", usize::from(n < 10_000))))
        }
        _ => format!("{}M", trim(format!("{:.1}", n as f64 / 1_000_000.))),
    }
}

/// `850`, `1.2K`, `200K`, `1M`: capital suffixes, one decimal all the way to 999,950. Used by the Code meter and
/// the usage meter.
pub fn compact_caps(value: u64) -> String {
    let short = |value: f64, unit: &str| {
        let rounded = (value * 10.0).round() / 10.0;
        if rounded.fract() == 0.0 {
            format!("{rounded:.0}{unit}")
        } else {
            format!("{rounded:.1}{unit}")
        }
    };
    match value {
        0..1_000 => value.to_string(),
        1_000..999_950 => short(value as f64 / 1e3, "K"),
        _ => short(value as f64 / 1e6, "M"),
    }
}

/// `4.1M`, `680K`, `912`, with billions as `B`: one decimal under 100 of a unit, none above. Used by the usage
/// page's token columns.
pub fn compact_with_billions(value: u64) -> String {
    let value = value as f64;
    let (unit, suffix) = if value >= 1e9 {
        (1e9, "B")
    } else if value >= 1e6 {
        (1e6, "M")
    } else if value >= 1e3 {
        (1e3, "K")
    } else {
        return format!("{}", value.round());
    };
    let scaled = value / unit;
    if scaled >= 100. {
        format!("{}{suffix}", scaled.round())
    } else {
        let text = format!("{scaled:.1}");
        format!("{}{suffix}", text.trim_end_matches(".0"))
    }
}

/// A context window in tokens: `200K`, `1M`, `1.5M`, `–` when unknown. Whole thousands, one decimal of millions.
/// Used by the model catalog tables.
pub fn context_window(count: Option<u64>) -> String {
    match count {
        None => "–".into(),
        // One decimal at most, and none when it is zero: 1,048,576 is "1M" beside a 1,000,000 "1M", not "1.0M".
        Some(count) if count >= 1_000_000 => {
            let millions = format!("{:.1}", count as f64 / 1_000_000.);
            format!("{}M", millions.strip_suffix(".0").unwrap_or(&millions))
        }
        Some(count) if count >= 1_000 => format!("{}K", count / 1_000),
        Some(count) => count.to_string(),
    }
}

// ---------- money ----------

/// Cents when they say it all, else four places, six under a cent; thousands split (`$1,234.50`, `-$3.00`).
/// Whole-cent amounts print as Rust rounds them. Used by the model line and its callers.
pub fn usd(value: f64) -> String {
    let abs = value.abs();
    if abs == 0. {
        return "$0.00".into();
    }
    if abs >= 100. || (value * 100. - (value * 100.).round()).abs() < 1e-9 {
        let fixed = format!("{abs:.2}");
        let (whole, cents) = fixed.split_once('.').unwrap_or((&fixed, "00"));
        return format!("{}${}.{cents}", if value < 0. { "-" } else { "" }, thousands(whole));
    }
    if abs >= 0.01 {
        format!("${value:.4}")
    } else {
        format!("${value:.6}")
    }
}

/// As [`usd`], but the cents of an amount of $100 or more are rounded half away from zero (so `100.925` is
/// `$100.93`, where [`usd`] prints `$100.92`). Used by the Code meter card.
pub fn usd_rounded_cents(value: f64) -> String {
    let abs = value.abs();
    if abs == 0.0 {
        return "$0.00".into();
    }
    if abs >= 100.0 || (value * 100.0 - (value * 100.0).round()).abs() < 1e-9 {
        let cents = (value * 100.0).round() as i64;
        let sign = if value < 0.0 { "-" } else { "" };
        return format!(
            "{sign}${}.{:02}",
            thousands(&(cents / 100).abs().to_string()),
            (cents % 100).abs()
        );
    }
    if abs >= 0.01 {
        format!("${value:.4}")
    } else {
        format!("${value:.6}")
    }
}

/// As [`usd`], but the thousands are not split (`$1234.50`) and a minus sign follows the dollar sign (`$-3.00`).
/// Used by Code's session and subagent costs.
pub fn usd_ungrouped(value: f64) -> String {
    let abs = value.abs();
    if abs == 0. {
        "$0.00".into()
    } else if abs >= 100. || (value * 100. - (value * 100.).round()).abs() < 1e-9 {
        format!("${value:.2}")
    } else if abs >= 0.01 {
        format!("${value:.4}")
    } else {
        format!("${value:.6}")
    }
}

/// Always two places (`$3.10`), whatever the size. Used by the Agents tool rows.
pub fn usd_flat(value: f64) -> String {
    format!("${value:.2}")
}

/// A price per million tokens: `$3`, `$0.15`, `$0.075`, `–` when there is none. Trailing zeros are dropped.
/// Used by the model catalog tables.
pub fn usd_per_million(price: Option<f64>) -> String {
    match price {
        None => "–".into(),
        Some(0.) => "$0".into(),
        Some(price) if price >= 10. || price.fract() == 0. => format!("${price:.0}"),
        Some(price) if price >= 1. => format!("${price:.2}")
            .trim_end_matches('0')
            .trim_end_matches('.')
            .into(),
        Some(price) => format!("${price:.3}")
            .trim_end_matches('0')
            .trim_end_matches('.')
            .into(),
    }
}

// ---------- sizes ----------

/// `1.5 MB`, or whole `KB` (never under 1) under a megabyte. Used by composer attachment chips.
pub fn attachment_size(bytes: usize) -> String {
    const MB: usize = 1024 * 1024;
    if bytes >= MB {
        format!("{:.1} MB", bytes as f64 / MB as f64)
    } else {
        format!("{} KB", ((bytes as f64 / 1024.).round() as u64).max(1))
    }
}

/// `900 B`, `2 KB`, `1.5 MB`: bytes under 1 KB are shown as bytes. Used by the file view.
pub fn file_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{} KB", (bytes as f64 / 1024.).round())
    } else {
        format!("{:.1} MB", bytes as f64 / 1024. / 1024.)
    }
}

/// `61.4 GB`, `940 MB`, `12 KB`, `0 B`: one decimal from a gigabyte up, whole units under it (1024-based, as `du -h`).
/// Used by the Resources page's memory and disk numbers.
pub fn disk_size(bytes: u64) -> String {
    const KB: f64 = 1024.;
    let value = bytes as f64;
    if value >= KB * KB * KB * KB {
        format!("{:.1} TB", value / KB / KB / KB / KB)
    } else if value >= KB * KB * KB {
        format!("{:.1} GB", value / KB / KB / KB)
    } else if value >= KB * KB {
        format!("{} MB", (value / KB / KB).round())
    } else if value >= KB {
        format!("{} KB", (value / KB).round())
    } else {
        format!("{bytes} B")
    }
}

// ---------- percentages ----------

/// A share 0 to 1 as `62%`, or `0.4%` under 1%, rounded to nearest. Used by the usage page.
pub fn share_percent(share: f64) -> String {
    let value = share * 100.;
    if value > 0. && value < 1. {
        format!("{value:.1}%")
    } else {
        format!("{}%", value.round() as i64)
    }
}

/// A share 0 to 1 as a whole percent, rounded down so 100 means all of it went. Used by attachment upload chips.
pub fn percent_floor(share: f32) -> u32 {
    ((share.clamp(0., 1.) * 100.).floor() as u32).min(100)
}

// ---------- durations and ages ----------

/// `850 ms`, `2.4 s`, `3 min 5 s`. Used by "Worked for" lines in Code and side chats.
pub fn duration_precise(ms: u64) -> String {
    if ms < 1000 {
        return format!("{ms} ms");
    }
    let seconds = ms as f64 / 1000.;
    if seconds < 60. {
        format!("{seconds:.1} s")
    } else {
        format!("{} min {} s", (seconds / 60.).floor(), (seconds % 60.).round())
    }
}

/// `1 h 54 min`, `9 min`, `under a minute`. Used by the keep-awake status line.
pub fn duration_hours_minutes(ms: i64) -> String {
    let minutes = ms / 60_000;
    match (minutes / 60, minutes % 60) {
        (0, 0) => "under a minute".into(),
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}

/// `8s`, `2m 05s`, `1h 03m`. Used by the Code working line.
pub fn elapsed_clock(time: Duration) -> String {
    let seconds = time.as_secs();
    match seconds {
        0..60 => format!("{seconds}s"),
        60..3600 => format!("{}m {:02}s", seconds / 60, seconds % 60),
        _ => format!("{}h {:02}m", seconds / 3600, seconds / 60 % 60),
    }
}

/// `just now`, `4 min ago`, `2 h ago`. Used by the server details "checked" line.
pub fn ago_words(elapsed: Duration) -> String {
    let secs = elapsed.as_secs();
    match secs {
        0..60 => "just now".into(),
        60..3600 => format!("{} min ago", secs / 60),
        _ => format!("{} h ago", secs / 3600),
    }
}

/// `now`, `12m ago`, `3h ago`, `2d ago`: a list column's last activity, short. Under a minute is now. Used by the
/// Resources page.
pub fn ago_compact(elapsed: Duration) -> String {
    let secs = elapsed.as_secs();
    match secs {
        0..60 => "now".into(),
        60..3600 => format!("{}m ago", secs / 60),
        3600..86_400 => format!("{}h ago", secs / 3600),
        _ => format!("{}d ago", secs / 86_400),
    }
}

#[cfg(test)]
mod resources_tests {
    use super::*;

    #[test]
    fn disk_sizes_read_as_the_resources_design_writes_them() {
        assert_eq!(disk_size(0), "0 B");
        assert_eq!(disk_size(12 * 1024), "12 KB");
        assert_eq!(disk_size(940 * 1024 * 1024), "940 MB");
        assert_eq!(disk_size(61_400 * 1024 * 1024 / 1000 * 1024), "61.4 GB");
        assert_eq!(disk_size(2 * 1024 * 1024 * 1024 * 1024), "2.0 TB");
    }

    #[test]
    fn ages_are_short() {
        assert_eq!(ago_compact(Duration::from_secs(20)), "now");
        assert_eq!(ago_compact(Duration::from_secs(12 * 60)), "12m ago");
        assert_eq!(ago_compact(Duration::from_secs(3 * 3600 + 5)), "3h ago");
        assert_eq!(ago_compact(Duration::from_secs(2 * 86_400)), "2d ago");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn counts_split_thousands() {
        assert_eq!(count(12), "12");
        assert_eq!(count(1_234_567), "1,234,567");
        assert_eq!(thousands("1000"), "1,000");
    }

    #[test]
    fn compact_counts_each_say_their_own_thing() {
        assert_eq!(compact(999), "999");
        assert_eq!(compact(1234), "1.2k");
        assert_eq!(compact(10_000), "10k");
        assert_eq!(compact(41_000), "41k");
        assert_eq!(compact(34_000), "34k");
        assert_eq!(compact(1_500_000), "1.5M");
        assert_eq!(compact(2_000_000), "2M");

        assert_eq!(compact_caps(850), "850");
        assert_eq!(compact_caps(1_234), "1.2K");
        assert_eq!(compact_caps(200_000), "200K");
        assert_eq!(compact_caps(1_000_000), "1M");

        assert_eq!(compact_with_billions(912), "912");
        assert_eq!(compact_with_billions(680_000), "680K");
        assert_eq!(compact_with_billions(4_100_000), "4.1M");
        assert_eq!(compact_with_billions(2_500_000_000), "2.5B");

        assert_eq!(context_window(None), "–");
        assert_eq!(context_window(Some(200_000)), "200K");
        assert_eq!(context_window(Some(1_000_000)), "1M");
        assert_eq!(context_window(Some(1_048_576)), "1M");
        assert_eq!(context_window(Some(1_500_000)), "1.5M");
        assert_eq!(context_window(Some(512)), "512");
    }

    #[test]
    fn usd_variants_agree_below_a_hundred_and_differ_in_their_own_places() {
        for value in [0., 0.5, 3.1, 0.0042, 0.000042, 12.3456] {
            assert_eq!(usd(value), usd_rounded_cents(value), "{value}");
            assert_eq!(usd(value), usd_ungrouped(value), "{value}");
        }
        assert_eq!(usd(0.), "$0.00");
        assert_eq!(usd(3.), "$3.00");
        assert_eq!(usd(0.0123), "$0.0123");
        assert_eq!(usd(0.0042), "$0.004200");
        assert_eq!(usd(0.000042), "$0.000042");
        assert_eq!(usd(-3.), "-$3.00");
        assert_eq!(usd(1234.5), "$1,234.50");
        assert_eq!(usd_ungrouped(1234.5), "$1234.50");
        assert_eq!(usd_ungrouped(-3.), "$-3.00");
        assert_eq!(usd(100.925), "$100.92");
        assert_eq!(usd_rounded_cents(100.925), "$100.93");
        assert_eq!(usd_rounded_cents(-1234.5), "-$1,234.50");
        assert_eq!(usd_flat(3.1), "$3.10");
        assert_eq!(usd_flat(0.004), "$0.00");
    }

    #[test]
    fn prices_per_million_drop_trailing_zeros() {
        assert_eq!(usd_per_million(None), "–");
        assert_eq!(usd_per_million(Some(0.)), "$0");
        assert_eq!(usd_per_million(Some(3.)), "$3");
        assert_eq!(usd_per_million(Some(12.5)), "$12");
        assert_eq!(usd_per_million(Some(1.5)), "$1.5");
        assert_eq!(usd_per_million(Some(0.15)), "$0.15");
        assert_eq!(usd_per_million(Some(0.075)), "$0.075");
    }

    #[test]
    fn sizes_read_as_the_nexus_app_shows_them() {
        const MB: usize = 1024 * 1024;
        assert_eq!(attachment_size(10), "1 KB");
        assert_eq!(attachment_size(1536), "2 KB");
        assert_eq!(attachment_size(3 * MB / 2), "1.5 MB");
        assert_eq!(file_size(900), "900 B");
        assert_eq!(file_size(2048), "2 KB");
        assert_eq!(file_size(1536 * 1024), "1.5 MB");
    }

    #[test]
    fn percentages_round_to_nearest_or_down() {
        assert_eq!(share_percent(0.004), "0.4%");
        assert_eq!(share_percent(0.62), "62%");
        assert_eq!(share_percent(0.), "0%");
        assert_eq!(percent_floor(0.), 0);
        assert_eq!(percent_floor(0.999), 99);
        assert_eq!(percent_floor(1.), 100);
        assert_eq!(percent_floor(1.5), 100);
    }

    #[test]
    fn durations_and_ages() {
        assert_eq!(duration_precise(850), "850 ms");
        assert_eq!(duration_precise(2_400), "2.4 s");
        assert_eq!(duration_precise(185_000), "3 min 5 s");
        assert_eq!(duration_hours_minutes(30_000), "under a minute");
        assert_eq!(duration_hours_minutes(9 * 60_000), "9 min");
        assert_eq!(duration_hours_minutes(60 * 60_000), "1 h");
        assert_eq!(duration_hours_minutes(114 * 60_000), "1 h 54 min");
        assert_eq!(elapsed_clock(Duration::from_secs(8)), "8s");
        assert_eq!(elapsed_clock(Duration::from_secs(125)), "2m 05s");
        assert_eq!(elapsed_clock(Duration::from_secs(3780)), "1h 03m");
        assert_eq!(ago_words(Duration::from_secs(5)), "just now");
        assert_eq!(ago_words(Duration::from_secs(150)), "2 min ago");
        assert_eq!(ago_words(Duration::from_secs(7300)), "2 h ago");
    }
}
