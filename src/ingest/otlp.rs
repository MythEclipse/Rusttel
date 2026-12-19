use std::collections::BTreeMap;

use opentelemetry_proto::tonic::collector::logs::v1::ExportLogsServiceRequest;
use opentelemetry_proto::tonic::collector::metrics::v1::ExportMetricsServiceRequest;
use opentelemetry_proto::tonic::collector::trace::v1::ExportTraceServiceRequest;
use opentelemetry_proto::tonic::common::v1::{self as common, any_value::Value as ProtoValue};
use prost::Message;

use crate::telemetry::model::{
    AnyValue, Attributes, Exemplar, LogRecord, MetricPoint, MetricValue, Scope, Span, SpanEvent, SpanKind, SpanLink,
    Temporality,
};

fn any_value(value: &common::AnyValue) -> AnyValue {
    match &value.value {
        Some(ProtoValue::StringValue(text)) => AnyValue::String(text.clone()),
        Some(ProtoValue::BoolValue(flag)) => AnyValue::Bool(*flag),
        Some(ProtoValue::IntValue(number)) => AnyValue::Int(*number),
        Some(ProtoValue::DoubleValue(number)) => AnyValue::Double(*number),
        Some(ProtoValue::ArrayValue(array)) => AnyValue::Array(array.values.iter().map(any_value).collect()),
        Some(ProtoValue::KvlistValue(list)) => AnyValue::String(
            list.values
                .iter()
                .map(|entry| {
                    format!(
                        "{}={}",
                        entry.key,
                        entry
                            .value
                            .as_ref()
                            .map(any_value)
                            .map(|v| v.as_string())
                            .unwrap_or_default()
                    )
                })
                .collect::<Vec<_>>()
                .join(","),
        ),
        Some(ProtoValue::BytesValue(bytes)) => AnyValue::Bytes(bytes.clone()),
        _ => AnyValue::String(String::new()),
    }
}

fn attributes(values: &[common::KeyValue]) -> Attributes {
    let mut out = BTreeMap::new();
    for entry in values {
        if let Some(value) = &entry.value {
            out.insert(entry.key.clone(), any_value(value));
        }
    }
    out
}

fn string_labels(values: &[common::KeyValue]) -> BTreeMap<String, String> {
    attributes(values)
        .into_iter()
        .map(|(key, value)| (key, value.as_string()))
        .collect()
}

fn scope(scope: Option<&common::InstrumentationScope>) -> Scope {
    match scope {
        Some(scope) => Scope {
            name: scope.name.clone(),
            version: scope.version.clone(),
            attributes: attributes(&scope.attributes),
        },
        None => Scope::default(),
    }
}

fn temporality(value: i32) -> Temporality {
    match value {
        1 => Temporality::Delta,
        _ => Temporality::Cumulative,
    }
}

fn fixed<const N: usize>(bytes: &[u8]) -> Option<[u8; N]> {
    if bytes.len() == N {
        let mut out = [0u8; N];
        out.copy_from_slice(bytes);
        Some(out)
    } else {
        None
    }
}

fn exemplars(values: &[opentelemetry_proto::tonic::metrics::v1::Exemplar]) -> Vec<Exemplar> {
    values
        .iter()
        .map(|exemplar| Exemplar {
            trace_id: fixed(&exemplar.trace_id),
            span_id: fixed(&exemplar.span_id),
            time_ns: exemplar.time_unix_nano as i64,
            value: match &exemplar.value {
                Some(opentelemetry_proto::tonic::metrics::v1::exemplar::Value::AsDouble(value)) => *value,
                Some(opentelemetry_proto::tonic::metrics::v1::exemplar::Value::AsInt(value)) => *value as f64,
                None => 0.0,
            },
            filtered_attributes: string_labels(&exemplar.filtered_attributes),
        })
        .collect()
}

