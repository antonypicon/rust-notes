//! Formateo de valores para mostrar. Funciones puras, sin egui.

use std::time::{Duration, SystemTime};

/// `1536` → `1.5 KB`.
pub fn bytes(n: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    if n < 1024 {
        return format!("{n} B");
    }
    let mut value = n as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS[unit])
}

/// Tiempo transcurrido en lenguaje natural ("hace 5 min").
pub fn relative_time(t: SystemTime, now: SystemTime) -> String {
    let Ok(ago) = now.duration_since(t) else {
        return "en el futuro".to_owned();
    };
    let s = ago.as_secs();
    match s {
        0..60 => "hace un momento".to_owned(),
        60..3_600 => format!("hace {} min", s / 60),
        3_600..86_400 => format!("hace {} h", s / 3_600),
        86_400..2_592_000 => plural(s / 86_400, "día", "días"),
        2_592_000..31_536_000 => plural(s / 2_592_000, "mes", "meses"),
        _ => plural(s / 31_536_000, "año", "años"),
    }
}

fn plural(n: u64, one: &str, many: &str) -> String {
    format!("hace {n} {}", if n == 1 { one } else { many })
}

/// Duración corta para métricas internas ("12 ms", "1.3 s").
pub fn duration(d: Duration) -> String {
    if d < Duration::from_secs(1) {
        format!("{} ms", d.as_millis())
    } else {
        format!("{:.1} s", d.as_secs_f64())
    }
}

/// Número con separador de miles español ("12.345").
pub fn count(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push('.');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_bytes() {
        assert_eq!(bytes(0), "0 B");
        assert_eq!(bytes(1023), "1023 B");
        assert_eq!(bytes(1536), "1.5 KB");
        assert_eq!(bytes(5 * 1024 * 1024), "5.0 MB");
    }

    #[test]
    fn formats_relative_time() {
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(10_000_000);
        let ago = |s| relative_time(now - Duration::from_secs(s), now);
        assert_eq!(ago(5), "hace un momento");
        assert_eq!(ago(300), "hace 5 min");
        assert_eq!(ago(7_200), "hace 2 h");
        assert_eq!(ago(86_400), "hace 1 día");
        assert_eq!(ago(3 * 86_400), "hace 3 días");
        assert_eq!(
            relative_time(now + Duration::from_secs(9), now),
            "en el futuro"
        );
    }

    #[test]
    fn formats_counts() {
        assert_eq!(count(7), "7");
        assert_eq!(count(1234), "1.234");
        assert_eq!(count(1234567), "1.234.567");
    }
}
