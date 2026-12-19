use laravel::http::{Request, Response};
use laravel::prelude::*;
use serde_json::json;

use crate::query::promql::eval::{Value, eval_query, eval_range};
use crate::tsdb::labels::{Matcher, canonicalize};

use super::telemetry_common::{
    bad_request, format_value, internal_error, json_ok, labels_json, parse_duration_ms, parse_time_ms, query_value,
    query_values, read_body, selector_from_match, tenant_of,
};

pub async fn query(request: Request) -> Response {
    let tenant = tenant_of(&request).await;
    let Some(query) = query_value(&request, "query") else {
        return bad_request("missing query parameter");
    };
    let ts_ms = match query_value(&request, "time") {
        Some(text) => match parse_time_ms(&text) {
            Ok(ts) => ts,
            Err(error) => return bad_request(error),
        },
        None => chrono::Utc::now().timestamp_millis(),
    };
    let tsdb = match crate::tsdb::for_tenant(&tenant) {
        Ok(tsdb) => tsdb,
        Err(error) => return internal_error(error),
    };
    if let Err(error) = tsdb.sync_blocks() {
        return internal_error(error);
    }
    let lookback = ts_ms - crate::query::promql::eval::LOOKBACK_MS;
    if let Err(error) = super::tiering::prefetch(&tenant, &tsdb, lookback - 86_400_000, ts_ms).await {
        return internal_error(error);
    }
    match eval_query(&tsdb, &query, ts_ms) {
        Ok(Value::Vector(vector)) => {
            let result: Vec<serde_json::Value> = vector
                .into_iter()
                .map(|sample| {
                    json!({
                        "metric": labels_json(&sample.labels),
                        "value": [ts_ms as f64 / 1000.0, format_value(sample.value)],
                    })
                })
                .collect();
            json_ok(json!({ "resultType": "vector", "result": result }))
        }
        Ok(Value::Scalar(value)) => json_ok(json!({
            "resultType": "scalar",
            "result": [ts_ms as f64 / 1000.0, format_value(value)],
        })),
        Ok(Value::String(value)) => {
            json_ok(json!({ "resultType": "string", "result": [ts_ms as f64 / 1000.0, value] }))
        }
        Ok(Value::Matrix(matrix)) => {
            let result: Vec<serde_json::Value> = matrix
                .into_iter()
                .map(|series| {
                    json!({
                        "metric": labels_json(&series.labels),
                        "values": series
                            .samples
                            .into_iter()
                            .map(|(ts, value)| json!([ts as f64 / 1000.0, format_value(value)]))
                            .collect::<Vec<_>>(),
                    })
                })
                .collect();
            json_ok(json!({ "resultType": "matrix", "result": result }))
        }
        Err(error) => bad_request(error),
    }
}

pub async fn query_range(request: Request) -> Response {
    let tenant = tenant_of(&request).await;
    let Some(query) = query_value(&request, "query") else {
        return bad_request("missing query parameter");
    };
    let start_ms = match query_value(&request, "start").map(|text| parse_time_ms(&text)) {
        Some(Ok(value)) => value,
        Some(Err(error)) => return bad_request(error),
        None => return bad_request("missing start parameter"),
    };
    let end_ms = match query_value(&request, "end").map(|text| parse_time_ms(&text)) {
        Some(Ok(value)) => value,
        Some(Err(error)) => return bad_request(error),
        None => return bad_request("missing end parameter"),
    };
    let step_ms = match query_value(&request, "step") {
        Some(text) => match parse_duration_ms(&text) {
            Ok(value) if value > 0 => value,
            Ok(_) => return bad_request("step must be positive"),
            Err(error) => return bad_request(error),
        },
        None => 15_000,
    };
    if end_ms < start_ms {
        return bad_request("end timestamp must not be before start time");
    }
    let tsdb = match crate::tsdb::for_tenant(&tenant) {
        Ok(tsdb) => tsdb,
        Err(error) => return internal_error(error),
    };
    if let Err(error) = tsdb.sync_blocks() {
        return internal_error(error);
    }
    if let Err(error) = super::tiering::prefetch(&tenant, &tsdb, start_ms - 86_400_000, end_ms).await {
        return internal_error(error);
    }
    match eval_range(&tsdb, &query, start_ms, end_ms, step_ms) {
        Ok(series) => {
            let result: Vec<serde_json::Value> = series
                .into_iter()
                .map(|series| {
                    json!({
                        "metric": labels_json(&series.labels),
                        "values": series
                            .samples
                            .into_iter()
                            .map(|(ts, value)| json!([ts as f64 / 1000.0, format_value(value)]))
                            .collect::<Vec<_>>(),
                    })
                })
                .collect();
            json_ok(json!({ "resultType": "matrix", "result": result }))
        }
        Err(error) => bad_request(error),
    }
}

