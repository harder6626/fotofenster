//! Kleine Datums-Helfer mit deutschen Namen.

const MONTHS: [&str; 12] = [
    "Januar",
    "Februar",
    "März",
    "April",
    "Mai",
    "Juni",
    "Juli",
    "August",
    "September",
    "Oktober",
    "November",
    "Dezember",
];
const WEEKDAYS: [&str; 7] = ["Mo.", "Di.", "Mi.", "Do.", "Fr.", "Sa.", "So."];
const WEEKDAYS_LONG: [&str; 7] =
    ["Montag", "Dienstag", "Mittwoch", "Donnerstag", "Freitag", "Samstag", "Sonntag"];

/// Tage seit 1970-01-01 (Algorithmus von Howard Hinnant).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

/// (Jahr, Monat 1–12, Tag)
fn civil_from_days(days: i64) -> (i64, usize, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m as usize, doy - (153 * mp + 2) / 5 + 1)
}

/// Liest `2024-01-31T10:20:30…` als Sekunden seit 1970 (Zeitzone wird ignoriert).
pub fn parse(s: &str) -> Option<i64> {
    let n = |r: std::ops::Range<usize>| s.get(r)?.parse::<i64>().ok();
    let days = days_from_civil(n(0..4)?, n(5..7)?, n(8..10)?);
    let secs = match s.len() {
        0..=10 => 0,
        _ => n(11..13)? * 3600 + n(14..16)? * 60 + n(17..19)?,
    };
    Some(days * 86_400 + secs)
}

pub fn day_of(secs: i64) -> i64 {
    secs.div_euclid(86_400)
}

fn weekday(day: i64) -> usize {
    (day + 3).rem_euclid(7) as usize
}

/// `Fr., 1. Januar`
pub fn day_title(day: i64) -> String {
    let (_, m, d) = civil_from_days(day);
    format!("{}, {d}. {}", WEEKDAYS[weekday(day)], MONTHS[m - 1])
}

/// `Freitag, 1. Januar 2027, 14:05 Uhr`
pub fn full(secs: i64) -> String {
    let day = day_of(secs);
    let (y, m, d) = civil_from_days(day);
    let t = secs.rem_euclid(86_400);
    format!(
        "{}, {d}. {} {y}, {:02}:{:02} Uhr",
        WEEKDAYS_LONG[weekday(day)],
        MONTHS[m - 1],
        t / 3600,
        t / 60 % 60
    )
}

/// Monatsschlüssel eines Fotos, z. B. `2024-01-01`.
pub fn month_key(secs: i64) -> String {
    let (y, m, _) = civil_from_days(day_of(secs));
    format!("{y:04}-{m:02}-01")
}

/// `2024-01-31T10:20:30.000Z`
pub fn iso_utc(secs: i64) -> String {
    let (y, m, d) = civil_from_days(day_of(secs));
    let t = secs.rem_euclid(86_400);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.000Z", t / 3600, t / 60 % 60, t % 60)
}

/// Aufnahmezeit mit Zeitzone: `2024-01-31T10:20:30.000+01:00` (`secs` ist die Ortszeit).
pub fn iso_local(secs: i64, offset_minutes: i64) -> String {
    let (sign, m) = (if offset_minutes < 0 { '-' } else { '+' }, offset_minutes.abs());
    format!("{}{sign}{:02}:{:02}", iso_utc(secs).trim_end_matches('Z'), m / 60, m % 60)
}

/// `+01:00`, `-3:30`, `+2`, `UTC` → Minuten
pub fn offset(text: &str) -> Option<i64> {
    let text = text.trim().trim_start_matches("UTC").trim_start_matches("GMT").trim();
    if text.is_empty() {
        return Some(0);
    }
    let (sign, rest) = match text.chars().next()? {
        '-' | '−' => (-1, &text[text.chars().next()?.len_utf8()..]),
        '+' => (1, &text[1..]),
        _ => (1, text),
    };
    let (h, m) = rest.split_once(':').unwrap_or((rest, "0"));
    let (h, m) = (h.parse::<u8>().ok()?, m.parse::<u8>().ok()?);
    (h <= 14 && m < 60).then_some(sign * (i64::from(h) * 60 + i64::from(m)))
}

/// Datum `31.12.2001` und Uhrzeit `14:05` oder `14:05:30` → Sekunden seit 1970
pub fn from_fields(date: &str, time: &str) -> Option<i64> {
    let day = parse(&iso_date(date)?)?;
    let mut parts = time.split(':').map(|p| p.trim().parse::<i64>().ok());
    let (h, m) = (parts.next()??, parts.next()??);
    let s = match parts.next() {
        Some(s) => s?,
        None => 0,
    };
    let valid =
        parts.next().is_none() && (0..24).contains(&h) && (0..60).contains(&m) && (0..60).contains(&s);
    valid.then_some(day + h * 3600 + m * 60 + s)
}

