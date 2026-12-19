use opentelemetry_proto::tonic::collector::logs::v1::ExportLogsServiceRequest;
use opentelemetry_proto::tonic::collector::metrics::v1::ExportMetricsServiceRequest;
use opentelemetry_proto::tonic::collector::trace::v1::ExportTraceServiceRequest;
use opentelemetry_proto::tonic::common::v1::{
    AnyValue as ProtoAnyValue, ArrayValue, InstrumentationScope, KeyValue, any_value::Value as ProtoValue,
};
use opentelemetry_proto::tonic::logs::v1::{LogRecord as ProtoLogRecord, ResourceLogs, ScopeLogs};
use opentelemetry_proto::tonic::metrics::v1::{
    AggregationTemporality, Gauge, Histogram, HistogramDataPoint, Metric, NumberDataPoint, ResourceMetrics,
    ScopeMetrics, Sum, Summary, SummaryDataPoint, metric, number_data_point::Value as NumberValue,
    summary_data_point::ValueAtQuantile,
};
use opentelemetry_proto::tonic::resource::v1::Resource as ProtoResource;
use opentelemetry_proto::tonic::trace::v1::{
    ResourceSpans, ScopeSpans, Span as ProtoSpan, Status,
    span::{Event, Link},
};
use prost::Message;

use crate::telemetry::model::{AnyValue, Attributes, LogRecord, MetricPoint, MetricValue, Scope, Span, Temporality};

fn any_value(value: &AnyValue) -> ProtoAnyValue {
    let value = match value {
        AnyValue::String(text) => ProtoValue::StringValue(text.clone()),
        AnyValue::Bool(flag) => ProtoValue::BoolValue(*flag),
        AnyValue::Int(number) => ProtoValue::IntValue(*number),
        AnyValue::Double(number) => ProtoValue::DoubleValue(*number),
        AnyValue::Array(items) => ProtoValue::ArrayValue(ArrayValue {
            values: items.iter().map(any_value).collect(),
        }),
        AnyValue::Bytes(bytes) => ProtoValue::BytesValue(bytes.clone()),
    };
    ProtoAnyValue { value: Some(value) }
}

fn attributes(values: &Attributes) -> Vec<KeyValue> {
    values
        .iter()
        .map(|(key, value)| KeyValue {
            key: key.clone(),
            value: Some(any_value(value)),
            ..Default::default()
        })
        .collect()
}

fn resource(values: &Attributes) -> Option<ProtoResource> {
    Some(ProtoResource {
        attributes: attributes(values),
        ..Default::default()
    })
}

fn scope(values: &Scope) -> Option<InstrumentationScope> {
    Some(InstrumentationScope {
        name: values.name.clone(),
        version: values.version.clone(),
        attributes: attributes(&values.attributes),
        ..Default::default()
    })
}

fn temporality(value: Temporality) -> i32 {
    match value {
        Temporality::Cumulative => AggregationTemporality::Cumulative as i32,
        Temporality::Delta => AggregationTemporality::Delta as i32,
    }
}

