//! Small helpers used by several modules: file system checks, HTTP requests with a time limit, local dates and limits on parallel work.

use crate::core::Core;
use anyhow::{Result, anyhow};
use chrono::{Datelike, Local, TimeZone};
use serde_json::Value;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

/// true if files can be created in the folder (a test file is written and removed again)
pub fn writable(dir: &Path) -> bool {
    let probe = dir.join(format!(".podcasts-write-test-{}", std::process::id()));
    match std::fs::write(&probe, b"") {
        Ok(()) => {
            let _ = std::fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

/// Loads an address with the general HTTP client and returns the answer as JSON. `headers`: additional request headers; `secs`: time
/// limit for the whole request. An answer with an error status becomes an error 'HTTP <status>' (the status is kept in the text so that
/// callers can react to e.g. 400).
pub async fn get_json(core: &Arc<Core>, url: &str, headers: &[(&str, String)], secs: u64) -> Result<Value> {
    let mut req = core.http.get(url).header("Accept", "application/json");
    for (k, v) in headers {
        req = req.header(*k, v);
    }
    let fut = async {
        let res = req.send().await?;
        if !res.status().is_success() {
            return Err(anyhow!("HTTP {}", res.status().as_u16()));
        }
        Ok(res.json::<Value>().await?)
    };
    tokio::time::timeout(Duration::from_secs(secs), fut).await.map_err(|_| anyhow!("Timeout"))?
}

/// Loads an address as text (same rules as get_json)
pub async fn get_text(core: &Arc<Core>, url: &str, secs: u64) -> Result<String> {
    let fut = async {
        let res = core.http.get(url).send().await?;
        if !res.status().is_success() {
            return Err(anyhow!("HTTP {}", res.status().as_u16()));
        }
        Ok(res.text().await?)
    };
    tokio::time::timeout(Duration::from_secs(secs), fut).await.map_err(|_| anyhow!("Timeout"))?
}

/// Local calendar day of a time (ms since 1970) as 'YYYY-MM-DD' (sortable as text; used by the listening statistics)
pub fn day_str(ms: i64) -> String {
    Local.timestamp_millis_opt(ms).single().map(|d| d.format("%Y-%m-%d").to_string()).unwrap_or_default()
}

/// Local day that lies `days` days before today, as 'YYYY-MM-DD'
pub fn day_before(days: i64) -> String {
    let d = Local::now().date_naive() - chrono::Duration::days(days);
    format!("{:04}-{:02}-{:02}", d.year(), d.month(), d.day())
}

/// Start of a local calendar year in ms since 1970
pub fn year_start(year: i32) -> i64 {
    Local.with_ymd_and_hms(year, 1, 1, 0, 0, 0).earliest().map(|d| d.timestamp_millis()).unwrap_or(0)
}

/// Escapes text for XML (OPML export)
pub fn xml_escape(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&apos;"),
            // characters that are not allowed in XML 1.0 are dropped
            c if (c as u32) < 0x20 && !matches!(c, '\t' | '\n' | '\r') => {}
            c => o.push(c),
        }
    }
    o
}

/// The argument number `n` of a UI call as JSON (Null if missing)
pub fn arg(a: &[Value], n: usize) -> &Value {
    a.get(n).unwrap_or(&Value::Null)
}

/// Integer argument (also accepts numbers sent as floating point or text, as JavaScript may send them)
pub fn arg_i(a: &[Value], n: usize) -> i64 {
    match arg(a, n) {
        Value::Number(x) => x.as_i64().unwrap_or_else(|| x.as_f64().unwrap_or(0.0) as i64),
        Value::String(s) => s.trim().parse().unwrap_or(0),
        Value::Bool(b) => *b as i64,
        _ => 0,
    }
}

/// Floating point argument
pub fn arg_f(a: &[Value], n: usize) -> f64 {
    match arg(a, n) {
        Value::Number(x) => x.as_f64().unwrap_or(0.0),
        Value::String(s) => s.trim().parse().unwrap_or(0.0),
        _ => 0.0,
    }
}

/// Text argument ('' if missing; numbers are converted)
pub fn arg_s(a: &[Value], n: usize) -> String {
    match arg(a, n) {
        Value::String(s) => s.clone(),
        Value::Number(x) => x.to_string(),
        _ => String::new(),
    }
}

/// Truth value of an argument in the JavaScript sense (false, 0, '', null and a missing argument are false)
pub fn arg_b(a: &[Value], n: usize) -> bool {
    truthy(arg(a, n))
}

/// JavaScript truthiness of a JSON value
pub fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(x) => x.as_f64().is_some_and(|f| f != 0.0 && !f.is_nan()),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}

/// List of ids from a JSON array (anything that is not a number is skipped)
pub fn ids_of(v: &Value) -> Vec<i64> {
    v.as_array().map(|a| a.iter().filter_map(|x| x.as_i64().or_else(|| x.as_f64().map(|f| f as i64))).collect()).unwrap_or_default()
}