/// (`31.12.2001`, `14:05:30`)
pub fn to_fields(secs: i64) -> (String, String) {
    let iso = iso_utc(secs);
    (german_date(&iso).unwrap_or_default(), iso.get(11..19).unwrap_or_default().to_owned())
}

/// Jetzt in Weltzeit, Sekunden seit 1970.
pub fn now() -> i64 {
    std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_secs() as i64)
}

/// Zeitpunkt vom Server kurz auf Deutsch, in der Zeitzone dieses Macs.
pub fn short(iso: &str) -> String {
    let Some(t) = parse(iso) else { return String::new() };
    let (date, time) = to_fields(t + local_offset(t));
    format!("{date}, {}", &time[..5])
}

/// Abstand der Zeitzone dieses Macs zur Weltzeit in Sekunden.
pub fn local_offset(at: i64) -> i64 {
    use objc2_foundation::{NSDate, NSTimeZone};
    let date = NSDate::dateWithTimeIntervalSince1970(at as f64);
    NSTimeZone::localTimeZone().secondsFromGMTForDate(&date) as i64
}

/// Monatsschlüssel `2024-01-01` → `Januar 2024`
pub fn month_title(key: &str) -> String {
    let m = key.get(5..7).and_then(|m| m.parse::<usize>().ok()).unwrap_or(0);
    match MONTHS.get(m.wrapping_sub(1)) {
        Some(name) => format!("{name} {}", year(key)),
        None => key.to_owned(),
    }
}

/// `2001-12-31` → `31.12.2001`
pub fn german_date(iso: &str) -> Option<String> {
    Some(format!("{}.{}.{}", iso.get(8..10)?, iso.get(5..7)?, iso.get(..4)?))
}

/// `31.12.2001` → `2001-12-31`, nur wenn es den Tag gibt.
pub fn iso_date(german: &str) -> Option<String> {
    let mut parts = german.split('.').map(|p| p.trim().parse::<i64>().ok());
    let (d, m, y) = (parts.next()??, parts.next()??, parts.next()??);
    let valid = parts.next().is_none()
        && (1000..10_000).contains(&y)
        && (1..=12).contains(&m)
        && civil_from_days(days_from_civil(y, m, d)) == (y, m as usize, d);
    valid.then(|| format!("{y}-{m:02}-{d:02}"))
}

pub fn year(key: &str) -> &str {
    key.get(..4).unwrap_or(key)
}

/// `1:05` oder `1:02:03`
pub fn duration(ms: u32) -> String {
    let s = ms / 1000;
    match s / 3600 {
        0 => format!("{}:{:02}", s / 60, s % 60),
        h => format!("{h}:{:02}:{:02}", s / 60 % 60, s % 60),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utc_round_trip() {
        for text in ["2024-02-29T23:59:58.000Z", "1969-12-31T00:00:01.000Z"] {
            assert_eq!(iso_utc(parse(text).unwrap()), text);
        }
        assert_eq!(month_key(parse("2024-02-29T23:59:58").unwrap()), "2024-02-01");
    }

    #[test]
    fn roundtrip() {
        for day in -200_000..200_000 {
            let (y, m, d) = civil_from_days(day);
            assert_eq!(days_from_civil(y, m as i64, d), day);
        }
    }

    #[test]
    fn birthdays() {
        assert_eq!(iso_date("1.2.2001").as_deref(), Some("2001-02-01"));
        assert_eq!(german_date("2001-02-01").as_deref(), Some("01.02.2001"));
        for wrong in ["30.2.2001", "1.13.2001", "1.2.01", "1.2", "abc", "1.2.2001.3"] {
            assert_eq!(iso_date(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn typed_times() {
        assert_eq!(offset("+01:00"), Some(60));
        assert_eq!(offset("UTC-3:30"), Some(-210));
        assert_eq!(offset("UTC"), Some(0));
        assert_eq!(offset("Berlin"), None);
        let t = from_fields("29.2.2024", "23:59").unwrap();
        assert_eq!(iso_local(t, -210), "2024-02-29T23:59:00.000-03:30");
        assert_eq!(to_fields(t), ("29.02.2024".into(), "23:59:00".into()));
        for (date, time) in [("30.2.2024", "1:00"), ("1.1.2024", "24:00"), ("1.1.2024", "abc")] {
            assert_eq!(from_fields(date, time), None);
        }
    }

    #[test]
    fn german_text() {
        let t = parse("2027-01-01T14:05:00.000Z").unwrap();
        assert_eq!(full(t), "Freitag, 1. Januar 2027, 14:05 Uhr");
        assert_eq!(day_title(day_of(t)), "Fr., 1. Januar");
        assert_eq!(month_title("2024-03-01"), "März 2024");
        assert_eq!(duration(3_723_000), "1:02:03");
        assert_eq!(parse("kaputt"), None);
    }
}