pub fn metrics_request(points: &[MetricPoint]) -> ExportMetricsServiceRequest {
    let mut resource_metrics = Vec::with_capacity(points.len());
    for point in points {
        let labels: Attributes = point
            .labels
            .iter()
            .map(|(key, value)| (key.clone(), AnyValue::String(value.clone())))
            .collect();
        let attrs = attributes(&labels);
        let start = point.start_ns.max(0) as u64;
        let time = point.time_ns.max(0) as u64;
        let number_point = |value: f64| NumberDataPoint {
            attributes: attrs.clone(),
            start_time_unix_nano: start,
            time_unix_nano: time,
            value: Some(NumberValue::AsDouble(value)),
            ..Default::default()
        };
        let data = match &point.value {
            MetricValue::Gauge(value) => metric::Data::Gauge(Gauge {
                data_points: vec![number_point(*value)],
            }),
            MetricValue::Sum { value, monotonic } => metric::Data::Sum(Sum {
                data_points: vec![number_point(*value)],
                aggregation_temporality: temporality(point.temporality),
                is_monotonic: *monotonic,
            }),
            MetricValue::Histogram { count, sum, buckets } => {
                let mut bounds = Vec::new();
                let mut counts = Vec::new();
                let mut previous = 0u64;
                for (bound, cumulative) in buckets {
                    bounds.push(*bound);
                    counts.push(cumulative.saturating_sub(previous));
                    previous = *cumulative;
                }
                metric::Data::Histogram(Histogram {
                    data_points: vec![HistogramDataPoint {
                        attributes: attrs.clone(),
                        start_time_unix_nano: start,
                        time_unix_nano: time,
                        count: *count,
                        sum: *sum,
                        bucket_counts: counts,
                        explicit_bounds: bounds,
                        ..Default::default()
                    }],
                    aggregation_temporality: temporality(point.temporality),
                })
            }
            MetricValue::Summary { count, sum, quantiles } => metric::Data::Summary(Summary {
                data_points: vec![SummaryDataPoint {
                    attributes: attrs.clone(),
                    start_time_unix_nano: start,
                    time_unix_nano: time,
                    count: *count,
                    sum: *sum,
                    quantile_values: quantiles
                        .iter()
                        .map(|(quantile, value)| ValueAtQuantile {
                            quantile: *quantile,
                            value: *value,
                        })
                        .collect(),
                    ..Default::default()
                }],
            }),
        };
        resource_metrics.push(ResourceMetrics {
            resource: resource(&point.resource),
            scope_metrics: vec![ScopeMetrics {
                scope: scope(&point.scope),
                metrics: vec![Metric {
                    name: point.name.clone(),
                    description: point.description.clone(),
                    unit: point.unit.clone(),
                    data: Some(data),
                    ..Default::default()
                }],
                ..Default::default()
            }],
            ..Default::default()
        });
    }
    ExportMetricsServiceRequest { resource_metrics }
}

pub fn traces_request(spans: &[Span]) -> ExportTraceServiceRequest {
    let mut groups: Vec<(Attributes, Vec<ProtoSpan>)> = Vec::new();
    for span in spans {
        let proto = ProtoSpan {
            trace_id: span.trace_id.to_vec(),
            span_id: span.span_id.to_vec(),
            parent_span_id: span.parent_span_id.map(|id| id.to_vec()).unwrap_or_default(),
            name: span.name.clone(),
            kind: match span.kind {
                crate::telemetry::model::SpanKind::Internal => 1,
                crate::telemetry::model::SpanKind::Server => 2,
                crate::telemetry::model::SpanKind::Client => 3,
                crate::telemetry::model::SpanKind::Producer => 4,
                crate::telemetry::model::SpanKind::Consumer => 5,
                crate::telemetry::model::SpanKind::Unspecified => 0,
            },
            start_time_unix_nano: span.start_ns.max(0) as u64,
            end_time_unix_nano: span.end_ns.max(0) as u64,
            attributes: attributes(&span.attributes),
            events: span
                .events
                .iter()
                .map(|event| Event {
                    time_unix_nano: event.time_ns.max(0) as u64,
                    name: event.name.clone(),
                    attributes: attributes(&event.attributes),
                    ..Default::default()
                })
                .collect(),
            links: span
                .links
                .iter()
                .map(|link| Link {
                    trace_id: link.trace_id.to_vec(),
                    span_id: link.span_id.to_vec(),
                    attributes: attributes(&link.attributes),
                    ..Default::default()
                })
                .collect(),
            status: Some(Status {
                message: span.status_message.clone(),
                code: span.status_code as i32,
            }),
            ..Default::default()
        };
        if let Some(group) = groups.iter_mut().find(|(attrs, _)| attrs == &span.resource) {
            group.1.push(proto);
        } else {
            groups.push((span.resource.clone(), vec![proto]));
        }
    }
    let resource_spans = groups
        .into_iter()
        .map(|(resource_attrs, spans)| ResourceSpans {
            resource: resource(&resource_attrs),
            scope_spans: vec![ScopeSpans {
                scope: None,
                spans,
                ..Default::default()
            }],
            ..Default::default()
        })
        .collect();
    ExportTraceServiceRequest { resource_spans }
}

