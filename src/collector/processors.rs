use regex::Regex;

use crate::telemetry::model::{AnyValue, Attributes, LogRecord, MetricPoint, MetricValue, Span};

use super::config::CollectorConfig;

fn matches(pattern: &Option<String>, text: &str) -> bool {
    match pattern {
        Some(pattern) if !pattern.is_empty() => Regex::new(pattern).map(|regex| regex.is_match(text)).unwrap_or(false),
        _ => false,
    }
}

fn apply_attributes(target: &mut Attributes, config: &CollectorConfig) {
    if let Some(processor) = &config.processors.attributes {
        for action in &processor.actions {
            let value = action.value.clone().unwrap_or_default();
            match action.action.as_str() {
                "delete" => {
                    target.remove(&action.key);
                }
                "insert" => {
                    target.entry(action.key.clone()).or_insert(AnyValue::String(value));
                }
                "update" => {
                    if target.contains_key(&action.key) {
                        target.insert(action.key.clone(), AnyValue::String(value));
                    }
                }
                _ => {
                    target.insert(action.key.clone(), AnyValue::String(value));
                }
            }
        }
    }
    if let Some(processor) = &config.processors.resource {
        for (key, value) in &processor.attributes {
            target.insert(key.clone(), AnyValue::String(value.clone()));
        }
    }
    if let Some(processor) = &config.processors.transform {
        for statement in &processor.statements {
            if let Some(path) = &statement.set
                && let Some(key) = path.strip_prefix("attributes.")
            {
                target.insert(
                    key.to_string(),
                    AnyValue::String(statement.value.clone().unwrap_or_default()),
                );
            }
            if let Some(path) = &statement.delete
                && let Some(key) = path.strip_prefix("attributes.")
            {
                target.remove(key);
            }
        }
    }
}

fn apply_resource(target: &mut Attributes, config: &CollectorConfig) {
    if let Some(processor) = &config.processors.resource {
        for (key, value) in &processor.attributes {
            target.insert(key.clone(), AnyValue::String(value.clone()));
        }
    }
    if let Some(processor) = &config.processors.attributes {
        for action in &processor.actions {
            let value = action.value.clone().unwrap_or_default();
            match action.action.as_str() {
                "delete" => {
                    target.remove(&action.key);
                }
                "insert" => {
                    target.entry(action.key.clone()).or_insert(AnyValue::String(value));
                }
                "update" => {
                    if target.contains_key(&action.key) {
                        target.insert(action.key.clone(), AnyValue::String(value));
                    }
                }
                _ => {
                    target.insert(action.key.clone(), AnyValue::String(value));
                }
            }
        }
    }
    if let Some(processor) = &config.processors.transform {
        for statement in &processor.statements {
            if let Some(path) = &statement.set
                && let Some(key) = path.strip_prefix("resource.")
            {
                target.insert(
                    key.to_string(),
                    AnyValue::String(statement.value.clone().unwrap_or_default()),
                );
            }
            if let Some(path) = &statement.delete
                && let Some(key) = path.strip_prefix("resource.")
            {
                target.remove(key);
            }
        }
    }
}

pub fn memory_limit_exceeded(config: &CollectorConfig) -> bool {
    let Some(limiter) = &config.processors.memory_limiter else {
        return false;
    };
    let Ok(statm) = std::fs::read_to_string("/proc/self/statm") else {
        return false;
    };
    let resident_pages: u64 = statm
        .split_whitespace()
        .nth(1)
        .and_then(|value| value.parse().ok())
        .unwrap_or(0);
    let page_size = 4096u64;
    resident_pages.saturating_mul(page_size) > limiter.limit_mib.saturating_mul(1024 * 1024)
}

pub fn process_metrics(config: &CollectorConfig, points: &mut Vec<MetricPoint>) {
    for point in points.iter_mut() {
        let mut attrs = point.labels_as_attributes();
        apply_attributes(&mut attrs, config);
        point.labels = attrs.into_iter().map(|(key, value)| (key, value.as_string())).collect();
        apply_resource(&mut point.resource, config);
    }
    if let Some(filter) = &config.processors.filter {
        points.retain(|point| !matches(&filter.metrics_exclude, &point.name));
    }
}

pub fn process_logs(config: &CollectorConfig, records: &mut Vec<LogRecord>) {
    for record in records.iter_mut() {
        apply_attributes(&mut record.attributes, config);
        apply_resource(&mut record.resource, config);
    }
    if let Some(filter) = &config.processors.filter {
        records.retain(|record| {
            let line = record.body.as_ref().map(AnyValue::as_string).unwrap_or_default();
            !matches(&filter.logs_exclude, &line)
        });
    }
}

pub fn process_traces(config: &CollectorConfig, spans: &mut Vec<Span>) {
    for span in spans.iter_mut() {
        apply_attributes(&mut span.attributes, config);
        apply_resource(&mut span.resource, config);
    }
    if let Some(filter) = &config.processors.filter {
        spans.retain(|span| !matches(&filter.traces_exclude, &span.name));
    }
    if let Some(sampler) = &config.processors.probabilistic_sampler {
        let threshold = sampler.sampling_percentage.clamp(0.0, 100.0);
        spans.retain(|span| {
            let bucket = (span.trace_id[0] as f64 / 256.0) * 100.0;
            bucket < threshold
        });
    }
    if let Some(tail) = &config.processors.tail_sampling {
        let mut keep: std::collections::HashMap<[u8; 16], bool> = std::collections::HashMap::new();
        for span in spans.iter() {
            let is_error = span.status_code == 2;
            let entry = keep.entry(span.trace_id).or_insert(false);
            if tail.error_always && is_error {
                *entry = true;
            }
        }
        let mut kept_traces = 0usize;
        let mut seen: std::collections::HashSet<[u8; 16]> = std::collections::HashSet::new();
        let mut allowed: std::collections::HashSet<[u8; 16]> = std::collections::HashSet::new();
        for span in spans.iter() {
            if !seen.insert(span.trace_id) {
                continue;
            }
            if keep.get(&span.trace_id).copied().unwrap_or(false) {
                allowed.insert(span.trace_id);
            } else if kept_traces < tail.max_traces {
                kept_traces += 1;
                allowed.insert(span.trace_id);
            }
        }
        spans.retain(|span| allowed.contains(&span.trace_id));
    }
}

