use laravel::http::{Request, Response};
use laravel::prelude::*;
use serde::Deserialize;
use serde_json::json;

use super::telemetry_common::{bad_request, internal_error, query_value, query_values, read_body, tenant_of};

#[derive(Deserialize)]
struct PushRequest {
    #[serde(default)]
    streams: Vec<PushStream>,
}

#[derive(Deserialize)]
struct PushStream {
    #[serde(default)]
    stream: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    values: Vec<Vec<serde_json::Value>>,
}

fn parse_time_ns(text: &str) -> Result<i64, String> {
    if let Ok(value) = text.parse::<i64>() {
        if value.abs() >= 10_000_000_000_000_000 {
            return Ok(value);
        }
        if value.abs() >= 10_000_000_000 {
            return Ok(value * 1_000_000);
        }
        return Ok(value * 1_000_000_000);
    }
    if let Ok(datetime) = chrono::DateTime::parse_from_rfc3339(text) {
        return Ok(datetime.timestamp_nanos_opt().unwrap_or(0));
    }
    Err(format!("invalid timestamp {text:?}"))
}

pub async fn push(request: Request) -> Response {
    let tenant = tenant_of(&request).await;
    if let Err(limit) = crate::ratelimit::check(&tenant, 1) {
        return crate::ratelimit::too_many_requests(limit);
    }
    let body = match read_body(&request) {
        Ok(body) => body,
        Err(response) => return response,
    };
    let push: PushRequest = match serde_json::from_slice(&body) {
        Ok(push) => push,
        Err(error) => return bad_request(format!("invalid Loki push body: {error}")),
    };
    let store = match crate::logs::for_tenant(&tenant) {
        Ok(store) => store,
        Err(error) => return internal_error(error),
    };
    let mut entries = Vec::new();
    for stream in push.streams {
        let labels = crate::tsdb::labels::canonicalize(stream.stream.into_iter().collect::<Vec<_>>());
        for value in stream.values {
            let Some(timestamp) = value.first() else { continue };
            let Some(line) = value.get(1) else { continue };
            let ts_ns = match timestamp {
                serde_json::Value::String(text) => match parse_time_ns(text) {
                    Ok(ts) => ts,
                    Err(error) => return bad_request(error),
                },
                serde_json::Value::Number(number) => {
                    let raw = number.as_i64().unwrap_or(0);
                    if raw.abs() >= 10_000_000_000_000_000 {
                        raw
                    } else {
                        raw * 1_000_000
                    }
                }
                _ => continue,
            };
            let line = match line {
                serde_json::Value::String(text) => text.clone(),
                other => other.to_string(),
            };
            entries.push(crate::logs::LogEntry {
                ts_ns,
                line,
                attributes: std::collections::BTreeMap::new(),
                labels: labels.clone(),
            });
        }
    }
    if let Err(error) = store.push(entries) {
        return internal_error(error);
    }
    if let Err(error) = super::tiering::after_logs_write(&tenant, &store).await {
        return internal_error(error);
    }
    StatusCode::NO_CONTENT.into_response()
}

pub async fn query_range(request: Request) -> Response {
    let tenant = tenant_of(&request).await;
    let Some(query_text) = query_value(&request, "query") else {
        return bad_request("missing query parameter");
    };
    if !query_text.trim_start().starts_with('{') {
        return metric_query_range(&request, &tenant, &query_text).await;
    }
    let query = match crate::logs::query::parse(&query_text) {
        Ok(query) => query,
        Err(error) => return bad_request(error),
    };
    let now_ns = chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0);
    let end_ns = match query_value(&request, "end") {
        Some(text) => match parse_time_ns(&text) {
            Ok(value) => value,
            Err(error) => return bad_request(error),
        },
        None => now_ns,
    };
    let start_ns = match query_value(&request, "start") {
        Some(text) => match parse_time_ns(&text) {
            Ok(value) => value,
            Err(error) => return bad_request(error),
        },
        None => end_ns - 3_600_000_000_000,
    };
    let limit = query_value(&request, "limit")
        .and_then(|text| text.parse::<usize>().ok())
        .or(query.limit)
        .unwrap_or(100);
    let store = match crate::logs::for_tenant(&tenant) {
        Ok(store) => store,
        Err(error) => return internal_error(error),
    };
    if let Err(error) = super::tiering::prefetch_logs(&tenant, &store, start_ns, end_ns).await {
        return internal_error(error);
    }
    let results = match store.query(&query, start_ns, end_ns, limit) {
        Ok(results) => results,
        Err(error) => return internal_error(error),
    };
    let result: Vec<serde_json::Value> = results
        .into_iter()
        .map(|stream| {
            let labels: serde_json::Map<String, serde_json::Value> = stream
                .labels
                .iter()
                .map(|(name, value)| (name.clone(), serde_json::Value::String(value.clone())))
                .collect();
            let values: Vec<serde_json::Value> = stream
                .entries
                .into_iter()
                .map(|entry| json!([entry.ts_ns.to_string(), entry.line]))
                .collect();
            json!({ "stream": labels, "values": values })
        })
        .collect();
    Json(json!({
        "status": "success",
        "data": { "resultType": "streams", "result": result, "stats": {} }
    }))
    .into_response()
}

