use std::collections::BTreeMap;

use laravel::http::{Request, Response};
use laravel::prelude::*;
use serde_json::json;

use crate::query::promql::parser::{Expr, Selector};
use crate::tsdb::labels::{LabelSet, Matcher};

pub async fn tenant_of(request: &Request) -> String {
    super::auth::tenant_of(request).await
}

pub fn query_pairs(request: &Request) -> Vec<(String, String)> {
    let full = request.full_url();
    let Some(index) = full.find('?') else {
        return Vec::new();
    };
    full[index + 1..]
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            (percent_decode(key), percent_decode(value))
        })
        .collect()
}

pub fn query_value(request: &Request, name: &str) -> Option<String> {
    query_pairs(request)
        .into_iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value)
}

pub fn query_values(request: &Request, name: &str) -> Vec<String> {
    query_pairs(request)
        .into_iter()
        .filter(|(key, _)| key == name)
        .map(|(_, value)| value)
        .collect()
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0usize;
    while index < bytes.len() {
        match bytes[index] {
            b'+' => {
                out.push(b' ');
                index += 1;
            }
            b'%' if index + 2 < bytes.len() => {
                let high = hex_value(bytes[index + 1]);
                let low = hex_value(bytes[index + 2]);
                if let (Some(high), Some(low)) = (high, low) {
                    out.push(high * 16 + low);
                    index += 3;
                } else {
                    out.push(bytes[index]);
                    index += 1;
                }
            }
            other => {
                out.push(other);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

const MAX_DECOMPRESSED_BYTES: u64 = 64 * 1024 * 1024;

/// Read the raw request body, transparently decompressing gzip/zstd with a size cap.
pub fn read_body(request: &Request) -> Result<Vec<u8>, Response> {
    use std::io::Read;
    let raw = request.content().map(|bytes| bytes.to_vec()).unwrap_or_default();
    let encoding = request
        .header("content-encoding")
        .map(|value| value.to_ascii_lowercase())
        .unwrap_or_default();
    if encoding.contains("gzip") {
        let mut decoder = flate2::read::GzDecoder::new(&raw[..]).take(MAX_DECOMPRESSED_BYTES + 1);
        let mut out = Vec::new();
        decoder
            .read_to_end(&mut out)
            .map_err(|error| bad_request(format!("invalid gzip body: {error}")))?;
        if out.len() as u64 > MAX_DECOMPRESSED_BYTES {
            return Err(bad_request("decompressed gzip body exceeds size limit"));
        }
        return Ok(out);
    }
    if encoding.contains("zstd") {
        let decoder =
            zstd::stream::read::Decoder::new(&raw[..]).map_err(|error| bad_request(format!("invalid zstd body: {error}")))?;
        let mut out = Vec::new();
        decoder
            .take(MAX_DECOMPRESSED_BYTES + 1)
            .read_to_end(&mut out)
            .map_err(|error| bad_request(format!("invalid zstd body: {error}")))?;
        if out.len() as u64 > MAX_DECOMPRESSED_BYTES {
            return Err(bad_request("decompressed zstd body exceeds size limit"));
        }
        return Ok(out);
    }
    Ok(raw)
}

pub fn bad_request(message: impl Into<String>) -> Response {
    (
        StatusCode::BAD_REQUEST,
        Json(json!({ "status": "error", "errorType": "bad_data", "error": message.into() })),
    )
        .into_response()
}

pub fn internal_error(message: impl Into<String>) -> Response {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(json!({ "status": "error", "errorType": "internal", "error": message.into() })),
    )
        .into_response()
}

pub fn json_ok(data: serde_json::Value) -> Response {
    Json(json!({ "status": "success", "data": data })).into_response()
}

pub fn parse_time_ms(text: &str) -> Result<i64, String> {
    if let Ok(seconds) = text.parse::<f64>() {
        if !seconds.is_finite() {
            return Err(format!("invalid timestamp {text:?}"));
        }
        return Ok((seconds * 1000.0) as i64);
    }
    if let Ok(datetime) = chrono::DateTime::parse_from_rfc3339(text) {
        return Ok(datetime.timestamp_millis());
    }
    Err(format!("invalid timestamp {text:?}"))
}

pub fn parse_duration_ms(text: &str) -> Result<i64, String> {
    let text = text.trim();
    if text.is_empty() {
        return Err("empty duration".to_string());
    }
    if let Ok(seconds) = text.parse::<f64>() {
        return Ok((seconds * 1000.0) as i64);
    }
    let mut total = 0i64;
    let mut number = String::new();
    let mut unit = String::new();
    for ch in text.chars() {
        if ch.is_ascii_digit() || ch == '.' {
            if !unit.is_empty() {
                total += duration_part(&number, &unit)?;
                number.clear();
                unit.clear();
            }
            number.push(ch);
        } else if ch.is_ascii_alphabetic() {
            unit.push(ch);
        } else {
            return Err(format!("invalid duration {text:?}"));
        }
    }
    if !number.is_empty() && !unit.is_empty() {
        total += duration_part(&number, &unit)?;
    } else if !number.is_empty() {
        return Err(format!("invalid duration {text:?}"));
    }
    Ok(total)
}

fn duration_part(number: &str, unit: &str) -> Result<i64, String> {
    let value: f64 = number
        .parse()
        .map_err(|_| format!("invalid duration number {number}"))?;
    let multiplier = match unit {
        "ms" => 1.0,
        "s" => 1000.0,
        "m" => 60_000.0,
        "h" => 3_600_000.0,
        "d" => 86_400_000.0,
        "w" => 604_800_000.0,
        "y" => 31_536_000_000.0,
        _ => return Err(format!("invalid duration unit {unit}")),
    };
    Ok((value * multiplier) as i64)
}

pub fn format_value(value: f64) -> String {
    if value.is_nan() {
        "NaN".to_string()
    } else if value == f64::INFINITY {
        "+Inf".to_string()
    } else if value == f64::NEG_INFINITY {
        "-Inf".to_string()
    } else if value.fract() == 0.0 && value.abs() < 1e15 {
        format!("{}", value as i64)
    } else {
        format!("{value}")
    }
}

pub fn labels_json(labels: &LabelSet) -> serde_json::Map<String, serde_json::Value> {
    let mut map = serde_json::Map::new();
    for (name, value) in labels {
        map.insert(name.clone(), serde_json::Value::String(value.clone()));
    }
    map
}

pub fn labels_to_map(labels: &LabelSet) -> BTreeMap<String, String> {
    labels.iter().cloned().collect()
}

/// Extract a single selector from a PromQL selector expression string (for `match[]`).
pub fn selector_from_match(text: &str) -> Result<Vec<Matcher>, String> {
    let expr = crate::query::promql::parse(text)?;
    match expr {
        Expr::Selector(Selector {
            matchers,
            range_ms: None,
            offset_ms: 0,
        }) => Ok(matchers),
        _ => Err(format!("match[] must be a vector selector, got {text:?}")),
    }
}

/// Parse a JSON request body into any serde-deserializable type.
pub fn parse_json<T: serde::de::DeserializeOwned>(request: &Request) -> Result<T, Response> {
    let bytes = request.content().map(|bytes| bytes.as_ref()).unwrap_or(&[]);
    serde_json::from_slice(bytes).map_err(|error| bad_request(format!("invalid JSON body: {error}")))
}