pub async fn series(request: Request) -> Response {
    let tenant = tenant_of(&request).await;
    let matches = query_values(&request, "match[]");
    let mut matchers: Vec<Matcher> = Vec::new();
    for selector in matches {
        match selector_from_match(&selector) {
            Ok(parsed) => matchers.extend(parsed),
            Err(error) => return bad_request(error),
        }
    }
    if matchers.is_empty() {
        return bad_request("at least one match[] parameter is required");
    }
    let end_ms = match query_value(&request, "end") {
        Some(text) => match parse_time_ms(&text) {
            Ok(value) => value,
            Err(error) => return bad_request(error),
        },
        None => chrono::Utc::now().timestamp_millis(),
    };
    let start_ms = match query_value(&request, "start") {
        Some(text) => match parse_time_ms(&text) {
            Ok(value) => value,
            Err(error) => return bad_request(error),
        },
        None => end_ms - 86_400_000,
    };
    let tsdb = match crate::tsdb::for_tenant(&tenant) {
        Ok(tsdb) => tsdb,
        Err(error) => return internal_error(error),
    };
    if let Err(error) = tsdb.sync_blocks() {
        return internal_error(error);
    }
    if let Err(error) = super::tiering::prefetch(&tenant, &tsdb, 0, i64::MAX).await {
        return internal_error(error);
    }
    let series: Vec<serde_json::Value> = tsdb
        .series(&matchers, start_ms, end_ms)
        .into_iter()
        .map(|labels| serde_json::Value::Object(labels_json(&labels)))
        .collect();
    json_ok(serde_json::Value::Array(series))
}

pub async fn labels(request: Request) -> Response {
    let tenant = tenant_of(&request).await;
    let tsdb = match crate::tsdb::for_tenant(&tenant) {
        Ok(tsdb) => tsdb,
        Err(error) => return internal_error(error),
    };
    if let Err(error) = tsdb.sync_blocks() {
        return internal_error(error);
    }
    if let Err(error) = super::tiering::prefetch(&tenant, &tsdb, 0, i64::MAX).await {
        return internal_error(error);
    }
    json_ok(json!(tsdb.label_names()))
}

pub async fn label_values(request: Request) -> Response {
    let tenant = tenant_of(&request).await;
    let Some(name) = query_value(&request, "name") else {
        return bad_request("missing name parameter");
    };
    let tsdb = match crate::tsdb::for_tenant(&tenant) {
        Ok(tsdb) => tsdb,
        Err(error) => return internal_error(error),
    };
    if let Err(error) = tsdb.sync_blocks() {
        return internal_error(error);
    }
    if let Err(error) = super::tiering::prefetch(&tenant, &tsdb, 0, i64::MAX).await {
        return internal_error(error);
    }
    json_ok(json!(tsdb.label_values(&name)))
}

pub async fn label_values_path(Params(name): Params<String>, request: Request) -> Response {
    let tenant = tenant_of(&request).await;
    let tsdb = match crate::tsdb::for_tenant(&tenant) {
        Ok(tsdb) => tsdb,
        Err(error) => return internal_error(error),
    };
    if let Err(error) = tsdb.sync_blocks() {
        return internal_error(error);
    }
    if let Err(error) = super::tiering::prefetch(&tenant, &tsdb, 0, i64::MAX).await {
        return internal_error(error);
    }
    json_ok(json!(tsdb.label_values(&name)))
}

