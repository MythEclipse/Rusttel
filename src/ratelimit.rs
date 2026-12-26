use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use laravel::http::{Response, StatusCode};
use laravel::prelude::*;
use serde_json::json;

fn limit_rps() -> u64 {
    std::env::var("INGEST_RATE_LIMIT_RPS")
        .ok()
        .and_then(|value| value.trim().parse::<u64>().ok())
        .unwrap_or(0)
}

struct Window {
    second: i64,
    count: u64,
}

fn windows() -> &'static Mutex<HashMap<String, Window>> {
    static WINDOWS: OnceLock<Mutex<HashMap<String, Window>>> = OnceLock::new();
    WINDOWS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Fixed one-second window rate limiter per tenant. Returns `Ok(())` when the
/// request is allowed. A limit of 0 (or unset) disables limiting.
pub fn check(tenant: &str, cost: u64) -> Result<(), u64> {
    let limit = limit_rps();
    if limit == 0 {
        return Ok(());
    }
    let now = chrono::Utc::now().timestamp();
    let mut map = windows().lock().map_err(|_| limit)?;
    if map.len() > 1024 {
        map.retain(|_, window| now - window.second <= 60);
    }
    let window = map
        .entry(tenant.to_string())
        .or_insert(Window { second: now, count: 0 });
    if window.second != now {
        window.second = now;
        window.count = 0;
    }
    if window.count + cost > limit {
        return Err(limit);
    }
    window.count += cost;
    Ok(())
}

pub fn too_many_requests(limit: u64) -> Response {
    (
        StatusCode::TOO_MANY_REQUESTS,
        Json(json!({ "error": format!("ingest rate limit exceeded ({limit} requests/second)") })),
    )
        .into_response()
        .with_header("retry-after", "1")
}