/// Convert an OTLP ExportMetricsServiceRequest into canonical metric points.
pub fn metrics_from_request(request: ExportMetricsServiceRequest) -> Vec<MetricPoint> {
    let mut out = Vec::new();
    for resource_metrics in request.resource_metrics {
        let resource = resource_metrics
            .resource
            .as_ref()
            .map(|resource| attributes(&resource.attributes))
            .unwrap_or_default();
        for scope_metrics in resource_metrics.scope_metrics {
            let scope = scope(scope_metrics.scope.as_ref());
            for metric in scope_metrics.metrics {
                let Some(data) = metric.data else { continue };
                match data {
                    opentelemetry_proto::tonic::metrics::v1::metric::Data::Gauge(gauge) => {
                        for point in gauge.data_points {
                            let value = number_value(&point);
                            out.push(MetricPoint {
                                name: metric.name.clone(),
                                description: metric.description.clone(),
                                unit: metric.unit.clone(),
                                labels: string_labels(&point.attributes),
                                start_ns: point.start_time_unix_nano as i64,
                                time_ns: point.time_unix_nano as i64,
                                value: MetricValue::Gauge(value),
                                temporality: Temporality::Cumulative,
                                exemplars: exemplars(&point.exemplars),
                                resource: resource.clone(),
                                scope: scope.clone(),
                            });
                        }
                    }
                    opentelemetry_proto::tonic::metrics::v1::metric::Data::Sum(sum) => {
                        let temporality = temporality(sum.aggregation_temporality);
                        for point in sum.data_points {
                            let value = number_value(&point);
                            out.push(MetricPoint {
                                name: metric.name.clone(),
                                description: metric.description.clone(),
                                unit: metric.unit.clone(),
                                labels: string_labels(&point.attributes),
                                start_ns: point.start_time_unix_nano as i64,
                                time_ns: point.time_unix_nano as i64,
                                value: MetricValue::Sum {
                                    value,
                                    monotonic: sum.is_monotonic,
                                },
                                temporality,
                                exemplars: exemplars(&point.exemplars),
                                resource: resource.clone(),
                                scope: scope.clone(),
                            });
                        }
                    }
                    opentelemetry_proto::tonic::metrics::v1::metric::Data::Histogram(histogram) => {
                        let temporality = temporality(histogram.aggregation_temporality);
                        for point in histogram.data_points {
                            let mut buckets: Vec<(f64, u64)> = point
                                .bucket_counts
                                .iter()
                                .enumerate()
                                .map(|(index, count)| {
                                    let bound = point.explicit_bounds.get(index).copied().unwrap_or(f64::INFINITY);
                                    (bound, *count)
                                })
                                .collect();
                            if buckets.len() < point.explicit_bounds.len() + 1 {
                                buckets.push((f64::INFINITY, 0));
                            }
                            out.push(MetricPoint {
                                name: metric.name.clone(),
                                description: metric.description.clone(),
                                unit: metric.unit.clone(),
                                labels: string_labels(&point.attributes),
                                start_ns: point.start_time_unix_nano as i64,
                                time_ns: point.time_unix_nano as i64,
                                value: MetricValue::Histogram {
                                    count: point.count,
                                    sum: point.sum,
                                    buckets,
                                },
                                temporality,
                                exemplars: exemplars(&point.exemplars),
                                resource: resource.clone(),
                                scope: scope.clone(),
                            });
                        }
                    }
                    opentelemetry_proto::tonic::metrics::v1::metric::Data::Summary(summary) => {
                        for point in summary.data_points {
                            let quantiles = point
                                .quantile_values
                                .iter()
                                .map(|quantile| (quantile.quantile, quantile.value))
                                .collect();
                            out.push(MetricPoint {
                                name: metric.name.clone(),
                                description: metric.description.clone(),
                                unit: metric.unit.clone(),
                                labels: string_labels(&point.attributes),
                                start_ns: point.start_time_unix_nano as i64,
                                time_ns: point.time_unix_nano as i64,
                                value: MetricValue::Summary {
                                    count: point.count,
                                    sum: point.sum,
                                    quantiles,
                                },
                                temporality: Temporality::Cumulative,
                                exemplars: Vec::new(),
                                resource: resource.clone(),
                                scope: scope.clone(),
                            });
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    out
}

fn number_value(point: &opentelemetry_proto::tonic::metrics::v1::NumberDataPoint) -> f64 {
    match &point.value {
        Some(opentelemetry_proto::tonic::metrics::v1::number_data_point::Value::AsDouble(value)) => *value,
        Some(opentelemetry_proto::tonic::metrics::v1::number_data_point::Value::AsInt(value)) => *value as f64,
        None => 0.0,
    }
}

pub fn decode_metrics_proto(bytes: &[u8]) -> Result<Vec<MetricPoint>, String> {
    let request = ExportMetricsServiceRequest::decode(bytes)
        .map_err(|error| format!("invalid OTLP metrics protobuf: {error}"))?;
    Ok(metrics_from_request(request))
}

pub fn decode_metrics_json(bytes: &[u8]) -> Result<Vec<MetricPoint>, String> {
    let request: ExportMetricsServiceRequest =
        serde_json::from_slice(bytes).map_err(|error| format!("invalid OTLP metrics JSON: {error}"))?;
    Ok(metrics_from_request(request))
}

/// Convert an OTLP ExportTraceServiceRequest into canonical spans.
pub fn traces_from_request(request: ExportTraceServiceRequest) -> Vec<Span> {
    let mut out = Vec::new();
    for resource_spans in request.resource_spans {
        let resource = resource_spans
            .resource
            .as_ref()
            .map(|resource| attributes(&resource.attributes))
            .unwrap_or_default();
        for scope_spans in resource_spans.scope_spans {
            let scope = scope(scope_spans.scope.as_ref());
            for span in scope_spans.spans {
                let Some(trace_id) = fixed::<16>(&span.trace_id) else {
                    continue;
                };
                let Some(span_id) = fixed::<8>(&span.span_id) else {
                    continue;
                };
                let parent_span_id = fixed::<8>(&span.parent_span_id);
                let events = span
                    .events
                    .iter()
                    .map(|event| SpanEvent {
                        time_ns: event.time_unix_nano as i64,
                        name: event.name.clone(),
                        attributes: attributes(&event.attributes),
                    })
                    .collect();
                let links = span
                    .links
                    .iter()
                    .filter_map(|link| {
                        Some(SpanLink {
                            trace_id: fixed::<16>(&link.trace_id)?,
                            span_id: fixed::<8>(&link.span_id)?,
                            attributes: attributes(&link.attributes),
                        })
                    })
                    .collect();
                let (status_code, status_message) = match &span.status {
                    Some(status) => (status.code as u8, status.message.clone()),
                    None => (0, String::new()),
                };
                out.push(Span {
                    trace_id,
                    span_id,
                    parent_span_id,
                    name: span.name,
                    kind: SpanKind::from_i32(span.kind),
                    start_ns: span.start_time_unix_nano as i64,
                    end_ns: span.end_time_unix_nano as i64,
                    attributes: attributes(&span.attributes),
                    events,
                    links,
                    status_code,
                    status_message,
                    resource: resource.clone(),
                    scope: scope.clone(),
                });
            }
        }
    }
    out
}

pub fn decode_traces_proto(bytes: &[u8]) -> Result<Vec<Span>, String> {
    let request =
        ExportTraceServiceRequest::decode(bytes).map_err(|error| format!("invalid OTLP traces protobuf: {error}"))?;
    Ok(traces_from_request(request))
}

pub fn decode_traces_json(bytes: &[u8]) -> Result<Vec<Span>, String> {
    let request: ExportTraceServiceRequest =
        serde_json::from_slice(bytes).map_err(|error| format!("invalid OTLP traces JSON: {error}"))?;
    Ok(traces_from_request(request))
}

/// Convert an OTLP ExportLogsServiceRequest into canonical log records.
pub fn logs_from_request(request: ExportLogsServiceRequest) -> Vec<LogRecord> {
    let mut out = Vec::new();
    for resource_logs in request.resource_logs {
        let resource = resource_logs
            .resource
            .as_ref()
            .map(|resource| attributes(&resource.attributes))
            .unwrap_or_default();
        for scope_logs in resource_logs.scope_logs {
            let scope = scope(scope_logs.scope.as_ref());
            for record in scope_logs.log_records {
                out.push(LogRecord {
                    timestamp_ns: record.time_unix_nano as i64,
                    observed_ns: record.observed_time_unix_nano as i64,
                    trace_id: fixed::<16>(&record.trace_id),
                    span_id: fixed::<8>(&record.span_id),
                    severity_text: record.severity_text,
                    severity_number: record.severity_number as u8,
                    body: record.body.as_ref().map(any_value),
                    attributes: attributes(&record.attributes),
                    resource: resource.clone(),
                    scope: scope.clone(),
                    event_name: record.event_name,
                });
            }
        }
    }
    out
}

pub fn decode_logs_proto(bytes: &[u8]) -> Result<Vec<LogRecord>, String> {
    let request =
        ExportLogsServiceRequest::decode(bytes).map_err(|error| format!("invalid OTLP logs protobuf: {error}"))?;
    Ok(logs_from_request(request))
}

pub fn decode_logs_json(bytes: &[u8]) -> Result<Vec<LogRecord>, String> {
    let request: ExportLogsServiceRequest =
        serde_json::from_slice(bytes).map_err(|error| format!("invalid OTLP logs JSON: {error}"))?;
    Ok(logs_from_request(request))
}

#[cfg(test)]
mod tests {
    use super::*;
    use opentelemetry_proto::tonic::common::v1::AnyValue as ProtoAny;
    use opentelemetry_proto::tonic::metrics::v1::{
        Gauge, Metric, NumberDataPoint, ResourceMetrics, ScopeMetrics, metric::Data,
        number_data_point::Value as NumberValue,
    };

    #[test]
    fn converts_gauge_metrics() {
        let request = ExportMetricsServiceRequest {
            resource_metrics: vec![ResourceMetrics {
                resource: Some(opentelemetry_proto::tonic::resource::v1::Resource {
                    attributes: vec![common::KeyValue {
                        key: "service.name".into(),
                        value: Some(ProtoAny {
                            value: Some(ProtoValue::StringValue("api".into())),
                        }),
                        ..Default::default()
                    }],
                    ..Default::default()
                }),
                scope_metrics: vec![ScopeMetrics {
                    scope: None,
                    metrics: vec![Metric {
                        name: "requests".into(),
                        description: String::new(),
                        unit: "1".into(),
                        metadata: Vec::new(),
                        data: Some(Data::Gauge(Gauge {
                            data_points: vec![NumberDataPoint {
                                attributes: vec![common::KeyValue {
                                    key: "method".into(),
                                    value: Some(ProtoAny {
                                        value: Some(ProtoValue::StringValue("GET".into())),
                                    }),
                                    ..Default::default()
                                }],
                                start_time_unix_nano: 0,
                                time_unix_nano: 5_000_000_000,
                                exemplars: Vec::new(),
                                flags: 0,
                                value: Some(NumberValue::AsInt(42)),
                            }],
                        })),
                    }],
                    schema_url: String::new(),
                }],
                schema_url: String::new(),
            }],
        };
        let mut bytes = Vec::new();
        request.encode(&mut bytes).unwrap();
        let points = decode_metrics_proto(&bytes).unwrap();
        assert_eq!(points.len(), 1);
        assert_eq!(points[0].name, "requests");
        assert_eq!(points[0].labels.get("method").unwrap(), "GET");
        assert_eq!(points[0].time_ns, 5_000_000_000);
        assert!(matches!(points[0].value, MetricValue::Gauge(value) if value == 42.0));
    }
}
