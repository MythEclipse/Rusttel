use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use crate::telemetry::model::{Span, hex};
use crate::tsdb::Tsdb;
use crate::tsdb::labels::canonicalize;

const BUCKETS: &[f64] = &[0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0];

#[derive(Default)]
struct CounterState {
    values: HashMap<String, f64>,
}

fn counters() -> &'static Mutex<HashMap<String, CounterState>> {
    static STATE: OnceLock<Mutex<HashMap<String, CounterState>>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn increment(tenant: &str, key: &str, delta: f64) -> f64 {
    let mut map = counters().lock().expect("trace metrics state poisoned");
    let state = map.entry(tenant.to_string()).or_default();
    let entry = state.values.entry(key.to_string()).or_insert(0.0);
    *entry += delta;
    *entry
}

fn kind_name(kind: i32) -> &'static str {
    match kind {
        1 => "internal",
        2 => "server",
        3 => "client",
        4 => "producer",
        5 => "consumer",
        _ => "unspecified",
    }
}

/// Generate RED span metrics and service-graph edges from a batch of spans and
/// append them to the metrics TSDB. Returns the number of samples written.
pub fn record_span_metrics(tenant: &str, tsdb: &Tsdb, spans: &[Span], now_ms: i64) -> Result<usize, String> {
    let mut written = 0usize;
    let mut service_by_span: HashMap<String, String> = HashMap::new();
    for span in spans {
        service_by_span.insert(hex(&span.span_id), span.service_name());
    }

    for span in spans {
        let service = span.service_name();
        let status = match span.status_code {
            1 => "ok",
            2 => "error",
            _ => "unset",
        };
        let kind = kind_name(span.kind as i32);
        let base: Vec<(String, String)> = vec![
            ("service_name".to_string(), service.clone()),
            ("span_name".to_string(), span.name.clone()),
            ("span_kind".to_string(), kind.to_string()),
            ("status_code".to_string(), status.to_string()),
        ];

        let mut calls_labels = base.clone();
        calls_labels.push(("__name__".to_string(), "traces_span_metrics_calls_total".to_string()));
        let calls_labels = canonicalize(calls_labels);
        let key = format!("calls:{}", label_key(&calls_labels));
        let value = increment(tenant, &key, 1.0);
        tsdb.append(calls_labels, &[(now_ms, value)])?;
        written += 1;

        let duration_seconds = span.duration_ns() as f64 / 1_000_000_000.0;
        for le in BUCKETS {
            if duration_seconds <= *le {
                let mut labels = base.clone();
                labels.push(("le".to_string(), le.to_string()));
                labels.push((
                    "__name__".to_string(),
                    "traces_span_metrics_duration_seconds_bucket".to_string(),
                ));
                let labels = canonicalize(labels);
                let key = format!("bucket:{}", label_key(&labels));
                let value = increment(tenant, &key, 1.0);
                tsdb.append(labels, &[(now_ms, value)])?;
                written += 1;
            }
        }
        {
            let mut labels = base.clone();
            labels.push(("le".to_string(), "+Inf".to_string()));
            labels.push((
                "__name__".to_string(),
                "traces_span_metrics_duration_seconds_bucket".to_string(),
            ));
            let labels = canonicalize(labels);
            let key = format!("bucket:{}", label_key(&labels));
            let value = increment(tenant, &key, 1.0);
            tsdb.append(labels, &[(now_ms, value)])?;
            written += 1;
        }
        {
            let mut labels = base.clone();
            labels.push((
                "__name__".to_string(),
                "traces_span_metrics_duration_seconds_sum".to_string(),
            ));
            let labels = canonicalize(labels);
            let key = format!("sum:{}", label_key(&labels));
            let value = increment(tenant, &key, duration_seconds);
            tsdb.append(labels, &[(now_ms, value)])?;
            written += 1;
        }
        {
            let mut labels = base.clone();
            labels.push((
                "__name__".to_string(),
                "traces_span_metrics_duration_seconds_count".to_string(),
            ));
            let labels = canonicalize(labels);
            let key = format!("count:{}", label_key(&labels));
            let value = increment(tenant, &key, 1.0);
            tsdb.append(labels, &[(now_ms, value)])?;
            written += 1;
        }

        if let Some(parent_id) = &span.parent_span_id
            && let Some(client) = service_by_span.get(&hex(parent_id))
            && client != &service
        {
            let edge_labels = canonicalize(vec![
                ("__name__".to_string(), "traces_service_graph_request_total".to_string()),
                ("client".to_string(), client.clone()),
                ("server".to_string(), service.clone()),
            ]);
            let key = format!("edge:{}", label_key(&edge_labels));
            let value = increment(tenant, &key, 1.0);
            tsdb.append(edge_labels, &[(now_ms, value)])?;
            written += 1;
        }
    }
    Ok(written)
}

fn label_key(labels: &[(String, String)]) -> String {
    labels
        .iter()
        .filter(|(name, _)| name != "__name__")
        .map(|(name, value)| format!("{name}={value}"))
        .collect::<Vec<_>>()
        .join(",")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::telemetry::model::{AnyValue, Attributes, Scope, SpanKind};
    use std::collections::BTreeMap;

    #[allow(clippy::too_many_arguments)]
    fn span(
        trace: u8,
        span_id: u8,
        parent: Option<u8>,
        service: &str,
        name: &str,
        start: i64,
        end: i64,
        status: u8,
    ) -> Span {
        let mut trace_id = [0u8; 16];
        trace_id[15] = trace;
        let mut span_id_bytes = [0u8; 8];
        span_id_bytes[7] = span_id;
        let parent_span_id = parent.map(|value| {
            let mut bytes = [0u8; 8];
            bytes[7] = value;
            bytes
        });
        let mut resource: Attributes = BTreeMap::new();
        resource.insert("service.name".into(), AnyValue::String(service.into()));
        Span {
            trace_id,
            span_id: span_id_bytes,
            parent_span_id,
            name: name.into(),
            kind: SpanKind::Server,
            start_ns: start,
            end_ns: end,
            attributes: Attributes::new(),
            events: vec![],
            links: vec![],
            status_code: status,
            status_message: String::new(),
            resource,
            scope: Scope::default(),
        }
    }

    #[test]
    fn generates_span_metrics_and_edges() {
        let dir = std::env::temp_dir().join(format!("rusttel-spanmetrics-{}", ulid::Ulid::generate()));
        std::fs::create_dir_all(&dir).unwrap();
        let tsdb = Tsdb::open(&dir, "t").unwrap();
        let spans = vec![
            span(1, 1, None, "api", "GET /users", 0, 50_000_000, 0),
            span(1, 2, Some(1), "db", "SELECT", 1_000_000, 20_000_000, 2),
        ];
        let written = record_span_metrics("t", &tsdb, &spans, 1_000).unwrap();
        assert!(written > 0);
        let series = tsdb.series(
            &[crate::tsdb::labels::Matcher::new(
                "__name__",
                crate::tsdb::labels::MatchOp::Equal,
                "traces_service_graph_request_total",
            )
            .unwrap()],
            i64::MIN,
            i64::MAX,
        );
        assert_eq!(series.len(), 1);
        let calls = tsdb.series(
            &[crate::tsdb::labels::Matcher::new(
                "__name__",
                crate::tsdb::labels::MatchOp::Equal,
                "traces_span_metrics_calls_total",
            )
            .unwrap()],
            i64::MIN,
            i64::MAX,
        );
        assert_eq!(calls.len(), 2);
        let _ = std::fs::remove_dir_all(dir);
    }
}
