//! Fechas civiles en UTC, sin dependencias.
//!
//! La búsqueda filtra por `created:` y `modified:`; para eso basta con
//! convertir entre segundos Unix y fechas del calendario gregoriano y con
//! interpretar fechas parciales («2024», «2024-03», «2024-03-15») como
//! intervalos. Todo se calcula en UTC: conocer la zona horaria local exigiría
//! una dependencia con comportamiento distinto por plataforma (ver
//! ARCHITECTURE, decisión 37).

use std::time::{SystemTime, UNIX_EPOCH};

pub const DAY: i64 = 86_400;

/// Días desde 1970-01-01 de una fecha civil (algoritmo de H. Hinnant).
pub fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let m = i64::from(month);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Fecha civil `(año, mes, día)` de un número de días desde 1970-01-01.
pub fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

fn days_in_month(year: i64, month: u32) -> u32 {
    match month {
        2 if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Segundos Unix de un instante del sistema (negativo antes de 1970).
pub fn unix_secs(time: SystemTime) -> i64 {
    match time.duration_since(UNIX_EPOCH) {
        Ok(d) => i64::try_from(d.as_secs()).unwrap_or(i64::MAX),
        Err(e) => -i64::try_from(e.duration().as_secs()).unwrap_or(i64::MAX),
    }
}

pub fn now_secs() -> i64 {
    unix_secs(SystemTime::now())
}

/// `AAAA-MM-DD` de un instante.
pub fn format_date(secs: i64) -> String {
    let (y, m, d) = civil_from_days(secs.div_euclid(DAY));
    format!("{y:04}-{m:02}-{d:02}")
}

/// Intervalo semiabierto `[start, end)` en segundos Unix.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub start: i64,
    pub end: i64,
}

impl Span {
    pub fn day(days: i64) -> Self {
        Self {
            start: days * DAY,
            end: (days + 1) * DAY,
        }
    }
}

fn number<T: std::str::FromStr>(s: &str, digits: usize) -> Option<T> {
    (s.len() == digits && s.bytes().all(|b| b.is_ascii_digit()))
        .then(|| s.parse().ok())
        .flatten()
}

/// Interpreta una fecha absoluta, completa o parcial, como el intervalo que
/// cubre: `2024` (el año), `2024-03` (el mes), `2024-03-15` (el día) o
/// `2024-03-15T10:30[:00][Z|±HH:MM]` (ese segundo; también con espacio).
pub fn parse_span(input: &str) -> Option<Span> {
    let input = input.trim();
    let (date, time) = match input.split_once(['T', ' ']) {
        Some((d, t)) => (d, Some(t)),
        None => (input, None),
    };
    let mut parts = date.split('-');
    let year: i64 = number(parts.next()?, 4)?;
    let month: Option<u32> = match parts.next() {
        Some(m) => Some(number(m, 2)?),
        None => None,
    };
    let day: Option<u32> = match parts.next() {
        Some(d) => Some(number(d, 2)?),
        None => None,
    };
    if parts.next().is_some() || month.is_some_and(|m| !(1..=12).contains(&m)) {
        return None;
    }
    let Some(month) = month else {
        let start = days_from_civil(year, 1, 1) * DAY;
        return Some(Span {
            start,
            end: days_from_civil(year + 1, 1, 1) * DAY,
        });
    };
    let Some(day) = day else {
        let start = days_from_civil(year, month, 1);
        return Some(Span {
            start: start * DAY,
            end: (start + i64::from(days_in_month(year, month))) * DAY,
        });
    };
    if !(1..=days_in_month(year, month)).contains(&day) {
        return None;
    }
    let days = days_from_civil(year, month, day);
    let Some(time) = time else {
        return Some(Span::day(days));
    };
    let secs = days * DAY + parse_time(time)?;
    Some(Span {
        start: secs,
        end: secs + 1,
    })
}

/// `HH:MM[:SS][.fff][Z|±HH:MM]` → segundos desde medianoche UTC.
fn parse_time(time: &str) -> Option<i64> {
    let (clock, offset) = if let Some(c) = time.strip_suffix(['Z', 'z']) {
        (c, 0)
    } else if let Some(i) = time.rfind(['+', '-']).filter(|&i| i >= 5) {
        let (c, o) = time.split_at(i);
        let sign = if o.starts_with('-') { -1 } else { 1 };
        let (h, m) = o[1..].split_once(':').unwrap_or((&o[1..], "00"));
        let off: i64 = number::<i64>(h, 2)? * 3600 + number::<i64>(m, 2)? * 60;
        (c, sign * off)
    } else {
        (time, 0)
    };
    let clock = clock.split_once('.').map_or(clock, |(c, _)| c);
    let mut fields = clock.split(':');
    let h: i64 = number(fields.next()?, 2)?;
    let m: i64 = number(fields.next()?, 2)?;
    let s: i64 = fields.next().map_or(Some(0), |s| number(s, 2))?;
    if fields.next().is_some() || h > 23 || m > 59 || s > 60 {
        return None;
    }
    Some(h * 3600 + m * 60 + s - offset)
}

/// Primer instante de una fecha escrita en una propiedad (`created: 2024-03-15`).
pub fn parse_instant(input: &str) -> Option<i64> {
    parse_span(input).map(|s| s.start)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn civil_round_trip() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(2000, 3, 1), 11_017);
        assert_eq!(civil_from_days(-1), (1969, 12, 31));
        for days in [-800_000, -1, 0, 59, 10_957, 20_000, 2_000_000] {
            let (y, m, d) = civil_from_days(days);
            assert_eq!(days_from_civil(y, m, d), days);
        }
        assert_eq!(format_date(1_710_460_800), "2024-03-15");
    }

    #[test]
    fn partial_dates_are_spans() {
        let day = parse_span("2024-03-15").unwrap();
        assert_eq!((day.start, day.end - day.start), (1_710_460_800, DAY));
        let month = parse_span("2024-02").unwrap();
        assert_eq!(month.end - month.start, 29 * DAY, "2024 es bisiesto");
        let year = parse_span("2023").unwrap();
        assert_eq!(year.end - year.start, 365 * DAY);
        assert_eq!(parse_span("2024-03-15T10:30").unwrap().start, 1_710_498_600);
        assert_eq!(
            parse_span("2024-03-15 10:30:00Z").unwrap().start,
            1_710_498_600
        );
        assert_eq!(
            parse_span("2024-03-15T12:30:00+02:00").unwrap().start,
            1_710_498_600
        );
        for bad in [
            "",
            "24",
            "2024-13",
            "2024-02-30",
            "2024-3-1",
            "hoy",
            "2024-01-01T25:00",
        ] {
            assert_eq!(parse_span(bad), None, "{bad}");
        }
    }
}