#[allow(clippy::type_complexity)]
pub fn points_to_remote_write(points: &[MetricPoint]) -> Vec<crate::ingest::remotewrite::RemoteWriteSeries> {
    use crate::tsdb::labels::canonicalize;

    let mut series: std::collections::BTreeMap<Vec<(String, String)>, Vec<(i64, f64)>> =
        std::collections::BTreeMap::new();
    for point in points {
        let mut labels: Vec<(String, String)> = vec![("__name__".to_string(), point.name.clone())];
        for (key, value) in &point.resource {
            let text = value.as_string();
            if !text.is_empty() && !matches!(value, AnyValue::Double(_) | AnyValue::Int(_)) {
                labels.push((crate::ingest::pipeline::label_name(key), text));
            }
        }
        for (key, value) in &point.labels {
            if !value.is_empty() {
                labels.push((key.clone(), value.clone()));
            }
        }
        let labels = canonicalize(labels);
        let sample = match &point.value {
            MetricValue::Gauge(value) => Some(*value),
            MetricValue::Sum { value, .. } => Some(*value),
            _ => None,
        };
        if let Some(value) = sample {
            series
                .entry(labels)
                .or_default()
                .push((point.time_ns / 1_000_000, value));
        }
    }
    series
        .into_iter()
        .map(|(labels, samples)| crate::ingest::remotewrite::RemoteWriteSeries { labels, samples })
        .collect()
}

impl MetricPoint {
    /// Labels viewed as typed attributes, used by attribute processors.
    fn labels_as_attributes(&self) -> Attributes {
        self.labels
            .iter()
            .map(|(key, value)| (key.clone(), AnyValue::String(value.clone())))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::telemetry::model::{AnyValue, MetricPoint, MetricValue, Scope, Span, SpanKind, Temporality};

    fn point(name: &str, value: f64) -> MetricPoint {
        MetricPoint {
            name: name.to_string(),
            description: String::new(),
            unit: String::new(),
            labels: [("job".to_string(), "api".to_string())].into_iter().collect(),
            start_ns: 0,
            time_ns: 1_000_000_000,
            value: MetricValue::Gauge(value),
            temporality: Temporality::Cumulative,
            exemplars: Vec::new(),
            resource: [("service.name".to_string(), AnyValue::String("shop".to_string()))]
                .into_iter()
                .collect(),
            scope: Scope::default(),
        }
    }

    fn span(trace_byte: u8, name: &str, status: u8) -> Span {
        Span {
            trace_id: [trace_byte; 16],
            span_id: [1; 8],
            parent_span_id: None,
            name: name.to_string(),
            kind: SpanKind::Server,
            start_ns: 0,
            end_ns: 1_000_000,
            attributes: Default::default(),
            events: Vec::new(),
            links: Vec::new(),
            status_code: status,
            status_message: String::new(),
            resource: Default::default(),
            scope: Scope::default(),
        }
    }

    fn config() -> CollectorConfig {
        serde_yaml::from_str(include_str!("../../config/collector.yaml")).unwrap()
    }

    #[test]
    fn attributes_resource_filter_and_transform() {
        let config = config();
        let mut points = vec![point("http_requests_total", 3.0), point("go_gc_duration", 1.0)];
        process_metrics(&config, &mut points);
        assert_eq!(points.len(), 1);
        let point = &points[0];
        assert!(point.labels.get("collector").map(String::as_str) == Some("rusttel"));
        assert!(
            point
                .resource
                .iter()
                .any(|(key, value)| key == "deployment.environment" && value.as_string() == "local")
        );
        assert!(
            point
                .resource
                .iter()
                .any(|(key, value)| key == "collected_by" && value.as_string() == "rusttel-collector")
        );

        let remote = points_to_remote_write(&points);
        assert_eq!(remote.len(), 1);
        assert!(
            remote[0]
                .labels
                .iter()
                .any(|(key, value)| key == "__name__" && value == "http_requests_total")
        );
        assert_eq!(remote[0].samples, vec![(1000, 3.0)]);
    }

    #[test]
    fn tail_sampling_keeps_errors_and_bounds_count() {
        let mut config = config();
        config.processors.probabilistic_sampler = None;
        config.processors.tail_sampling = Some(crate::collector::config::TailSampling {
            max_traces: 2,
            error_always: true,
        });
        let mut spans = vec![
            span(1, "ok-1", 0),
            span(2, "ok-2", 0),
            span(3, "ok-3", 0),
            span(4, "error", 2),
            span(5, "filtered", 0),
        ];
        // Disable the trace name filter so the count assertion sees every kept trace.
        config.processors.filter = None;
        process_traces(&config, &mut spans);
        let trace_ids: std::collections::HashSet<u8> = spans.iter().map(|span| span.trace_id[0]).collect();
        assert!(trace_ids.contains(&4), "error trace must always be kept");
        assert_eq!(trace_ids.len(), 3, "max_traces=2 plus the always-kept error trace");
    }
}