pub async fn query(request: Request) -> Response {
    query_range(request).await
}

pub async fn labels(request: Request) -> Response {
    let tenant = tenant_of(&request).await;
    let store = match crate::logs::for_tenant(&tenant) {
        Ok(store) => store,
        Err(error) => return internal_error(error),
    };
    Json(json!({ "status": "success", "data": store.label_names() })).into_response()
}

pub async fn label_values(Params(name): Params<String>, request: Request) -> Response {
    let tenant = tenant_of(&request).await;
    let store = match crate::logs::for_tenant(&tenant) {
        Ok(store) => store,
        Err(error) => return internal_error(error),
    };
    Json(json!({ "status": "success", "data": store.label_values(&name) })).into_response()
}

pub async fn series(request: Request) -> Response {
    let tenant = tenant_of(&request).await;
    let matches = query_values(&request, "match[]");
    let mut matchers = Vec::new();
    for selector in matches {
        match crate::logs::query::parse(&selector) {
            Ok(query) => matchers.extend(query.matchers),
            Err(error) => return bad_request(error),
        }
    }
    let now_ns = chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0);
    let store = match crate::logs::for_tenant(&tenant) {
        Ok(store) => store,
        Err(error) => return internal_error(error),
    };
    let streams = store.stream_labels(&matchers, 0, now_ns);
    let data: Vec<serde_json::Value> = streams
        .into_iter()
        .map(|labels| serde_json::Value::Object(super::telemetry_common::labels_json(&labels)))
        .collect();
    Json(json!({ "status": "success", "data": data })).into_response()
}

async fn metric_query_range(request: &Request, tenant: &str, query_text: &str) -> Response {
    let query = match crate::logs::metric::parse_metric(query_text) {
        Ok(query) => query,
        Err(error) => return bad_request(error),
    };
    let now_ns = chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0);
    let end_ns = match query_value(request, "end") {
        Some(text) => match parse_time_ns(&text) {
            Ok(value) => value,
            Err(error) => return bad_request(error),
        },
        None => now_ns,
    };
    let start_ns = match query_value(request, "start") {
        Some(text) => match parse_time_ns(&text) {
            Ok(value) => value,
            Err(error) => return bad_request(error),
        },
        None => end_ns - 3_600_000_000_000,
    };
    let range_ns = query.range_ms * 1_000_000;
    let step_ns = query_value(request, "step")
        .and_then(|text| crate::storage::tier::parse_duration_ms(&text))
        .map(|ms| ms * 1_000_000)
        .unwrap_or_else(|| ((end_ns - start_ns) / 100).max(1_000_000_000));
    let store = match crate::logs::for_tenant(tenant) {
        Ok(store) => store,
        Err(error) => return internal_error(error),
    };
    if let Err(error) = super::tiering::prefetch_logs(tenant, &store, start_ns - range_ns, end_ns).await {
        return internal_error(error);
    }
    let series = match crate::logs::metric::eval_metric(&store, &query, start_ns, end_ns, step_ns) {
        Ok(series) => series,
        Err(error) => return internal_error(error),
    };
    let result: Vec<serde_json::Value> = series
        .into_iter()
        .map(|series| {
            let metric: serde_json::Map<String, serde_json::Value> = series
                .labels
                .into_iter()
                .map(|(key, value)| (key, serde_json::Value::String(value)))
                .collect();
            let values: Vec<serde_json::Value> = series
                .values
                .into_iter()
                .map(|(ts_ms, value)| serde_json::json!([(ts_ms as f64) / 1000.0, format!("{value}")]))
                .collect();
            serde_json::json!({ "metric": metric, "values": values })
        })
        .collect();
    Json(json!({ "status": "success", "data": { "resultType": "matrix", "result": result } })).into_response()
}