pub async fn remote_write(request: Request) -> Response {
    let tenant = tenant_of(&request).await;
    if let Err(limit) = crate::ratelimit::check(&tenant, 1) {
        return crate::ratelimit::too_many_requests(limit);
    }
    let body = match read_body(&request) {
        Ok(body) => body,
        Err(response) => return response,
    };
    let series = match crate::ingest::remotewrite::decode(&body) {
        Ok(series) => series,
        Err(error) => return bad_request(error),
    };
    let tsdb = match crate::tsdb::for_tenant(&tenant) {
        Ok(tsdb) => tsdb,
        Err(error) => return internal_error(error),
    };
    for series in series {
        if let Err(error) = tsdb.append(series.labels, &series.samples) {
            return internal_error(error);
        }
    }
    if let Err(error) = super::tiering::after_write(&tenant, &tsdb).await {
        return internal_error(error);
    }
    StatusCode::NO_CONTENT.into_response()
}

pub async fn exposition_ingest(request: Request) -> Response {
    let tenant = tenant_of(&request).await;
    if let Err(limit) = crate::ratelimit::check(&tenant, 1) {
        return crate::ratelimit::too_many_requests(limit);
    }
    let body = match read_body(&request) {
        Ok(body) => body,
        Err(response) => return response,
    };
    let text = String::from_utf8_lossy(&body);
    let samples = match crate::ingest::exposition::parse(&text) {
        Ok(samples) => samples,
        Err(error) => return bad_request(error),
    };
    let now_ms = chrono::Utc::now().timestamp_millis();
    let grouped = crate::ingest::pipeline::group_samples(
        samples
            .into_iter()
            .map(|sample| (sample.labels, sample.value, sample.timestamp_ms))
            .collect(),
        now_ms,
    );
    let tsdb = match crate::tsdb::for_tenant(&tenant) {
        Ok(tsdb) => tsdb,
        Err(error) => return internal_error(error),
    };
    for (labels, samples) in grouped {
        if let Err(error) = tsdb.append(labels, &samples) {
            return internal_error(error);
        }
    }
    if let Err(error) = super::tiering::after_write(&tenant, &tsdb).await {
        return internal_error(error);
    }
    StatusCode::NO_CONTENT.into_response()
}

pub async fn build_info() -> Response {
    Json(json!({
        "status": "success",
        "data": {
            "version": env!("CARGO_PKG_VERSION"),
            "application": "rusttel",
            "revision": "",
            "goVersion": "",
        }
    }))
    .into_response()
}

pub async fn flush(request: Request) -> Response {
    let tenant = tenant_of(&request).await;
    let tsdb = match crate::tsdb::for_tenant(&tenant) {
        Ok(tsdb) => tsdb,
        Err(error) => return internal_error(error),
    };
    let result = tsdb.flush();
    if result.is_ok()
        && let Err(error) = super::tiering::after_write(&tenant, &tsdb).await
    {
        return internal_error(error);
    }
    match result {
        Ok(meta) => json_ok(json!({ "flushed": meta.is_some(), "block": meta })),
        Err(error) => internal_error(error),
    }
}

pub async fn compact(request: Request) -> Response {
    let tenant = tenant_of(&request).await;
    let tsdb = match crate::tsdb::for_tenant(&tenant) {
        Ok(tsdb) => tsdb,
        Err(error) => return internal_error(error),
    };
    match tsdb.compact() {
        Ok(meta) => json_ok(json!({ "compacted": meta.is_some(), "block": meta })),
        Err(error) => internal_error(error),
    }
}

pub async fn stats(request: Request) -> Response {
    let tenant = tenant_of(&request).await;
    let tsdb = match crate::tsdb::for_tenant(&tenant) {
        Ok(tsdb) => tsdb,
        Err(error) => return internal_error(error),
    };
    let (head_series, head_samples) = tsdb.head_stats();
    json_ok(json!({
        "tenant": tenant,
        "head_series": head_series,
        "head_samples": head_samples,
        "blocks": tsdb.blocks_meta(),
    }))
}

#[allow(dead_code)]
pub fn normalize_matchers(matchers: Vec<Matcher>) -> Vec<Matcher> {
    matchers
}

#[allow(dead_code)]
pub fn canonical(labels: Vec<(String, String)>) -> Vec<(String, String)> {
    canonicalize(labels)
}

pub async fn scrape_run(_request: Request) -> Response {
    match crate::scrape::scrape_all(true).await {
        Ok(report) => Json(json!(report)).into_response(),
        Err(error) => internal_error(error),
    }
}