pub fn logs_request(records: &[LogRecord]) -> ExportLogsServiceRequest {
    let mut groups: Vec<(Attributes, Vec<ProtoLogRecord>)> = Vec::new();
    for record in records {
        let proto = ProtoLogRecord {
            time_unix_nano: record.timestamp_ns.max(0) as u64,
            observed_time_unix_nano: record.observed_ns.max(0) as u64,
            severity_number: record.severity_number as i32,
            severity_text: record.severity_text.clone(),
            body: record.body.as_ref().map(any_value),
            attributes: attributes(&record.attributes),
            trace_id: record.trace_id.map(|id| id.to_vec()).unwrap_or_default(),
            span_id: record.span_id.map(|id| id.to_vec()).unwrap_or_default(),
            event_name: record.event_name.clone(),
            ..Default::default()
        };
        if let Some(group) = groups.iter_mut().find(|(attrs, _)| attrs == &record.resource) {
            group.1.push(proto);
        } else {
            groups.push((record.resource.clone(), vec![proto]));
        }
    }
    let resource_logs = groups
        .into_iter()
        .map(|(resource_attrs, log_records)| ResourceLogs {
            resource: resource(&resource_attrs),
            scope_logs: vec![ScopeLogs {
                scope: None,
                log_records,
                ..Default::default()
            }],
            ..Default::default()
        })
        .collect();
    ExportLogsServiceRequest { resource_logs }
}

pub fn encode_metrics(points: &[MetricPoint]) -> Vec<u8> {
    metrics_request(points).encode_to_vec()
}

pub fn encode_traces(spans: &[Span]) -> Vec<u8> {
    traces_request(spans).encode_to_vec()
}

pub fn encode_logs(records: &[LogRecord]) -> Vec<u8> {
    logs_request(records).encode_to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::telemetry::model::{Scope, Temporality};

    fn point() -> MetricPoint {
        MetricPoint {
            name: "requests_total".into(),
            description: String::new(),
            unit: "1".into(),
            labels: [("job".to_string(), "api".to_string())].into_iter().collect(),
            start_ns: 1_000,
            time_ns: 2_000,
            value: MetricValue::Sum {
                value: 42.0,
                monotonic: true,
            },
            temporality: Temporality::Cumulative,
            exemplars: vec![],
            resource: [("service.name".to_string(), AnyValue::String("api".into()))]
                .into_iter()
                .collect(),
            scope: Scope::default(),
        }
    }

    #[test]
    fn metrics_round_trip_through_decoder() {
        let bytes = encode_metrics(&[point()]);
        let decoded = crate::ingest::otlp::decode_metrics_proto(&bytes).unwrap();
        assert_eq!(decoded.len(), 1);
        assert_eq!(decoded[0].name, "requests_total");
        assert_eq!(decoded[0].labels.get("job").map(String::as_str), Some("api"));
    }

    #[test]
    fn traces_round_trip_through_decoder() {
        let span = Span {
            trace_id: [1u8; 16],
            span_id: [2u8; 8],
            parent_span_id: None,
            name: "GET /".into(),
            kind: crate::telemetry::model::SpanKind::Server,
            start_ns: 100,
            end_ns: 200,
            attributes: Attributes::new(),
            events: vec![],
            links: vec![],
            status_code: 1,
            status_message: String::new(),
            resource: [("service.name".to_string(), AnyValue::String("api".into()))]
                .into_iter()
                .collect(),
            scope: Scope::default(),
        };
        let bytes = encode_traces(&[span]);
        let decoded = crate::ingest::otlp::decode_traces_proto(&bytes).unwrap();
        assert_eq!(decoded.len(), 1);
        assert_eq!(decoded[0].name, "GET /");
        assert_eq!(decoded[0].service_name(), "api");
    }

    #[test]
    fn logs_round_trip_through_decoder() {
        let record = LogRecord {
            timestamp_ns: 100,
            observed_ns: 100,
            trace_id: None,
            span_id: None,
            severity_text: "INFO".into(),
            severity_number: 9,
            body: Some(AnyValue::String("hello".into())),
            attributes: Attributes::new(),
            resource: [("service.name".to_string(), AnyValue::String("api".into()))]
                .into_iter()
                .collect(),
            scope: Scope::default(),
            event_name: String::new(),
        };
        let bytes = encode_logs(&[record]);
        let decoded = crate::ingest::otlp::decode_logs_proto(&bytes).unwrap();
        assert_eq!(decoded.len(), 1);
        assert_eq!(
            decoded[0].body.as_ref().map(AnyValue::as_string).as_deref(),
            Some("hello")
        );
    }
}
