use laravel::http::{Request, Response};
use laravel::prelude::*;
use prost::Message;
use serde_json::json;

use super::telemetry_common::{bad_request, internal_error, read_body, tenant_of};

fn is_json(request: &Request) -> bool {
    request
        .header("content-type")
        .map(|value| value.to_ascii_lowercase().contains("json"))
        .unwrap_or(false)
}

pub async fn metrics(request: Request) -> Response {
    let tenant = tenant_of(&request).await;
    if let Err(limit) = crate::ratelimit::check(&tenant, 1) {
        return crate::ratelimit::too_many_requests(limit);
    }
    let body = match read_body(&request) {
        Ok(body) => body,
        Err(response) => return response,
    };
    let points = if is_json(&request) {
        match crate::ingest::otlp::decode_metrics_json(&body) {
            Ok(points) => points,
            Err(error) => return bad_request(error),
        }
    } else {
        match crate::ingest::otlp::decode_metrics_proto(&body) {
            Ok(points) => points,
            Err(error) => return bad_request(error),
        }
    };
    let tsdb = match crate::tsdb::for_tenant(&tenant) {
        Ok(tsdb) => tsdb,
        Err(error) => return internal_error(error),
    };
    let delta = crate::ingest::pipeline::DeltaState::default();
    let written = match crate::ingest::pipeline::apply_metrics(&tsdb, &points, &delta) {
        Ok(written) => written,
        Err(error) => return internal_error(error),
    };
    let _ = written;
    if let Err(error) = super::tiering::after_write(&tenant, &tsdb).await {
        return internal_error(error);
    }
    if is_json(&request) {
        Json(json!({})).into_response()
    } else {
        let response = opentelemetry_proto::tonic::collector::metrics::v1::ExportMetricsServiceResponse {
            partial_success: Some(
                opentelemetry_proto::tonic::collector::metrics::v1::ExportMetricsPartialSuccess {
                    rejected_data_points: 0,
                    error_message: String::new(),
                },
            ),
        };
        let mut bytes = Vec::new();
        response.encode(&mut bytes).expect("encode response");
        (StatusCode::OK, bytes)
            .into_response()
            .with_header("content-type", "application/x-protobuf")
    }
}

pub async fn traces(request: Request) -> Response {
    let tenant = tenant_of(&request).await;
    if let Err(limit) = crate::ratelimit::check(&tenant, 1) {
        return crate::ratelimit::too_many_requests(limit);
    }
    let body = match read_body(&request) {
        Ok(body) => body,
        Err(response) => return response,
    };
    let spans = if is_json(&request) {
        match crate::ingest::otlp::decode_traces_json(&body) {
            Ok(spans) => spans,
            Err(error) => return bad_request(error),
        }
    } else {
        match crate::ingest::otlp::decode_traces_proto(&body) {
            Ok(spans) => spans,
            Err(error) => return bad_request(error),
        }
    };
    let store = match crate::traces::for_tenant(&tenant) {
        Ok(store) => store,
        Err(error) => return internal_error(error),
    };
    if !spans.is_empty()
        && let Ok(tsdb) = crate::tsdb::for_tenant(&tenant)
    {
        let now_ms = chrono::Utc::now().timestamp_millis();
        if let Err(error) = crate::traces::metrics::record_span_metrics(&tenant, &tsdb, &spans, now_ms) {
            return internal_error(error);
        }
    }
    if let Err(error) = store.push(spans) {
        return internal_error(error);
    }
    if let Err(error) = super::tiering::after_traces_write(&tenant, &store).await {
        return internal_error(error);
    }
    if is_json(&request) {
        Json(json!({})).into_response()
    } else {
        let response =
            opentelemetry_proto::tonic::collector::trace::v1::ExportTraceServiceResponse { partial_success: None };
        let mut bytes = Vec::new();
        response.encode(&mut bytes).expect("encode response");
        (StatusCode::OK, bytes)
            .into_response()
            .with_header("content-type", "application/x-protobuf")
    }
}

pub async fn logs(request: Request) -> Response {
    let tenant = tenant_of(&request).await;
    if let Err(limit) = crate::ratelimit::check(&tenant, 1) {
        return crate::ratelimit::too_many_requests(limit);
    }
    let body = match read_body(&request) {
        Ok(body) => body,
        Err(response) => return response,
    };
    let records = if is_json(&request) {
        match crate::ingest::otlp::decode_logs_json(&body) {
            Ok(records) => records,
            Err(error) => return bad_request(error),
        }
    } else {
        match crate::ingest::otlp::decode_logs_proto(&body) {
            Ok(records) => records,
            Err(error) => return bad_request(error),
        }
    };
    let store = match crate::logs::for_tenant(&tenant) {
        Ok(store) => store,
        Err(error) => return internal_error(error),
    };
    let entries: Vec<crate::logs::LogEntry> = records.into_iter().map(log_record_to_entry).collect();
    if let Err(error) = store.push(entries) {
        return internal_error(error);
    }
    if let Err(error) = super::tiering::after_logs_write(&tenant, &store).await {
        return internal_error(error);
    }
    if is_json(&request) {
        Json(json!({})).into_response()
    } else {
        let response =
            opentelemetry_proto::tonic::collector::logs::v1::ExportLogsServiceResponse { partial_success: None };
        let mut bytes = Vec::new();
        response.encode(&mut bytes).expect("encode response");
        (StatusCode::OK, bytes)
            .into_response()
            .with_header("content-type", "application/x-protobuf")
    }
}

pub fn log_record_to_entry(record: crate::telemetry::model::LogRecord) -> crate::logs::LogEntry {
    use crate::telemetry::model::AnyValue;

    let mut labels: Vec<(String, String)> = Vec::new();
    for (name, value) in &record.resource {
        let text = value.as_string();
        if !text.is_empty() {
            labels.push((crate::ingest::pipeline::label_name(name), text));
        }
    }
    if let Some(service) = record.resource.get("service.name").map(AnyValue::as_string) {
        labels.push(("service_name".to_string(), service));
    }
    let severity = if record.severity_text.is_empty() {
        match record.severity_number {
            1..=4 => "trace",
            5..=8 => "debug",
            9..=12 => "info",
            13..=16 => "warn",
            17..=20 => "error",
            21..=24 => "fatal",
            _ => "info",
        }
        .to_string()
    } else {
        record.severity_text.to_ascii_lowercase()
    };
    labels.push(("level".to_string(), severity.clone()));

    let mut attributes = std::collections::BTreeMap::new();
    for (name, value) in &record.attributes {
        attributes.insert(name.clone(), value.as_string());
    }
    if let Some(trace_id) = record.trace_id {
        attributes.insert("trace_id".to_string(), crate::telemetry::model::hex(&trace_id));
    }
    if let Some(span_id) = record.span_id {
        attributes.insert("span_id".to_string(), crate::telemetry::model::hex(&span_id));
    }
    let line = record.body.as_ref().map(AnyValue::as_string).unwrap_or_default();
    crate::logs::LogEntry {
        ts_ns: if record.timestamp_ns > 0 {
            record.timestamp_ns
        } else {
            record.observed_ns
        },
        line,
        attributes,
        labels: crate::tsdb::labels::canonicalize(labels),
    }
}
