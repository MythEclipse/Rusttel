# Compatibility

## OpenTelemetry

- OTLP/HTTP protobuf and JSON for metrics, logs and traces at `/v1/metrics`, `/v1/logs`,
  `/v1/traces` (gzip and identity encodings).
- OTLP/gRPC (`opentelemetry.proto.collector.{metrics,logs,trace}.v1`) on `OTLP_GRPC_ADDR`.
- Metrics: gauges, sums (cumulative/delta, monotonic), histograms (bucketed to `_bucket`,
  `_sum`, `_count` with `le` labels), summaries (`_sum`, `_count`, quantiles).
- Logs: body, severity, timestamp, attributes, resource attributes, trace/span ids.
- Traces: spans with status, kind, attributes, resource, events; spans also generate RED
  metrics (`span_calls_total`, `span_duration_seconds_*`).

## Prometheus

- Remote write v1 (snappy protobuf) and text exposition ingest.
- HTTP query API: instant/range queries, series, labels, label values, buildinfo.
- PromQL: selectors with `=`, `!=`, `=~`, `!~`; rates (`rate`, `irate`, `increase`,
  `delta`, `idelta`), `_over_time` functions, `abs`, `ceil`, `floor`, `round`, `sqrt`, `exp`,
  `ln`, `log2`, `log10`, `clamp`, `clamp_min`, `clamp_max`, `scalar`, `vector`,
  `sort`, `sort_desc`, `label_replace`, `label_join`, `absent`, `absent_over_time`,
  aggregations (`sum`, `avg`, `min`, `max`, `count`, `count_values`, `stddev`, `stdvar`,
  `topk`, `bottomk`, `quantile`) with `by`/`without`, binary operators with `on`/`ignoring`/
  `group_left`/`group_right`, `bool` modifier, `@` and `offset` modifiers, subqueries.
- Lookback window 5 minutes for instant selectors.
- Scrape config: `global.scrape_interval`, `scrape_configs[].job_name/static_configs/
  metrics_path/scheme/basic_auth/relabel_configs` (subset).

## Loki

- Push API JSON and query API (`query`, `query_range`, labels, label values).
- LogQL: stream selector, line filters `|=`, `!=`, `|~`, `!~`, parsers (`json`, `logfmt`,
  `regexp`, `pattern`), label filters, `line_format`, `label_format`, metric functions
  `count_over_time`, `rate`, `bytes_rate`, `bytes_over_time`, `sum`/`avg`/`max`/`min`
  aggregations with `by`/`without`.

## Tempo / TraceQL

- Search with TraceQL subset: span filters `{service.name="api"}`, attribute matchers,
  `duration>`, `status=error`, `&&`/`||`, resource attributes.
- Trace by ID returns OTLP JSON.
- Service graph derived from parent/child spans.

## Grafana

- Prometheus data source: point at `http://host:8000` (Prometheus API).
- Loki data source: point at `http://host:8000` (Loki API).
- Tempo data source: point at `http://host:8000` (search/traces endpoints).
- Dashboards can be imported as JSON via the dashboard editor; Grafana-style `uid`, `title`,
  `panels`, `variables`, `folder`, `tags` are accepted.

## Not implemented

- Prometheus alerting rules file syntax (rules are managed via API/DB instead).
- LogQL `unwrap`/`label_format` arithmetic beyond the subset above.
- Full TraceQL (structural operators `>>`, aggregates) — only filter subset.
- Remote write v2, exemplars in remote read, Prometheus federation.
