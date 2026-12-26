use laravel::http::{Request, Response};
use laravel::prelude::*;
use serde_json::json;

use crate::telemetry::model::{AnyValue, Attributes, Span, hex};

use super::telemetry_common::{bad_request, internal_error, query_value, tenant_of};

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

pub async fn search(request: Request) -> Response {
    let tenant = tenant_of(&request).await;
    let query_text = query_value(&request, "q").unwrap_or_default();
    let filter = match crate::traces::traceql::parse(&query_text) {
        Ok(filter) => filter,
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
        .unwrap_or(20)
        .clamp(1, 1000);
    let store = match crate::traces::for_tenant(&tenant) {
        Ok(store) => store,
        Err(error) => return internal_error(error),
    };
    if let Err(error) = super::tiering::prefetch_traces(&tenant, &store, start_ns, end_ns).await {
        return internal_error(error);
    }
    let summaries = store.search(&filter, start_ns, end_ns, limit);
    let traces: Vec<serde_json::Value> = summaries
        .into_iter()
        .map(|summary| {
            json!({
                "traceID": summary.trace_id,
                "rootServiceName": summary.root_service,
                "rootTraceName": summary.root_span,
                "startTimeUnixNano": summary.start_ns.to_string(),
                "durationMs": summary.duration_ns / 1_000_000,
                "spanCount": summary.span_count,
                "errorCount": summary.error_count,
            })
        })
        .collect();
    Json(json!({ "traces": traces, "metrics": {} })).into_response()
}

pub async fn get_trace(tenant: &str, trace_id: &str) -> Response {
    let store = match crate::traces::for_tenant(tenant) {
        Ok(store) => store,
        Err(error) => return internal_error(error),
    };
    if let Err(error) = super::tiering::prefetch_traces(tenant, &store, 0, i64::MAX).await {
        return internal_error(error);
    }
    let spans = store.get_trace(trace_id, 0, i64::MAX);
    if spans.is_empty() {
        return (StatusCode::NOT_FOUND, Json(json!({ "message": "trace not found" }))).into_response();
    }
    Json(json!({ "batches": batches(&spans) })).into_response()
}

pub async fn trace_by_id(Params(id): Params<String>, request: Request) -> Response {
    let tenant = tenant_of(&request).await;
    get_trace(&tenant, &id).await
}

pub async fn trace_by_id_v2(Params(id): Params<String>, request: Request) -> Response {
    let tenant = tenant_of(&request).await;
    get_trace(&tenant, &id).await
}

pub async fn echo() -> Response {
    Json(json!({ "status": "ok" })).into_response()
}

fn batches(spans: &[Span]) -> Vec<serde_json::Value> {
    use std::collections::BTreeMap;
    let mut grouped: BTreeMap<String, Vec<&Span>> = BTreeMap::new();
    for span in spans {
        let key = format!("{}\u{0}{}", span.service_name(), span.scope.name);
        grouped.entry(key).or_default().push(span);
    }
    grouped
        .into_values()
        .map(|group| {
            let first = group[0];
            let mut resource_attributes = attributes_json(&first.resource);
            resource_attributes.sort_by(|a, b| a["key"].as_str().cmp(&b["key"].as_str()));
            json!({
                "resource": { "attributes": resource_attributes },
                "scopeSpans": [{
                    "scope": { "name": first.scope.name, "version": first.scope.version },
                    "spans": group.iter().map(|span| span_json(span)).collect::<Vec<_>>(),
                }],
            })
        })
        .collect()
}

fn span_json(span: &Span) -> serde_json::Value {
    let mut attributes = attributes_json(&span.attributes);
    attributes.sort_by(|a, b| a["key"].as_str().cmp(&b["key"].as_str()));
    json!({
        "traceId": hex(&span.trace_id),
        "spanId": hex(&span.span_id),
        "parentSpanId": span.parent_span_id.as_ref().map(|id| hex(id)).unwrap_or_default(),
        "name": span.name,
        "kind": kind_to_i32(span.kind),
        "startTimeUnixNano": span.start_ns.to_string(),
        "endTimeUnixNano": span.end_ns.to_string(),
        "attributes": attributes,
        "events": span.events.iter().map(|event| json!({
            "timeUnixNano": event.time_ns.to_string(),
            "name": event.name,
            "attributes": attributes_json(&event.attributes),
        })).collect::<Vec<_>>(),
        "links": span.links.iter().map(|link| json!({
            "traceId": hex(&link.trace_id),
            "spanId": hex(&link.span_id),
            "attributes": attributes_json(&link.attributes),
        })).collect::<Vec<_>>(),
        "status": { "code": span.status_code, "message": span.status_message },
    })
}

fn kind_to_i32(kind: crate::telemetry::model::SpanKind) -> i32 {
    use crate::telemetry::model::SpanKind;
    match kind {
        SpanKind::Unspecified => 0,
        SpanKind::Internal => 1,
        SpanKind::Server => 2,
        SpanKind::Client => 3,
        SpanKind::Producer => 4,
        SpanKind::Consumer => 5,
    }
}

fn attributes_json(attributes: &Attributes) -> Vec<serde_json::Value> {
    attributes
        .iter()
        .map(|(key, value)| json!({ "key": key, "value": any_value_json(value) }))
        .collect()
}

fn any_value_json(value: &AnyValue) -> serde_json::Value {
    match value {
        AnyValue::String(text) => json!({ "stringValue": text }),
        AnyValue::Bool(flag) => json!({ "boolValue": flag }),
        AnyValue::Int(number) => json!({ "intValue": number.to_string() }),
        AnyValue::Double(number) => json!({ "doubleValue": number }),
        AnyValue::Array(values) => json!({
            "arrayValue": { "values": values.iter().map(any_value_json).collect::<Vec<_>>() }
        }),
        AnyValue::Bytes(bytes) => {
            use base64::Engine as _;
            json!({ "bytesValue": base64::engine::general_purpose::STANDARD.encode(bytes) })
        }
    }
}

/// Service graph derived from parent/child span relationships in the window.
pub async fn service_graph(request: Request) -> Response {
    let tenant = tenant_of(&request).await;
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
    let store = match crate::traces::for_tenant(&tenant) {
        Ok(store) => store,
        Err(error) => return internal_error(error),
    };
    if let Err(error) = super::tiering::prefetch_traces(&tenant, &store, start_ns, end_ns).await {
        return internal_error(error);
    }
    let spans = store.all_spans_range(start_ns, end_ns);
    use std::collections::{BTreeMap, BTreeSet, HashMap};
    let mut services_by_span: HashMap<String, String> = HashMap::new();
    let mut nodes: BTreeSet<String> = BTreeSet::new();
    for span in &spans {
        let service = span.service_name();
        nodes.insert(service.clone());
        services_by_span.insert(hex(&span.span_id), service);
    }
    let mut edges: BTreeMap<(String, String), (u64, u64, f64)> = BTreeMap::new();
    for span in &spans {
        let Some(parent_id) = span.parent_span_id else { continue };
        let Some(parent_service) = services_by_span.get(&hex(&parent_id)) else {
            continue;
        };
        let child_service = span.service_name();
        if parent_service == &child_service {
            continue;
        }
        let entry = edges
            .entry((parent_service.clone(), child_service))
            .or_insert((0, 0, 0.0));
        entry.0 += 1;
        if span.status_code == 2 {
            entry.1 += 1;
        }
        entry.2 += span.duration_ns() as f64 / 1_000_000.0;
    }
    let nodes_json: Vec<serde_json::Value> = nodes
        .iter()
        .map(|service| json!({ "id": service, "service": service }))
        .collect();
    let edges_json: Vec<serde_json::Value> = edges
        .into_iter()
        .map(|((source, target), (count, errors, duration_sum))| {
            json!({
                "source": source,
                "target": target,
                "count": count,
                "errorCount": errors,
                "avgDurationMs": if count > 0 { duration_sum / count as f64 } else { 0.0 },
            })
        })
        .collect();
    Json(json!({ "nodes": nodes_json, "edges": edges_json })).into_response()
}
