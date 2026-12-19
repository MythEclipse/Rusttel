use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;

use crate::telemetry::model::{MetricPoint, MetricValue, Temporality};
use crate::tsdb::Tsdb;
use crate::tsdb::labels::{LabelSet, canonicalize, fingerprint};

/// In-memory accumulator converting OTLP delta temporality into cumulative values.
#[derive(Default)]
pub struct DeltaState {
    values: Mutex<HashMap<u64, f64>>,
}

impl DeltaState {
    pub fn accumulate(&self, labels: &LabelSet, value: f64) -> f64 {
        let fp = fingerprint(labels);
        let mut map = self.values.lock().expect("delta state poisoned");
        let entry = map.entry(fp).or_insert(0.0);
        *entry += value;
        *entry
    }
}

/// Normalize an OTel attribute name into a Prometheus label name.
pub fn label_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for (index, ch) in name.chars().enumerate() {
        let ch = if ch.is_ascii_alphanumeric() || ch == '_' {
            ch
        } else {
            '_'
        };
        if index == 0 && ch.is_ascii_digit() {
            out.push('_');
        }
        out.push(ch);
    }
    if out.is_empty() {
        out.push('_');
    }
    out
}

fn base_labels(point: &MetricPoint) -> LabelSet {
    let mut labels: LabelSet = Vec::new();
    for (name, value) in &point.resource {
        let text = value.as_string();
        if !text.is_empty() {
            labels.push((label_name(name), text));
        }
    }
    for (name, value) in &point.labels {
        if !value.is_empty() {
            labels.push((label_name(name), value.clone()));
        }
    }
    if let Some(service) = point.resource.get("service.name").map(|v| v.as_string())
        && !labels.iter().any(|(name, _)| name == "job")
    {
        labels.push(("job".to_string(), service));
    }
    if let Some(instance) = point.resource.get("service.instance.id").map(|v| v.as_string())
        && !labels.iter().any(|(name, _)| name == "instance")
    {
        labels.push(("instance".to_string(), instance));
    }
    labels
}

fn with_name(base: &LabelSet, name: &str, extra: Option<(&str, String)>) -> LabelSet {
    let mut labels = base.clone();
    labels.push(("__name__".to_string(), name.to_string()));
    if let Some((key, value)) = extra {
        labels.push((key.to_string(), value));
    }
    canonicalize(labels)
}

/// Append OTLP metric points into the TSDB. Returns the number of samples written.
pub fn apply_metrics(tsdb: &Tsdb, points: &[MetricPoint], delta: &DeltaState) -> Result<usize, String> {
    let mut written = 0usize;
    for point in points {
        let base = base_labels(point);
        let time_ms = point.time_ns / 1_000_000;
        match &point.value {
            MetricValue::Gauge(value) => {
                let labels = with_name(&base, &point.name, None);
                tsdb.append(labels, &[(time_ms, *value)])?;
                written += 1;
            }
            MetricValue::Sum { value, .. } => {
                let labels = with_name(&base, &point.name, None);
                let value = if point.temporality == Temporality::Delta {
                    delta.accumulate(&labels, *value)
                } else {
                    *value
                };
                tsdb.append(labels, &[(time_ms, value)])?;
                written += 1;
            }
            MetricValue::Histogram { count, sum, buckets } => {
                let mut cumulative = 0u64;
                for (bound, bucket_count) in buckets {
                    cumulative += *bucket_count;
                    let le = if bound.is_infinite() {
                        "+Inf".to_string()
                    } else {
                        format!("{bound}")
                    };
                    let labels = with_name(&base, &format!("{}_bucket", point.name), Some(("le", le)));
                    let value = cumulative as f64;
                    let value = if point.temporality == Temporality::Delta {
                        delta.accumulate(&labels, value)
                    } else {
                        value
                    };
                    tsdb.append(labels, &[(time_ms, value)])?;
                    written += 1;
                }
                let count_labels = with_name(&base, &format!("{}_count", point.name), None);
                let count_value = if point.temporality == Temporality::Delta {
                    delta.accumulate(&count_labels, *count as f64)
                } else {
                    *count as f64
                };
                tsdb.append(count_labels, &[(time_ms, count_value)])?;
                written += 1;
                if let Some(sum) = sum {
                    let sum_labels = with_name(&base, &format!("{}_sum", point.name), None);
                    let sum_value = if point.temporality == Temporality::Delta {
                        delta.accumulate(&sum_labels, *sum)
                    } else {
                        *sum
                    };
                    tsdb.append(sum_labels, &[(time_ms, sum_value)])?;
                    written += 1;
                }
            }
            MetricValue::Summary { count, sum, quantiles } => {
                let sum_labels = with_name(&base, &format!("{}_sum", point.name), None);
                tsdb.append(sum_labels, &[(time_ms, *sum)])?;
                let count_labels = with_name(&base, &format!("{}_count", point.name), None);
                tsdb.append(count_labels, &[(time_ms, *count as f64)])?;
                written += 2;
                for (quantile, value) in quantiles {
                    let labels = with_name(&base, &point.name, Some(("quantile", format!("{quantile}"))));
                    tsdb.append(labels, &[(time_ms, *value)])?;
                    written += 1;
                }
            }
        }
    }
    Ok(written)
}

/// Group exposition samples by series for bulk appends.
pub fn group_samples(
    samples: Vec<(LabelSet, f64, Option<i64>)>,
    default_time_ms: i64,
) -> BTreeMap<LabelSet, Vec<(i64, f64)>> {
    let mut grouped: BTreeMap<LabelSet, Vec<(i64, f64)>> = BTreeMap::new();
    for (labels, value, timestamp) in samples {
        grouped
            .entry(canonicalize(labels))
            .or_default()
            .push((timestamp.unwrap_or(default_time_ms), value));
    }
    grouped
}
