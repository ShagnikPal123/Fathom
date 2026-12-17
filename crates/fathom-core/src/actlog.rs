//! Local JSONL action log: one line per step, one file per day, under `<home>/log/`.
//! Never records typed text, pasted text or values: only their length.

use serde_json::{Value, json};
use std::io::Write;

/// Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

pub fn iso(secs: u64) -> String {
    let (y, m, d) = civil((secs / 86_400) as i64);
    let r = secs % 86_400;
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        r / 3600,
        r % 3600 / 60,
        r % 60
    )
}

pub fn log_dir() -> std::path::PathBuf {
    crate::home_dir().join("log")
}

/// Append one record. Failures are ignored: logging must never stop an action.
pub fn log(source: &str, mut rec: Value) {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    if let Some(o) = rec.as_object_mut() {
        o.insert("ts".into(), json!(iso(now)));
        o.insert("source".into(), json!(source));
    }
    let dir = log_dir();
    let _ = std::fs::create_dir_all(&dir);
    let file = dir.join(format!("actions-{}.jsonl", &iso(now)[..10]));
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(file)
    {
        let _ = writeln!(f, "{rec}");
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn iso_dates() {
        assert_eq!(super::iso(0), "1970-01-01T00:00:00Z");
        assert_eq!(super::iso(1_781_654_400 + 3661), "2026-06-17T01:01:01Z");
    }
}
