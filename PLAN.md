# Rusttel — From-Scratch Observability Platform (Research + Development Plan)

## 0. Document Purpose

This document is two things at once:

1. **Research notes** — how OpenTelemetry, Prometheus, Grafana, Loki, Tempo/Jaeger,
   Alertmanager and the surrounding scaling systems actually work: their data models,
   wire protocols, storage engines, query languages, alerting semantics and UI contracts.
2. **Development plan** — how to build **Rusttel**, a self-hosted, OpenTelemetry-native
   observability backend and UI, from scratch with the **Laravel Rust** framework.

The research is grounded in the official specifications and documentation listed in
Section 12 (verified 2026-12-19). The plan is ordered so that every phase produces a
working, tested, independently verifiable slice. Nothing in this document is a claim that
the work is already implemented.

Rusttel is not a wrapper around Prometheus, Grafana, Loki or Tempo. Those systems are the
reference behaviour we reimplement. We may use low-level Rust libraries (protobuf codecs,
compression, Parquet, HTTP, regex), but the observability logic — TSDB, query engines,
ingestion, alerting, storage formats, UI — is ours.

---

## 1. Product Definition

**Rusttel** is a single-application observability platform:

- **Ingest** telemetry in the ecosystem's standard formats:
  OTLP/HTTP and OTLP/gRPC (traces, metrics, logs), Prometheus remote write, Prometheus
  scrape (pull), Prometheus/OpenMetrics exposition, Loki push.
- **Store** metrics, logs and traces in purpose-built stores with retention and
  compaction, backed by local disk or S3-compatible object storage — including an
  **S3-only mode** where S3 is the sole durable telemetry store and a **tiered mode**
  (hot data on local disk, cold data older than the hot window in S3).
- **Query** them with:
  - a PromQL-compatible engine and the Prometheus HTTP API,
  - a LogQL-compatible engine,
  - a TraceQL-compatible engine,
  - a Grafana-datasource-compatible query surface.
- **Alert** using Prometheus-compatible rules and an Alertmanager-like notification
  pipeline (grouping, routing, inhibition, silences, receivers).
- **Visualize** through an Inertia/React UI: dashboards with a Grafana-compatible JSON
  model, Explore, live tail, trace waterfall, service map, alerting pages and admin.
- **Operate** as one Laravel Rust application with metadata in PostgreSQL, queues/cache
  in Redis, and telemetry on local disk and/or S3-compatible storage (`local`, `s3`,
  `s3-only`, or `tiered` — see §3.5.0).

The name is a portmanteau of **Rust** + **OTel**.

### 1.1 Why "from scratch"

The value of the exercise is understanding and owning each mechanism:

| Mechanism | Reference system | Rusttel owns |
|---|---|---|
| Telemetry wire formats | OTLP, Prometheus remote write, exposition, Loki push | parsers, validators, canonical model |
| Series identity & indexing | Prometheus TSDB | series index, postings, WAL/segment log, blocks, compaction |
| Time-series compression | Gorilla XOR chunks | XOR chunk encoder/decoder |
| Query languages | PromQL / LogQL / TraceQL | lexer, parser, planner, evaluator |
| Alerting | Prometheus rules + Alertmanager | evaluator, state machine, routing/grouping/silencing |
| Dashboards & query UX | Grafana | JSON model, panel renderer, data-source contract |
| Log storage | Loki | label-indexed chunk store |
| Trace storage | Tempo / Jaeger | Parquet trace blocks, trace index, search |
| Scaling primitives | Thanos / Mimir / Cortex | block upload, retention, worker roles (later phases) |

### 1.2 Non-goals for the first usable release (Phases 0–7)

These are explicit scope boundaries, not silent omissions. Each has a later phase or is
listed as future work:

- Horizontal clustering / HA with replication and consensus (Phase 8+; v1 is
  single-node with multiple worker processes).
- Full PromQL edge-case parity (we track an explicit compatibility matrix; the target is
  the documented PromQL surface, not byte-identical behaviour on undefined edge cases).
- The Grafana plugin marketplace, Grafana's full RBAC/SSO suite, and every panel plugin.
- The Profiles signal (OTLP profiles is still Development status in the spec).
- Kafka-based ingestion and multi-region storage.
- Billing / per-request metering.

Everything else named in Section 1 is in scope and has a phase below.

---

## 2. Research: How the Reference Systems Work

### 2.1 Vocabulary

- **Signal**: a category of telemetry — traces, metrics, logs, baggage; events are a
  kind of log; profiles are in development.
- **Resource**: the entity that produced telemetry (service, host, container, pod).
  Carried as attributes such as `service.name`, `service.instance.id`,
  `deployment.environment.name`, `host.name`, `process.pid`, `k8s.*`.
- **Instrumentation scope**: the library/module that emitted telemetry (name, version,
  attributes).
- **Correlation**: the same `trace_id`/`span_id` appear on spans, logs and (via exemplars)
  metric observations, so the three signals can be joined.

### 2.2 OpenTelemetry

#### 2.2.1 Components

- **API**: `TracerProvider`/`Tracer`/`Span`, `MeterProvider`/`Meter`/instruments,
  `LoggerProvider`/`Logger`, plus the context/propagation API. APIs are no-ops without
  an SDK, except propagation still works.
- **SDK**: implements sampling, batching, aggregation, resource detection, exporters.
- **OTLP**: the wire protocol between SDKs, collectors and backends.
- **Collector**: an executable pipeline (`receivers → processors → exporters`) that can
  receive, transform and fan out telemetry.
- **Semantic conventions**: standard attribute names for HTTP, RPC, DB, messaging,
  FaaS, hosts, processes, containers, Kubernetes, cloud, etc.

#### 2.2.2 Traces data model

- A **trace** is a tree of **spans** sharing a `trace_id` (16 bytes) and connected by
  `parent_span_id` (8 bytes; root has none).
- Each span carries: name, kind (`CLIENT`, `SERVER`, `PRODUCER`, `CONSUMER`, `INTERNAL`),
  start and end timestamps (nanoseconds since epoch), span context
  (`trace_id`, `span_id`, `trace_flags`, `trace_state`), attributes (typed key/value),
  events (timestamped name + attributes), links (to other span contexts), status
  (`UNSET`/`OK`/`ERROR` + message), resource, instrumentation scope.
- Attributes are typed: string, bool, int, double, arrays of those, and bytes.
- Head sampling decisions must be made at span creation; tail sampling needs the whole
  trace and therefore lives in a collector/backend.

#### 2.2.3 Metrics data model

- An **instrument** records measurements: synchronous `Counter`, `UpDownCounter`,
  `Histogram`, `Gauge`; asynchronous `ObservableCounter`, `ObservableUpDownCounter`,
  `ObservableGauge`.
- The SDK aggregates measurements into **metric streams** using a **View** (name,
  attributes to keep, aggregation, cardinality limit; default limit 2000 attribute sets
  per stream).
- OTLP transports already-aggregated **data points**, not raw events. A data point has
  start time, time, value and optional exemplars (trace/span IDs for a sample).
- Point kinds: `Gauge`, `Sum` (with `is_monotonic` and temporality),
  `Histogram` (explicit buckets), `ExponentialHistogram`, `Summary`.
- **Temporality**: `CUMULATIVE` (default for most SDKs) or `DELTA`. Cumulative streams
  are stateful on the client; delta streams are stateless on the client and require the
  backend to accumulate. Start timestamps and gaps signal resets.
- Transformations the model supports: temporal re-aggregation, spatial re-aggregation
  (dropping attributes), and delta↔cumulative conversion.

#### 2.2.4 Logs data model

- A **LogRecord** has: timestamp, observed timestamp, trace_id, span_id, trace_flags,
  severity text, severity number (1–24 normalized), body (AnyValue), resource,
  instrumentation scope, attributes, event name.
- Structured logs have a stable schema; JSON alone is only semi-structured.
- Logs are correlated with traces by carrying the active `trace_id`/`span_id`.

#### 2.2.5 Context propagation

- Default propagator is **W3C Trace Context**:
  `traceparent: <version>-<trace_id>-<parent_id>-<trace_flags>` and optional
  `tracestate`.
- **Baggage** propagates arbitrary key/value pairs; never put secrets or PII in it.
- Sender **injects** context into carriers (HTTP headers, message attributes, env vars);
  receiver **extracts** it and creates child spans.
- Rust: `tracing` spans + `opentelemetry` layers; async tasks must inherit the active
  span (Laravel Rust's `task::spawn` does; bare `tokio::spawn` does not).

#### 2.2.6 OTLP wire protocol

- Encoding: **Protocol Buffers**; transports: **gRPC** (default port **4317**) and
  **HTTP** (default port **4318**).
- OTLP/HTTP is request/response `POST`:
  - `/v1/traces`, `/v1/metrics`, `/v1/logs` (profiles: development path).
  - `Content-Type: application/x-protobuf` or `application/json`
    (protobuf-JSON encoding, not a bespoke JSON schema).
  - `Content-Encoding: gzip` or identity; server must support both.
  - Response uses the same content type as the request.
- OTLP/gRPC uses unary `Export*ServiceRequest` RPCs. Recommended message size limit is
  64 MiB (server minimum enforcement; typical default 4 MiB, should be configurable).
- **Responses**:
  - Full success: `Export*ServiceResponse` with no `partial_success`.
  - Partial success: `partial_success` with `rejected_*` count and `error_message`;
    clients must not retry partial success.
  - Failure: gRPC `UNAVAILABLE` / HTTP 5xx are retryable; `INVALID_ARGUMENT` / 4xx are
    not. Retryable errors may include `RetryInfo`.
- OTLP guarantees delivery only between one client/server pair; end-to-end guarantees
  across intermediaries are out of scope.

#### 2.2.7 Collector pipeline

- Configuration declares named components of type `type[/name]`, then pipelines:
  `traces: { receivers: [...], processors: [...], exporters: [...] }`.
- Receivers listen or scrape (OTLP, Prometheus, Jaeger, Zipkin, filelog, hostmetrics).
- Processors transform or drop: `memory_limiter`, `batch`, `attributes`, `resource`,
  `transform` (OTTL), `filter`, `probabilistic_sampler`, `tail_sampling`, `routing`.
- Exporters send onward: OTLP, Prometheus remote write, logging/debug, vendor.
- A receiver shared by several pipelines gets a fan-out consumer; a slow processor
  blocks its fan-out (synchronous call chain).
- Deployment shapes: agent (per host/daemonset) → gateway (pooled) → backend.

#### 2.2.8 Sampling and cardinality

- Head sampling: `always_on`, `always_off`, `traceidratio`, and parent-based variants
  (a child follows its parent's decision so traces are never split).
- Tail sampling: keep traces by status, duration, attribute, rate; requires buffering
  complete traces.
- Metrics cardinality is the main cost driver: unique label combinations create series.
  Limits: per-stream cardinality cap in SDK, attribute filtering via Views, backend
  series limits and per-tenant limits.

#### 2.2.9 OTel → Prometheus mapping (needed for PromQL compatibility)

- Metric name + unit suffix + resource/scope/point attributes become a Prometheus series.
- `service.name` etc. become labels; `target_info` carries resource attributes.
- Sum → counter/gauge by monotonicity; Histogram → `_bucket`/`_sum`/`_count` series
  (classic) or native histogram; ExponentialHistogram → native histogram.
- Delta temporality must be converted to cumulative for PromQL-style rate queries, or
  stored with temporality metadata and handled by the query engine.
- Exemplars map to Prometheus exemplars on the series.

### 2.3 Prometheus

#### 2.3.1 Data model and exposition

- A **time series** is uniquely identified by a metric name and a set of labels
  (`name="value"` pairs). Internally the metric name is the label `__name__`.
- A **sample** is a float64 (or a native histogram) plus a millisecond timestamp.
  A new label value or a removed label creates a new series.
- Labels with empty values are equivalent to absent labels. `__`-prefixed names are
  reserved.
- **Exposition formats**: Prometheus text format (`# HELP`, `# TYPE`, sample lines
  `metric{label="v"} value timestamp`) and OpenMetrics (stricter, content negotiation).
- **Staleness**: when a target disappears, Prometheus writes a stale marker; range
  queries treat data older than the lookback delta (default 5m) as absent.

#### 2.3.2 Scraping and discovery

- Pull model: the server periodically HTTP-GETs each target's `/metrics`.
- Scrape config: `job_name`, `scrape_interval`, `scrape_timeout`, `metrics_path`,
  `scheme`, `params`, auth/TLS, `honor_labels`, `honor_timestamps`,
  `relabel_configs`, `metric_relabel_configs`, `sample_limit`, `label_limit`.
- Service discovery: static configs, DNS, files, and platform integrations (Kubernetes,
  Consul, EC2, etc.). Relabeling rewrites target labels before scraping; metric
  relabeling drops/rewrites scraped series.
- Synthetic per-scrape series: `up`, `scrape_duration_seconds`,
  `scrape_samples_scraped`, `scrape_samples_post_metric_relabeling`.
- Push for short-lived jobs goes through a Pushgateway; federation exposes selected
  series from one Prometheus to another; remote write/read connects to long-term stores.

#### 2.3.3 TSDB internals (the part worth reimplementing carefully)

On-disk layout of a Prometheus data directory:

```text
data/
├── 01BKGV7JBM69T2G1BGBGM6KB12/      # immutable 2h block
│   ├── meta.json                    # min/max time, stats, ULID
│   ├── index                        # symbol table, series, postings, TOC
│   ├── chunks/000001                # up to 512 MiB per segment
│   └── tombstones                   # deletion records
├── chunks_head/                     # mmapped head chunks
└── wal/                             # 128 MiB segments + checkpoints
```

- **Head**: the current 2-hour window lives in memory; active series append samples to
  chunks. The head is protected by a **WAL** of 128 MiB segments (raw samples, not
  compacted; at least 3 segments retained; checkpoints truncate replay).
- **Blocks**: every 2 hours the head is cut into an immutable block. The block index is
  an inverted index:
  - **Symbol table**: deduplicated, sorted strings referenced by integer offsets.
  - **Series section**: sorted label sets; each series lists chunks with `mint`, `maxt`
    and a chunk reference (segment + offset); series ID = section offset / 16.
  - **Postings**: sorted series-ID lists per `(label_name, label_value)` pair; label
    matchers are answered by intersecting/unioning postings.
  - **Offset tables + TOC + CRC32** for every section.
- **Chunks**: XOR encoding (Gorilla-style): first sample raw, then timestamps as
  delta-of-delta and values as XOR with the previous float64 using variable bit widths;
  ~1–2 bytes/sample. Chunk header: `len`, `encoding`, `data`, `CRC32C`. Newer formats add
  `XOR2` (joint control prefix) and native histogram encodings.
- **Compaction**: adjacent blocks are merged in the background into larger blocks
  (up to 10% of retention time or 31 days, whichever is smaller). Compaction deduplicates
  samples and rewrites the index; source and output coexist temporarily.
- **Retention**: time (default 15d) and/or size; expired blocks are deleted in the
  background. Snapshots are the supported backup mechanism (WAL is excluded or included
  per snapshot).
- **Limitations**: local TSDB is single-node, not replicated, requires POSIX
  filesystems (no NFS/EFS).

#### 2.3.4 PromQL

- Two evaluation modes: **instant query** at one timestamp and **range query** at
  equally spaced steps (each step is an instant evaluation).
- Expression result types: **instant vector**, **range vector**, **scalar**, **string**;
  instant queries may return any, range queries only scalar/instant vector.
- Selectors: `metric{label="v", label!="v", label=~"re", label!~"re"}`; range selectors
  `metric[5m]`; modifiers `offset 5m`, `@ 1700000000`, and subqueries
  `expr[30m:1m]`.
- Operators: arithmetic, comparison (with `bool` modifier), logical/set operators
  (`and`, `or`, `unless`), vector matching (`on`, `ignoring`, `group_left`,
  `group_right`).
- Aggregations: `sum`, `min`, `max`, `avg`, `group`, `stddev`, `stdvar`, `count`,
  `count_values`, `bottomk`, `topk`, `quantile`, `limitk`, `limit_ratio`, with `by` /
  `without`.
- Functions (non-exhaustive): `rate`, `irate`, `increase`, `delta`, `idelta`, `deriv`,
  `predict_linear`, `resets`, `changes`, `*_over_time` (`avg`, `min`, `max`, `sum`,
  `count`, `quantile`, `stddev`, `stdvar`, `last`, `present`), `histogram_quantile`,
  `histogram_count`, `histogram_sum`, `label_replace`, `label_join`, `absent`,
  `absent_over_time`, `vector`, `scalar`, `time`, `timestamp`, `sort`, `sort_desc`,
  `clamp`, `clamp_min`, `clamp_max`, `round`, `abs`, `ceil`, `floor`, `exp`, `ln`,
  `log2`, `log10`, `sqrt`, `sgn`, `deg`, `rad`, trig functions.
- Staleness: an instant selector returns the most recent sample within the lookback
  delta (5m); a stale marker makes the series disappear.
- HTTP API: `/api/v1/query`, `/api/v1/query_range`, `/api/v1/series`,
  `/api/v1/labels`, `/api/v1/label/<name>/values`, `/api/v1/metadata`,
  `/api/v1/targets`, `/api/v1/rules`, `/api/v1/alerts`, `/api/v1/status/*`,
  `/api/v1/query_exemplars`, `/api/v1/parse_query`, `/api/v1/format_query`.
  Responses use the envelope `{status, data, errorType, error, warnings}`.
- Gotchas: `rate()` needs at least two samples in range; counters reset on process
  restart (`resets`/`increase` handle this); regex matchers are fully anchored.

#### 2.3.5 Rules and alerting

- **Recording rules** evaluate an expression on an interval and write the result back as
  a new series (conventionally `level:metric:aggregation`). They are how expensive
  queries become cheap dashboard inputs.
- **Alerting rules**: `expr`, `for` (must hold for N before firing), `keep_firing_for`
  (stay firing for N after the condition clears), `labels`, `annotations` (Go-template
  text with `$labels`, `$value`, `$externalLabels`).
- Alert states: inactive → pending → firing. Synthetic series
  `ALERTS{alertname, alertstate, ...}` = 1 while active; `ALERTS_FOR_STATE` stores the
  pending start time across restarts.
- **Alertmanager** takes firing alerts and handles:
  - **Deduplication** by alert fingerprint.
  - **Grouping** (e.g. by cluster + alertname) so an outage produces one notification.
  - **Routing tree**: matchers → child routes → receiver; `continue: true` keeps
    matching siblings.
  - **Inhibition**: suppress alerts matching a source alert (e.g. cluster down mutes
    everything in that cluster).
  - **Silences**: time-bounded matchers that mute notifications.
  - **Receivers**: email, webhook, Slack, PagerDuty, OpsGenie, etc., with templates.
  - **HA**: each instance receives all alerts; silences and notification state gossip
    between peers. Prometheus is pointed at all Alertmanagers, not load-balanced.

#### 2.3.6 Remote write/read and limits

- **Remote write**: HTTP POST, body = protobuf compressed with **snappy**,
  `Content-Encoding: snappy`, `Content-Type: application/x-protobuf`,
  `X-Prometheus-Remote-Write-Version`. 1.0 uses `prometheus.WriteRequest`; 2.0 (RC,
  experimental) uses `io.prometheus.write.v2.Request` with string interning, metadata,
  exemplars, start timestamps and native histograms, plus mandatory
  `X-Prometheus-Remote-Write-*-Written` response headers. Stateless, retry with backoff.
- **Remote read**: snappy-compressed protobuf over HTTP (protocol not yet stable).
- **Agent mode** removes local storage/query and only scrapes + remote-writes.
- Operational guardrails: series/sample/label limits, scrape timeouts, query timeouts
  and max samples, retention by time/size.

### 2.4 Grafana

#### 2.4.1 Architecture and data sources

- Go backend + React/TypeScript frontend; metadata in SQLite/MySQL/PostgreSQL
  (dashboards, users, orgs, data sources, alert rules, API keys).
- **Data source plugins** translate Grafana's query model into a backend API call and
  return **data frames** (columnar fields + values). Core HTTP data sources include
  Prometheus, Loki and Tempo.
- Provisioning: YAML files for data sources, dashboards, alerting resources, loaded at
  startup (dashboard-as-code).
- **Unified alerting**: alert rules (queries + condition + `for` + labels/annotations),
  rule groups with evaluation intervals, contact points, notification policies (a
  routing tree with grouping and timing), silences, mute timings. The alert engine runs
  in Grafana and queries any data source.

#### 2.4.2 Dashboard JSON model

- A dashboard is JSON: `uid`, `title`, `tags`, `timezone`, `time` (`from`/`to`),
  `refresh`, `schemaVersion`, `version`, `editable`, `links`, `annotations`,
  `templating` (variables), and `panels`.
- **Panel**: `type` (`timeseries`, `stat`, `table`, `logs`, `heatmap`, `gauge`,
  `barchart`, `text`, ...), `title`, `description`, `gridPos {x,y,w,h}` on a **24-column**
  grid (height unit = 30 px), `datasource`, `targets` (queries), `fieldConfig`
  (defaults, thresholds, units, overrides), `options` (legend, tooltip, stacking).
- **Target**: `refId` (A, B, ...), `datasource`, `expr` / query fields, `legendFormat`,
  `interval`, `instant`, `range`, `hide`.
- **Variables**: types `query`, `custom`, `constant`, `interval`, `textbox`,
  `datasource`, `adhoc`; interpolated into queries as `$var` / `${var}`.
- **Transformations**: client-side or backend data reshaping (merge, filter, reduce,
  organize, join, calculate).
- Newer schema versions wrap the same concepts in a resource shape (`spec.panels` /
  `spec.elements`, `spec.variables`, `spec.timeSettings`) — Rusttel should support the
  classic model first and keep the schema versioned.

#### 2.4.3 Query path

- A panel issues queries to `/api/ds/query` (or the data source's native API) with
  `queries[]`, `from`/`to` (relative or absolute), `intervalMs`, `maxDataPoints`.
- Each query has a `refId` and data-source-specific body; responses are data frames with
  `schema.fields` (name, type, labels, unit) and `data.values` (columns).
- Time-series data source APIs (Prometheus/Loki/Tempo) are HTTP+JSON and are the easiest
  compatibility target: Grafana can point at Rusttel with no plugin of ours.

#### 2.4.4 What we take from Grafana

- The **dashboard JSON contract** (import/export/provisioning).
- The **panel query model** (`targets`, `refId`, variables, time range).
- The **data-source HTTP contract** (Prometheus/Loki/Tempo APIs) so Grafana can use
  Rusttel as a backend.
- The **unified alerting concepts** (rule groups, contact points, notification
  policies, silences) — reimplemented in Rusttel, not delegated.

### 2.5 Logs — Loki

- **Labels, not full-text index**: a log stream is identified by a tenant + label set.
  Log lines are grouped into **chunks** per stream; the index only maps label pairs to
  streams and chunk time ranges.
- **Storage**: object storage (S3/GCS/Azure) for chunks and index; index formats TSDB
  (recommended) or BoltDB-shipper (deprecated).
- **Chunk format**: magic, version, encoding, structured-metadata table (symbols),
  blocks; a block holds `(ts, len, log bytes, symbol refs)` entries; blocks are
  compressed; chunk has a block table and CRC checks.
- **Write path**: distributor hashes the stream to ingesters via a consistent hash ring,
  replicates by a factor, waits for quorum acks; ingesters append to in-memory chunks
  and flush them.
- **Read path**: query frontend splits queries → scheduler → queriers; queriers read
  ingesters (recent) and object storage (historical), deduplicate, merge.
- **LogQL**: stream selectors `{app="api", env="prod"}`; line filters `|=`, `!=`, `|~`,
  `!~`; parsers `| json`, `| logfmt`, `| regexp`, `| pattern`; label filters; unwrap;
  metric queries (`rate()`, `count_over_time()`, `bytes_rate()`, `sum by (...)`,
  `topk`). Metric queries turn logs into time series for panels/alerts.
- **Multi-tenancy**: `X-Scope-OrgID` header; tenant ID prefixes all storage.
- **Retention**: per-tenant; deletes chunks/index beyond the window.

### 2.6 Traces — Tempo and Jaeger

- **Tempo**: ingests OTLP, Jaeger and Zipkin; buffers via Kafka in current
  architectures; block-builders write **Apache Parquet blocks** to object storage;
  live-store handles recent data; queriers read blocks; **TraceQL** queries traces
  (`{service.name="api" && duration > 500ms}`, structural operators `>`, `<`, `>>`,
  `~`, `&`, `|`, aggregates). Optional **metrics-generator** derives span metrics
  (rate, errors, duration) and **service graphs** from traces and remote-writes them to
  a metrics backend. Multi-tenant, retention in object storage.
- **Jaeger**: collector ingests spans; query service serves trace-by-ID and search by
  service/operation/tags/duration; storage backends include Badger, Cassandra,
  Elasticsearch/OpenSearch, ClickHouse; Jaeger v2 is built on the OpenTelemetry
  Collector. Adaptive sampling is a separate concern from storage.
- Key idea for Rusttel: **trace-by-ID must be O(1)-ish** (hash index or bloom filter per
  block), while search is a columnar scan with time/service pruning.

### 2.7 Scaling patterns worth knowing

- **Thanos**: Prometheus sidecar uploads blocks to object storage; store gateway serves
  historical blocks; compactor merges/downsampled blocks; querier fans out and merges;
  all components stateless against object storage.
- **Cortex / Mimir**: multi-tenant Prometheus: distributor → ingester (replication,
  quorum) → object storage; queriers + store-gateway; compactor; ruler (rules evaluated
  with tenant isolation); per-tenant limits; hash-ring sharding.
- **VictoriaMetrics**: alternative TSDB with higher ingestion efficiency and MetricsQL;
  single-node and cluster variants.
- **ClickHouse-based** (Uptrace, SigNoz, Jaeger-CH): columnar SQL for all signals.
- Common patterns Rusttel adopts: immutable blocks + background compaction; object
  storage as source of truth for cold data; inverted index for label selection;
  columnar storage for high-cardinality attributes; query fan-out + merge; recording
  rules for pre-aggregation; per-tenant limits and retention.

### 2.8 Synthesis — the minimum mental model

1. **Telemetry in**: standard protocols (OTLP, remote write, exposition, Loki push).
2. **Canonical model**: resource + scope + signal; labels/series identity; trace tree.
3. **Buffered write path**: validate → resolve tenant → append to in-memory head →
   WAL → periodic immutable block.
4. **Immutable storage + compaction**: blocks in time order, merged and expired in the
   background; object storage for cold blocks.
5. **Index**: inverted postings over label pairs (metrics/logs), trace-ID hash +
   columnar metadata (traces).
6. **Query**: parse language → plan (time range + label pruning) → fetch chunks →
   evaluate → JSON/API result.
7. **Alerting**: evaluate expressions on a schedule → state machine → group/route/silence
   → notify.
8. **UI**: dashboards query the same APIs; panels are renderers over time series, logs,
   traces and tables.

---

## 3. Rusttel Target Architecture

### 3.1 Architecture constraints (Laravel Rust)

Mandatory:

1. Create the project with `laravel new rusttel --rust` (laravel-rust 0.4.x, Rust 1.99+,
   edition 2024). Pin exact versions in `Cargo.toml` and record them.
2. Preserve the generated starter structure: `src/app.rs`, `src/routes/{web,api}.rs`,
   `src/http/handlers/`, `src/models/`, `src/config/`, `database/migrations/`,
   `resources/js/pages/`, `tests/`. Follow the starter's conventions and the
   version-matched `docs/` inside the installed crate.
3. One crate, one application. The library crate is named `app`. Do not create a
   workspace, a second Axum app, or microservices.
4. Framework features first: routing/handlers, validation, models/migrations, auth,
   sessions, queues, scheduler, tasks, workflows, cache/Redis, filesystem (local + S3),
   mail, Inertia, testing. Do not reimplement them.
5. CPU-bound work (protobuf decode, chunk encode/decode, compaction, query evaluation)
   runs in `task::spawn_blocking` or queue jobs, never on the async reactor.
6. Anything spawned outside Laravel's request lifecycle (gRPC server, background
   workers, Tonic tasks) must capture `laravel::context::Context::current()` and scope
   every callback with `context.clone().scope(..)`, per the framework's pitfall notes.
7. Frontend: the starter's Inertia + React + Vite + Tailwind setup. No second frontend
   framework.
8. Dogfood: enable the `opentelemetry` feature and point `OTEL_EXPORTER_OTLP_ENDPOINT`
   at Rusttel itself in staging.

Cargo features to enable (verify at Phase 0): `database-postgres`, `redis`, `s3`,
`opentelemetry`, plus defaults `inertia`, `minijinja`.

### 3.2 Runtime topology (v1)

```text
                    ┌──────────────────────────────────────────────────┐
  OTel SDKs ───────►│  OTLP/HTTP  :4318  /v1/{traces,metrics,logs}     │
  Prometheus ──────►│  Remote Write  /api/v1/write                      │
  Prometheus ──────►│  Scrape manager (outbound pulls)                  │
  Loki clients ────►│  Loki push  /loki/api/v1/push                     │
  Jaeger/Zipkin ───►│  optional receivers                               │
  OTel SDKs ───────►│  OTLP/gRPC :4317 (Tonic task, Phase 8)            │
                    └───────────────┬──────────────────────────────────┘
                                    │ validate, auth, resolve tenant
                                    ▼
                    ┌──────────────────────────────────────────────────┐
                    │  Ingest pipeline (Rust, in-process)               │
                    │  canonical model → series/stream/trace router     │
                    └───────┬───────────────────────┬──────────────────┘
                            ▼                       ▼
                 ┌────────────────────┐   ┌──────────────────────────┐
                 │ Metrics TSDB       │   │ Logs store   Traces store│
                 │ head → segments /  │   │ chunks+index  Parquet    │
                 │ blocks             │   │              blocks      │
                 │ local | s3 | s3-only | tiered (hot local → S3)    │
                 └─────────┬──────────┘   └────────────┬─────────────┘
                           ▼                           ▼
                 ┌──────────────────────────────────────────────────┐
                 │ Query engines: PromQL | LogQL | TraceQL          │
                 │ HTTP APIs: Prometheus API, Loki API, Tempo API   │
                 └───────────────┬──────────────────────────────────┘
                                 ▼
        ┌────────────────────────────────────────────────────────────┐
        │ Laravel Rust app: Inertia/React UI, auth, dashboards,      │
        │ alerting, admin, provisioning, API tokens                  │
        │ PostgreSQL (metadata) · Redis (cache/queue) · S3 (telemetry) │
        └────────────────────────────────────────────────────────────┘
```

Processes in v1:

- `rusttel serve` — HTTP server: UI, APIs, ingest endpoints, query APIs.
- `queue:work` — ingest flush, block cut/compaction, retention, rule evaluation
  notifications, trace metrics generation, object-storage sync.
- `schedule:work` — scheduler ticks that dispatch due scrape jobs, rule group
  evaluations, retention/compaction jobs.
- Optional `rusttel collector` — standalone agent (Phase 8), same crate, separate bin
  or console command; OTLP receiver + Prometheus scraper + processors + OTLP exporter.

Single node is the default. Worker roles can be split across hosts later by running
only specific queues/commands; storage is already block-oriented and tenant-prefixed so
splitting read/write is a deployment change, not a rewrite.

### 3.3 Module layout (proposal)

```text
src/
├── app.rs                     # Application::configure(), providers, routes, logging
├── routes/{web.rs,api.rs}     # UI routes and API routes (incl. ingest/query APIs)
├── http/
│   ├── handlers/
│   │   ├── auth/              # login, register, logout, password reset
│   │   ├── orgs/              # orgs, members, projects/tenants
│   │   ├── tokens/            # API tokens
│   │   ├── dashboards/        # CRUD, versions, import/export
│   │   ├── explore/           # ad-hoc query pages
│   │   ├── alerting/          # rules, silences, contact points, policies
│   │   ├── admin/             # data sources, retention, audit, settings
│   │   ├── api_prom/          # Prometheus HTTP API (query, series, labels, ...)
│   │   ├── api_otlp/          # /v1/{traces,metrics,logs}
│   │   ├── api_remotewrite/   # /api/v1/write
│   │   ├── api_loki/          # /loki/api/v1/{push,query,query_range,...}
│   │   └── api_traces/        # Tempo-compatible search/trace endpoints
│   └── middleware/            # tenant resolution, token auth, limits, rate limit
├── models/                    # #[model] structs for PostgreSQL metadata
├── config/                    # typed config sections (storage, limits, alerting, ...)
├── storage/                   # StorageBackend trait: local disk, S3, S3-only, tiered
│   ├── backend.rs             # put/get/delete/list/checksum; range GET for Parquet
│   ├── tier.rs                # hot/cold block placement, eviction, upload policy
│   └── catalog.rs             # block catalog (signal, time range, location), rebuildable
├── console/                   # rusttel commands (collector, tsdb, backfill, ...)
├── jobs/                      # queue jobs (flush, compact, retain, eval rules, ...)
├── services/                  # app services (orgs, dashboards, alerting, tokens)
├── telemetry/                 # canonical model + shared types (signal structs)
│   ├── model.rs               # Resource, Scope, MetricPoint, Span, LogRecord
│   ├── tenant.rs              # tenant resolution, limits
│   └── errors.rs
├── ingest/
│   ├── otlp/                  # protobuf + JSON decoding (traces, metrics, logs)
│   ├── remotewrite/           # snappy + WriteRequest decoding
│   ├── exposition/            # Prometheus text / OpenMetrics parser
│   ├── loki/                  # push request decoding
│   ├── jaeger_zipkin/         # optional
│   └── pipeline.rs            # validation, routing, buffering, backpressure
├── tsdb/                      # metrics storage engine
│   ├── labels.rs              # label set, canonical hash, matchers
│   ├── wal.rs                 # local WAL (local/s3 modes); S3 segment log in s3-only
│   ├── head.rs                # in-memory head, active chunks
│   ├── chunk.rs               # XOR encode/decode
│   ├── index.rs               # symbol table, series, postings, TOC, CRC
│   ├── block.rs               # block writer/reader, meta.json
│   ├── compact.rs             # compaction planner/executor
│   ├── retention.rs           # time/size retention, tombstones
│   └── storage.rs             # block/segment reader-writer over StorageBackend
├── logs/                      # log stream store
│   ├── stream.rs              # labels → stream key
│   ├── chunk.rs               # chunk format, zstd blocks, CRC
│   ├── index.rs               # postings + chunk refs
│   ├── store.rs               # write/read/retention
│   └── querier.rs
├── traces/
│   ├── block.rs               # Parquet trace blocks (arrow/parquet)
│   ├── index.rs               # trace-id index, block metadata, bloom filters
│   ├── store.rs
│   ├── search.rs
│   └── metrics_gen.rs         # span metrics + service graph → metrics TSDB
├── query/
│   ├── promql/                # lexer, parser, ast, functions, eval, engine
│   ├── logql/                 # lexer, parser, eval
│   ├── traceql/               # lexer, parser, eval
│   └── limits.rs              # timeouts, max samples/series, concurrency
├── alerting/
│   ├── rules.rs               # rule model, templates, evaluation
│   ├── state.rs               # inactive/pending/firing, ALERTS series
│   ├── router.rs              # routing tree, grouping, dedupe
│   ├── silence.rs             # silences, inhibition
│   ├── notify.rs              # receivers: webhook, mail, slack, ...
│   └── templates.rs
├── scrape/
│   ├── config.rs              # scrape config model + validation
│   ├── discovery.rs           # static, DNS, file (later k8s)
│   ├── relabel.rs             # Prometheus relabel semantics
│   └── scraper.rs             # scrape loop, exposition → TSDB
├── grafana/
│   ├── dashboard.rs           # dashboard JSON model + validation
│   ├── query.rs               # target → query translation
│   └── provisioning.rs        # YAML/JSON import
├── events/ & listeners/
└── providers/                 # service providers (if the starter uses them)
```

Rules for this layout: add directories only when code exists; keep domain logic out of
handlers; repositories/models for PostgreSQL only — telemetry never goes into Postgres.

### 3.4 Canonical telemetry model

Internal structs (in `src/telemetry/model.rs`) shared by all ingest paths:

- `Resource { attributes: BTreeMap<String, AnyValue> }`
- `Scope { name, version, attributes }`
- `MetricDescriptor { name, description, unit, kind }`
- `MetricPoint { labels: LabelSet, start_ns, time_ns, value: MetricValue, exemplars }`
  where `MetricValue` = `Gauge(f64)` | `Sum(f64, monotonic, temporality)` |
  `Histogram { count, sum, buckets, temporality }` |
  `ExponentialHistogram { ... }` | `Summary { ... }`.
- `Span { trace_id, span_id, parent_span_id, name, kind, start_ns, end_ns,
  attributes, events, links, status, resource, scope }`
- `LogRecord { timestamp_ns, observed_ns, trace_id, span_id, severity_text,
  severity_number, body, attributes, resource, scope, event_name }`

Mapping rules:

- OTLP metric → internal series: series key = `__name__` = metric name (with unit
  normalization where applicable) + sorted label pairs from resource attributes (minus
  noisy/denylisted keys per config) + scope attributes + data-point attributes.
  Resource-only attributes also emit `target_info` on first sight.
- OTLP temporality: cumulative stored as-is; delta converted to cumulative per series at
  ingest (state in head, persisted in WAL) or kept with temporality flag. Decision:
  convert to cumulative in the ingest pipeline, record original temporality as metadata.
- OTLP histogram → classic buckets (`le`) + `_sum` + `_count` series; exponential
  histogram → native histogram column (Phase 7).
- OTLP span → trace block row; logs → log stream entry keyed by tenant + stream labels
  derived from resource/scope attributes (configurable label allowlist, default
  `service.name`, `deployment.environment.name`, `host.name`, `k8s.*`).

### 3.5 Storage design

#### 3.5.0 Storage modes: local, S3, S3-only, tiered

Rusttel supports four storage modes selected by config
(`TELEMETRY_STORAGE=local|s3|s3-only|tiered`). The telemetry engines (TSDB, logs, traces)
talk to a `StorageBackend` trait; the mode only changes where durable objects live,
whether a local WAL is used, and which blocks are served locally vs from S3.

| Mode | Durable telemetry | Local disk | Durability / RPO | Typical use |
|---|---|---|---|---|
| `local` | local disk | blocks, head chunks, WAL | local filesystem | development, single host |
| `s3` | S3 blocks + local WAL | WAL/head + cache | WAL on local disk; blocks in S3 | production, small local disk |
| `s3-only` | S3 only (blocks + segment log) | ephemeral scratch/cache only (optional) | acked writes durable in S3; in-memory buffer RPO configurable | diskless / stateless hosts, containers |
| `tiered` | local hot window + S3 cold blocks | head/WAL + last N days of blocks (default 7d) | local WAL for head; blocks in S3 per upload policy | production with bounded local disk |

**S3-only design**

- **All durable telemetry lives in S3-compatible object storage.** Local disk is never
  required; if present it is an ephemeral cache/scratch volume that can be wiped at any
  time.
- **No local WAL.** The head is in memory. Instead of a local append-only WAL, the write
  path periodically flushes immutable **segment objects** to S3:
  - A segment is a self-contained mini-block (series index + XOR chunks for metrics;
    compressed entries + stream refs for logs; a small Parquet row group for traces),
    written once and never modified.
  - Flush triggers: every 1–5 s, or at 1–8 MB per tenant/signal, whichever comes first
    (configurable), plus graceful shutdown.
  - Key layout is time-partitioned and deterministic:
    `.../tenants/<tenant>/metrics/segments/<YYYY>/<MM>/<DD>/<HH>/<ULID>.seg` (same idea
    for logs/traces). A new segment = one PUT. No append, no read-modify-write, no
    rename.
  - Ordering: ULID/sequence in the key; replay reads the time prefixes since the last
    checkpoint/compacted block. Query pruning uses the same time prefixes, so hot-path
    queries never LIST the whole bucket.
- **Acknowledgement modes** (`INGEST_ACK=after_flush|in_memory`):
  - `after_flush` (default for `s3-only`): the ingest request succeeds only after the
    segment containing its data has been PUT to S3 and the store returned 200 (object
    durable). Requests in the same flush window share one group commit. Latency = flush
    window + PUT; throughput is bounded by object count, not request count.
  - `in_memory`: acknowledge immediately after the in-memory append; RPO = flush interval
    (seconds) — a crash can lose the unflushed window. Not the default; documented per
    tenant.
  - This is the same trade-off diskless object-log systems make: durability is traded
    against latency/cost, never hidden.
- **S3 is durable, not fsync-able**: a 200 PUT is the durability point; there is no
  fsync and no rename. Design consequences:
  - Objects are immutable and ULID-named; retries are idempotent (same key = same bytes;
    use conditional PUT `If-None-Match` where the backend supports it).
  - Compaction writes a new block object, verifies its checksum, then deletes source
    objects. Readers tolerate overlapping blocks/segments (dedupe by series+timestamp;
    latest block wins) so a crash mid-compaction never corrupts reads.
  - Checksums (CRC32C per chunk + whole-object SHA-256 in object metadata/sidecar) are
    verified on write and read.
- **Compaction in `s3-only`**: workers stream source objects from S3 and write the merged
  block with multipart upload, then delete sources. Local scratch is optional (sized to
  one block, or streamed directly to the multipart upload if no scratch disk exists).
- **Query and cache**: the block/segment catalog is derived from the time-partitioned key
  space, plus an optional rebuildable catalog cache in Postgres/Redis for block metadata
  (catalog only, not telemetry). Queries fetch blocks with parallel GETs, prune by time
  and index/postings metadata, and cache hot blocks in memory/Redis/ephemeral disk.
  Parquet traces benefit from HTTP Range GETs (read footer + selected columns); the
  framework S3 disk does not expose range reads publicly (verify in Phase 0), so use
  `aws-sdk-s3` range GETs behind the storage trait if needed.
- **Metadata is not telemetry**: users, orgs, dashboards, alert rules/states, tokens and
  retention config stay in PostgreSQL; queues/cache stay in Redis. "S3 only" refers to
  telemetry data (metrics/logs/traces), which is what dominates storage. Removing
  PostgreSQL as well is a separate decision (not recommended: concurrency,
  transactions, queries) and is out of scope for `s3-only`.
- **Costs and limits**:
  - S3 request pricing and per-prefix request rates (thousands of requests/s per
    partitioned prefix on AWS S3) — time-based prefixes spread writes; batch flushes to
    keep object count low.
  - Small-object overhead: target segment ≥ 1 MB where possible; a very short flush
    window trades latency for cost.
  - GET cost/latency per query: prune aggressively, parallelize, cache; keep the app in
    the same region / use a VPC endpoint.
  - Strong read-after-write consistency is expected on AWS S3; S3-compatible stores
    (MinIO, R2) vary — CI runs MinIO and documents behaviour.
- **Retention**: application-driven deletes by prefix; optional S3 lifecycle rules per
  prefix/tag as a backstop; compaction/retention jobs must be idempotent.
- **Failure/backpressure**: if S3 is slow/unavailable, memory buffers grow to a limit and
  ingest returns 503 + Retry-After (retryable); no data is silently dropped; dropped
  counts are exposed as metrics.
- **Restart**: the process starts with an empty head; queries read S3; recovery reads
  segment/block prefixes. There is no local state to lose.
- **S3-compatible endpoints**: the framework `s3` disk supports custom `AWS_ENDPOINT` and
  path-style (`AWS_USE_PATH_STYLE_ENDPOINT`) for MinIO/R2, so `s3-only` works with any
  compatible provider.

**Tiered design (hot local + cold S3)**

This is the "S3 for data older than N days" pattern: recent data stays on fast local
disk, old data lives in S3, and queries fan out across both tiers.

- **Two tiers, one logical store**:
  - **Hot tier** — local disk: the head, the local WAL (as in `local`/`s3`), and every
    block whose `max_time >= now - hot_retention` (default **7 days**, configurable per
    tenant and per signal).
  - **Cold tier** — S3-compatible object storage: blocks outside the hot window, kept
    up to `cold_retention` (per tenant/signal; e.g. 90 days).
- **Upload policy** (`UPLOAD_POLICY=on_close|after_hot_window`):
  - `on_close` (**recommended**): every completed block is uploaded to S3 as soon as it
    is cut (background job, idempotent ULID key), while the local copy remains until the
    block leaves the hot window. S3 then holds all blocks and local disk is a 7-day hot
    cache; local disk loss does not lose history. Cost: S3 stores recent blocks too.
  - `after_hot_window`: only blocks older than the hot window are uploaded. This is the
    literal "S3 only for >7 days" placement; the recent 7 days exist only on local disk,
    so a local disk failure loses up to 7 days (including the local WAL). Only acceptable
    with host replication/backup; document the choice per deployment.
- **Eviction is block-granular** (never split a block): a block is deleted from local
  disk only when `block.max_time < now - hot_retention` **and** its S3 copy is verified
  (HEAD + checksum + catalog state `uploaded`). A block that straddles the boundary stays
  hot until it is fully outside the window. Eviction runs after upload/compaction; if
  upload is behind and local disk fills, evict the oldest verified-uploaded blocks first,
  then apply ingest backpressure (503 + Retry-After).
- **Block catalog**: `telemetry_blocks` metadata (PostgreSQL) or a rebuildable per-tenant
  manifest: block ULID, signal, tenant, min/max time, compaction level, size, checksum,
  `location` (`local` | `s3` | `both`), local path, S3 key, state (`uploading` |
  `uploaded` | `cold` | `deleting`). Rebuildable from local directories + S3 prefix
  LIST if lost. The query planner reads the catalog; hot-path queries never LIST S3.
- **Query path**: the planner selects blocks overlapping the time range from the
  catalog; local blocks are read from disk, cold blocks are fetched from S3 (parallel
  GETs; Range GET for Parquet column pruning where available) and optionally cached in
  memory or a separate local cache directory (LRU, never counted as hot). Results from
  overlapping blocks are merged and deduped by series + timestamp. Dashboards over the
  last 7 days touch local disk only; older ranges touch S3.
- **Compaction**: hot blocks compact locally as before. Cold blocks compact in S3
  (Thanos/Mimir-style): read adjacent cold blocks, write a merged block via multipart
  upload, verify checksum, update the catalog, delete source objects; workers stream or
  use ephemeral scratch sized for one block. Optional downsampling (e.g. 5m/1h
  resolution for very old metrics) is future work.
- **Retention**: hot retention is enforced by eviction, not deletion; cold retention
  deletes cold blocks beyond `cold_retention`; S3 lifecycle rules per prefix are a
  backstop. `retention_policies` carries per-tenant/signal `hot_retention_seconds`,
  `cold_retention_seconds`, `upload_policy`.
- **Failure behaviour**:
  - S3 down: ingest continues against local WAL/head; uploads retry with backoff;
    eviction pauses (never delete local before a verified upload); if local disk fills,
    oldest verified-uploaded blocks are evicted first, then 503 backpressure.
  - Local disk failure: with `on_close`, loss is bounded to the current head/WAL window
    (data since the last block cut, plus unflushed WAL); completed blocks are in S3.
    With `after_hot_window`, up to the whole hot window can be lost.
  - Cold query while S3 is unavailable: recent local ranges still answer; older ranges
    return a partial-result warning/error rather than silently returning empty data.
- **Capacity**: local disk ≈ hot-window data + head + WAL + 2× largest compaction block
  + cache. Example: 50k samples/s × 7 days × ~2 B/sample ≈ 60 GB of hot metric blocks
  (plus index overhead) — size the local volume against the measured ingest rate; logs
  and traces are sized by their measured bytes/day. Cold tier is sized by
  `cold_retention`; S3 cost is dominated by cold queries, mitigated by block pruning,
  parallel GETs, caching, and the fact that dashboards usually read hot data.
- **Config example**:

  ```dotenv
  TELEMETRY_STORAGE=tiered
  HOT_RETENTION=7d
  COLD_RETENTION=90d
  UPLOAD_POLICY=on_close
  ```

  (per-tenant/signal overrides in `retention_policies`).
- **Relationship to the other modes**: `tiered` = `s3` plus a local block hot window;
  `s3` keeps only head/WAL locally and treats S3 as the block store; `local` has no S3;
  `s3-only` has no local WAL/head disk. All four share the same block formats, compaction
  and query engines.

#### 3.5.1 Metadata (PostgreSQL, via Laravel Rust models/migrations)

Tables (initial):

- `users`, `sessions`/`password_reset_tokens`, `organizations`, `organization_members`
  (role: owner/admin/editor/viewer), `projects` (tenant unit; slug, retention settings).
- `api_tokens` (hashed token, scopes: `ingest`, `query`, `admin`, project_id, last_used).
- `data_sources` (type: prometheus/loki/tempo/rusttel, url, auth, is_default) — for
  external sources and provisioning.
- `scrape_configs` + `scrape_targets` (job name, interval, timeout, metrics_path,
  scheme, relabel rules JSON, static targets or discovery config).
- `dashboards`, `dashboard_versions`, `folders` (uid, title, JSON model, version,
  folder, created_by).
- `alert_rule_groups`, `alert_rules` (expr, for, keep_firing_for, labels, annotations,
  group interval, project), `alert_states` (fingerprint, state, active_at, fired_at,
  labels, annotations), `alertmanager_configs`/`contact_points`/`notification_policies`/
  `silences`/`inhibition_rules`/`notification_log`.
- `retention_policies` (project, signal, hot/cold retention, upload policy, size).
- `telemetry_blocks` (catalog for tiered/cold blocks: block ULID, signal, time range,
  level, size, checksum, location, local path, S3 key, state) — rebuildable.
- `settings` (key/value per org), `audit_logs`.
- `jobs`/`failed_jobs`/`job_batches` (framework queue tables).

Telemetry blocks, indexes and WAL are **never** stored in PostgreSQL.

#### 3.5.2 Metrics TSDB (from scratch, Prometheus-inspired)

On-disk layout per tenant (local and `s3` modes; `s3-only` keeps the head in memory
and writes segment objects to S3 instead of `wal/` + `chunks_head/`):

```text
storage/tsdb/<tenant_id>/
├── wal/00000001 ... checkpoint.<n>/   # local/s3 modes only
├── chunks_head/                       # local/s3 modes only
└── blocks/<ULID>/meta.json, index, chunks/000001, tombstones
```

- **Series identity**: canonical label set (sorted, `__name__` first) → xxhash64
  fingerprint; collision check against stored label sets.
- **Head**: sharded in-memory map `fingerprint → HeadSeries { labels, chunk }`;
  active chunk flushed at 120 samples or block cut; samples appended with lock-free
  per-shard locking.
- **WAL (local/s3 modes)**: segment files (128 MiB default), records:
  `[type u8][len u32][payload][crc32c u32]` with types `Series`, `Samples`,
  `Tombstones`, `Metadata`; replay rebuilds head; periodic checkpoint compacts old
  segments. Group commit with configurable fsync policy.
- **S3 segment log (`s3-only` mode)**: no local WAL. The head flushes immutable segment
  objects to the time-partitioned S3 prefix (index + XOR chunks, one PUT per flush);
  replay reads segments/blocks since the last checkpoint. See §3.5.0.
- **Block**: cut every 2 hours (configurable); immutable directory:
  - `meta.json`: ULID, min/max time, stats (series count, sample count, chunk count),
    tenant, format version, checksums.
  - `index`: symbol table (sorted deduped strings), series section (sorted labels,
    chunk refs with mint/maxt), postings lists per label pair (sorted series IDs),
    offset tables, TOC, CRC32C per section. Our own binary layout, documented in
    `docs/storage/tsdb-format.md`; versioned magic + version byte.
  - `chunks/000001...`: segment files (512 MiB max), chunk = `len uvarint`, `encoding
    u8`, `data`, `crc32c`; encoding 1 = XOR (delta-of-delta timestamps, XOR float64
    values, variable bit widths), encoding 2 = histogram (Phase 7).
  - `tombstones`: deletion intervals per series.
- **Compaction**: planner picks adjacent blocks/segments (never overlapping unless
  explicitly allowed), merges series/samples, dedupes identical timestamps, rewrites
  index. Local/s3 modes: write to temp dir, fsync, atomic rename, then delete sources.
  `s3-only`: write a new immutable block object (multipart upload), verify checksum,
  then delete source objects; readers dedupe overlapping blocks. Target sizes: 2h → 6h
  → 12h → 24h → 2d → ... up to 10% of retention or 31d. Runs as a queue job with a
  per-tenant lock.
- **Retention**: per-tenant time and size limits; expired blocks deleted; optional
  downsample/aggregation later.
- **Snapshots/backup**: snapshot command copies blocks + a WAL checkpoint.
- **Object storage**: completed blocks uploaded to `s3://<bucket>/tenants/<tenant>/
  metrics/blocks/<ULID>/`; local cache/read-through. In `s3` mode the head and WAL stay
  local and blocks are the S3 copy; in `s3-only` mode the head is memory-only, segments
  and blocks are the only durable copies, and local disk is an optional ephemeral
  cache. Uploads are idempotent by ULID; the local block is deleted only after verified
  upload when `storage=s3`.
- **Tiered placement (`tiered` mode)**: blocks live on local disk while
  `max_time >= now - hot_retention` (default 7d), then are evicted to S3 and served from
  there; upload policy and catalog are described in §3.5.0.
- **Multi-tenancy**: tenant directory + tenant column in metadata; every query is
  tenant-scoped at the storage boundary.

#### 3.5.3 Logs store (Loki-inspired, from scratch)

- **Stream**: tenant + canonical label set (allowlisted labels only; max 30 labels,
  label name/value length limits). Entries carry timestamp (ns), body, structured
  metadata (non-indexed key/values), optional trace_id/span_id.
- **Chunk**: magic `RLOG`, version, codec (zstd), tenant, label set, block table;
  blocks of entries with delta-encoded timestamps, lengths, bodies, metadata symbol
  references, CRC32C per block; flush at ~1.5 MB uncompressed or 2h.
- **Index**: per 24h period, TSDB-style index: streams sorted by labels, postings
  `label=value → stream IDs`, per-stream chunk refs `(chunk ID, min_ts, max_ts)`,
  compressed size; stored with chunks in object storage.
- **Write path**: push/OTLP logs → validate labels → append to in-memory stream buffers
  → flush to chunk + index on size/time → upload. Local/s3 modes: optional local WAL
  for crash safety of buffers. `s3-only` mode: no local WAL; chunks/index are PUT
  directly to S3 (ack after flush, or in-memory ack with the RPO window — §3.5.0).
- **Read path**: selector → postings → streams → chunk pruning by time → fetch/decode
  → line filters → parser/label filters → metric aggregation if LogQL metric query.
- **Retention**: per-tenant; delete index periods and chunks beyond window.
- **Limits**: max line size (e.g. 256 KiB), max labels/stream, max streams per tenant,
  push rate limit, query max entries/bytes.

#### 3.5.4 Traces store (Tempo-inspired, Parquet blocks)

- **Trace block**: time window (1h/2h), written as Apache Parquet via the `arrow` +
  `parquet` crates (we own the schema, partitioning, index and query logic; the file
  format library is not reimplemented). Columns: `trace_id` (16 bytes), `span_id`,
  `parent_span_id`, `name`, `kind`, `start_ns`, `duration_ns`, `status_code`,
  `status_message`, `service_name`, `resource_attrs` (map), `scope_name`,
  `scope_version`, `scope_attrs`, `span_attrs` (map), `events` (list of structs),
  `links` (list of structs). Sorted by `trace_id`, then `start_ns`; row groups sized
  for pruning.
- **Index** (per block, JSON/compact binary): time range, trace_id → row-group
  locations (or a hash index / per-block bloom filter), service names, span names,
  status codes, duration stats; optional inverted index for configured attribute keys.
- **Ingest**: buffer spans in memory grouped by trace; flush block when window closes
  or buffer threshold reached; blocks are written to the configured storage backend
  (local disk or S3; in `s3-only` mode S3 is the only durable copy and Parquet blocks
  are written via multipart upload); late spans handled by allowing overlapping blocks
  and query-time merge (or a small late-arrival window).
- **Trace by ID**: index lookup → read row groups → return all spans of the trace.
- **Search / TraceQL**: time + service/operation/status/duration predicates prune
  blocks; attribute predicates evaluated by scanning the relevant Parquet columns;
  structural operators resolved on the trace tree after candidate traces are loaded.
- **Metrics generation**: background job reads blocks, computes span metrics
  (`traces_spanmetrics_calls_total`, `..._duration` histogram, `..._errors_total`
  by service/operation/status) and service-graph edges (client span → server span) and
  writes them into the metrics TSDB as normal series.
- **Retention**: per-tenant block deletion.
- **Sampling**: ingest-side tail sampling is a pipeline processor (Phase 8); head
  sampling is the client's job; Rusttel stores what it receives and reports dropped
  counts.

#### 3.5.5 Object storage layout

```text
s3://<bucket>/
  tenants/<tenant>/metrics/segments/<YYYY>/<MM>/<DD>/<HH>/<ULID>.seg   # s3-only
  tenants/<tenant>/metrics/blocks/<ULID>/...
  tenants/<tenant>/logs/index/<period>/...  tenants/<tenant>/logs/chunks/<chunk-id>
  tenants/<tenant>/traces/blocks/<ULID>/...
  snapshots/...
```

Storage mode (`TELEMETRY_STORAGE=local|s3|s3-only|tiered`, see §3.5.0):

- `local`: everything under `storage/app/telemetry/...`; S3 disabled.
- `s3`: local head/WAL + completed blocks uploaded to S3 (read-through cache).
- `s3-only`: S3 is the sole durable telemetry store; the head is in memory; segments,
  chunks, indexes and blocks are immutable S3 objects; local disk (if any) is only an
  ephemeral cache/scratch.
- `tiered`: local head/WAL + last N days of blocks (default 7d) on local disk; older
  blocks in S3 (cold); queries merge local and S3 blocks. Upload policy (`on_close` or
  `after_hot_window`) and eviction are in §3.5.0.

S3 is enabled when the framework `s3` feature is configured (`AWS_BUCKET` non-empty —
check the disk configuration before use, per the framework pitfall; custom endpoints
via `AWS_ENDPOINT`, path-style for MinIO with `AWS_USE_PATH_STYLE_ENDPOINT`). Local
block writes are temp-dir → fsync → atomic rename. S3 uploads are multipart with retry
and checksum verification. Objects are immutable; there is no rename on S3, so
compaction writes a new block and deletes sources; readers tolerate overlapping blocks.
Keys are time-partitioned so queries and replay use bounded prefix LISTs, never a
whole-bucket LIST. The framework disk exposes put/get/delete/list; HTTP Range GETs
(needed for Parquet column pruning) are not part of the public disk API — verify in
Phase 0 and use `aws-sdk-s3` range GETs behind the storage trait if absent.

### 3.6 Query engines

#### 3.6.1 PromQL engine

Pipeline: `lexer → parser (Pratt) → AST → type/selector validation → planner → evaluator
→ result serializer`.

- Data types: `InstantVector`, `RangeVector`, `Scalar`, `String`, `Matrix`, `Histogram`.
- Selectors with `=`, `!=`, `=~`, `!~` (fully anchored regex); empty-match semantics;
  `__name__` handling; range selectors with durations; `offset`, `@`, subqueries.
- Evaluator: per-query time range; for each selected series fetch chunks overlapping
  `[start - lookback, end]`; decode XOR; apply staleness; produce samples at step
  timestamps.
- Functions/aggregations/operators: implement the list in §2.3.4 in two waves — core
  (Phase 3) and extended (Phase 7). Track a machine-readable coverage matrix
  (`docs/promql-coverage.md`) and a conformance test corpus.
- Native histograms: parse/store/decode histogram chunks and evaluate
  `histogram_quantile`, `histogram_count`, `histogram_sum`, rate over histograms
  (Phase 7).
- Limits: max samples per query, max series, max range, timeout, concurrent queries.
- API: all Prometheus endpoints listed in §2.3.4, with the standard JSON envelope;
  `time`/`timeout`/`limit` parameters; POST form-encoded and GET; CORS for Grafana.

#### 3.6.2 LogQL engine

- Stream selector, line filters (`|=`, `!=`, `|~`, `!~`), parsers (`json`, `logfmt`,
  `regexp`, `pattern`), label filters (`| key="v"`), `unwrap`, metric queries
  (`rate`, `count_over_time`, `bytes_rate`, `bytes_over_time`, `sum/avg/min/max/count
  by/without`, `topk/bottomk`), range vectors.
- Query path: selector → streams → chunks → decode → filter/parse → aggregate → matrix.
- Loki-compatible API subset: `/loki/api/v1/push`, `/loki/api/v1/query_range`,
  `/loki/api/v1/query`, `/loki/api/v1/labels`, `/loki/api/v1/label/<name>/values`,
  `/loki/api/v1/series`, `/loki/api/v1/tail` (SSE/WS), `/loki/api/v1/format_query`.

#### 3.6.3 TraceQL engine

- Phase 1 subset: attribute matchers on spans (`{service.name="api"}`,
  `{span.http.status_code >= 500}`), duration/status/name matchers, `&&`, `||`, `!`,
  parentheses; span sets with structural operators `>`, `<`, `>>`, `~`, `&`, `|`;
  `select()` and `by()` for metrics; aggregates (`count()`, `avg()`, `max()`, `min()`,
  `sum()`, `quantile_over_time()`), `rate()`.
- Engine: parse → extract time range + block-pruning predicates → candidate traces →
  full trace load → tree evaluation → result (trace list or metric series).

#### 3.6.4 Shared query infrastructure

- Block pruning by time + label postings; per-block metadata cache; chunk/row-group
  cache; parallel series/block reads bounded by a semaphore.
- Per-tenant concurrency, rate and cost limits; query timeouts cancel iterators.
- Result size limits and streaming JSON for large responses.

### 3.7 Alerting engine

- **Rule groups** (per project, evaluation interval, optional limit on concurrent
  evaluations) with recording rules and alerting rules.
- **Rule fields**: `record` or `alert` name, `expr` (PromQL), `for`, `keep_firing_for`,
  `labels`, `annotations`, optional `query_offset`.
- **Evaluation job**: scheduler tick or dedicated queue job evaluates due groups at
  their evaluation timestamp; results from recording rules are written to the TSDB as
  synthetic series (label `__name__` = record name); alert expressions produce active
  alert instances keyed by label-set fingerprint.
- **State machine**: inactive → pending (condition true, timer started) → firing
  (after `for`) → resolved; `keep_firing_for` delays resolution; state persisted in
  PostgreSQL and `ALERTS`/`ALERTS_FOR_STATE` series written to the TSDB.
- **Templating**: Go-template subset with `$labels`, `$value`, `$externalLabels`;
  functions `humanize`, `humanizeDuration`, `printf`, `toUpper`, `toLower`, `title`,
  `reReplaceAll`, `safeHtml`, `match`, `join`, `query` (optional) — document the
  supported set.
- **Alertmanager analog**:
  - Ingest alerts via API (`/api/v2/alerts`) and from the evaluator.
  - Fingerprint = hash of label set; dedupe and update `endsAt`.
  - **Grouping**: `group_by`, `group_wait`, `group_interval`, `repeat_interval`.
  - **Routing tree**: node matchers (`=`, `!=`, `=~`, `!~`), receiver, `continue`,
    child routes; inheritance of group settings.
  - **Inhibition**: source/target matchers + equal labels.
  - **Silences**: matchers + starts/ends + creator/comment; active silence suppresses
    notifications but alerts still show in UI.
  - **Receivers**: webhook (JSON), email (framework mail), Slack incoming webhook,
    PagerDuty Events API v2, generic HTTP; per-receiver templates; retries with
    backoff and notification log.
  - **HA**: single-node v1; state in PostgreSQL; multi-instance dedupe/HA deferred.
- **Alertmanager-compatible API subset**: `/api/v2/alerts`, `/api/v2/silences`,
  `/api/v2/silence/{id}`, `/api/v2/status`, `/api/v2/receivers`, `/api/v2/alerts/groups`.

### 3.8 Scraper and collector

- **Scrape manager** (in-process, Rust):
  - Loads scrape configs from PostgreSQL; computes target sets via discovery
    (static, DNS, file; Kubernetes later).
  - Relabel engine implementing Prometheus `relabel_configs` actions: `replace`,
    `keep`, `drop`, `hashmod`, `labelmap`, `labeldrop`, `labelkeep`, `lowercase`,
    `uppercase`, `keepequal`, `dropequal`, with `source_labels`, `regex`, `target_label`,
    `replacement`, `modulus`, `separator`.
  - Scrape loop per target: HTTP GET with timeout, auth/TLS, `Accept` content
    negotiation, parse Prometheus text/OpenMetrics, apply `metric_relabel_configs`,
    enforce `sample_limit`/`label_limit`, write samples with target labels
    (`instance`, `job`), emit `up`, `scrape_duration_seconds`,
    `scrape_samples_scraped`, `scrape_samples_post_metric_relabeling`.
  - Scheduling via Laravel scheduler/tasks with jitter; per-target state in memory +
    last-scrape metadata in PostgreSQL for the UI.
- **Collector** (Phase 8): a standalone binary target/console command in the same
  crate with YAML config:
  - Receivers: OTLP (HTTP/gRPC), Prometheus scrape, filelog (optional).
  - Processors: memory limiter, batch, attributes/resource, filter, probabilistic
    sampler, tail sampling, transform (subset).
  - Exporters: OTLP (HTTP/gRPC) to Rusttel or another backend, Prometheus remote write,
    debug.
  - Same pipeline semantics as the OTel Collector: per-signal pipelines, fan-out to
    multiple exporters, component `type[/name]` naming.

### 3.9 UI (Inertia + React)

Pages and capabilities:

- **Auth**: login/register/logout, org/project switcher, profile, API tokens.
- **Home / overview**: project health, signal counts, recent alerts, quick links.
- **Dashboards**:
  - list, folders, create/import/export JSON, version history, provisioning.
  - editor: 24-column grid, add/move/resize panels, panel inspector (query editor,
    datasource, legend, unit, thresholds, overrides), variables editor, time range,
    refresh interval, annotations, links.
  - panel types: timeseries (line/area/bars, stacked), stat, gauge, table, logs,
    heatmap, trace list, trace waterfall, service map, text/markdown.
  - data fetching via `/api/v1/query_range` (Prometheus), Loki API, Tempo API, or
    unified `/api/ds/query`.
  - transformations (merge/filter/reduce/organize/rename) implemented client-side and
    documented.
- **Explore**: per-signal query editor with syntax highlighting, query history,
  time range, split view, live tail for logs (SSE; Reverb/WebSocket if enabled),
  trace search + waterfall, metric table/graph.
- **Alerting**: rule groups and rules editor (PromQL with autocomplete), alert
  instances (pending/firing), silences, contact points, notification policies,
  inhibition rules, notification history.
- **Admin**: projects/tenants, users and roles, API tokens, data sources, scrape
  configs/targets (with `up` status), retention, audit log, storage usage.
- **Grafana compatibility**:
  - Prometheus API, Loki API and Tempo API are served natively so Grafana can add
    Rusttel as a data source without a plugin.
  - Dashboard JSON import/export round-trips the classic model (subset of panel types
    and fields documented in `docs/grafana-compatibility.md`).
  - Optional `/api/ds/query` endpoint accepting Grafana-style queries for Rusttel data
    sources.

### 3.10 Multi-tenancy, auth and security

- **Tenant resolution** per request: API token → project; UI session → selected
  project; Loki `X-Scope-OrgID` (mapped to project slug); OTLP headers
  (`Authorization: Bearer <token>` or `x-rusttel-project` + token).
- **Tokens**: random 32-byte secret, stored hashed (Argon2 or SHA-256 + pepper for
  high-entropy tokens); scopes `ingest`, `query`, `admin`; per-project; revocable;
  `last_used_at`; shown once.
- **UI auth**: framework sessions, CSRF, password hashing (framework), optional
  social login later; roles owner/admin/editor/viewer enforced in handlers/services.
- **Isolation**: every storage path, index lookup and query is tenant-scoped; tests
  assert cross-tenant invisibility.
- **Ingest hardening**: body size limits (raise `LimitBody` to 64 MiB on OTLP routes;
  reject over-limit), gzip bomb protection (decompressed cap), protobuf/JSON depth
  limits, label/series/stream limits, rate limits per token/project, timeouts.
- **Query hardening**: max samples/series/range, timeouts, concurrency semaphore,
  regex complexity limits (regex crate is linear-time), no unbounded memory.
- **Scrape SSRF**: configurable allow/deny of private/link-local IPs and ports;
  targets are admin-controlled; document the trade-off.
- **Secrets**: data-source credentials encrypted at rest (framework encryption);
  never logged; tokens redacted in audit logs.
- **Audit log**: who changed dashboards, tokens, retention, alert rules.
- **Headers/CORS**: CORS for API routes (Grafana/browser), security headers via
  framework middleware, trusted hosts configured via `APP_URL`.

### 3.11 Limits, performance, capacity

- Ingest: parse → buffer → batch write. Target v1 single node: ≥ 50k samples/s
  metrics, ≥ 10k spans/s, ≥ 10 MB/s logs (measured in Phase 8 benchmarks on the
  reference host; these are goals, not claims).
- Query: instant/range queries over hours of data in < 1s for typical selectors;
  explicit timeouts; block pruning must make time-range queries proportional to
  overlapping blocks, not total retention.
- Memory: bounded head (max series, max samples), bounded query concurrency, caches
  with size limits, memory_limiter-style backpressure (503 + Retry-After on overload).
- Disk: local/s3 modes hold WAL + head + blocks; `s3-only` needs no durable local disk
  (optional ephemeral cache/scratch for compaction, sized to one block or streamed).
  Compaction transient space (2x block size) locally; S3-only pays in PUT/GET requests
  and object count instead of disk.
- Capacity formula (from Prometheus practice): disk ≈ retention_seconds ×
  samples_per_second × bytes_per_sample (~1–2 B compressed + index overhead). For
  S3-only, estimate object count × request price and per-query GETs; flush windows and
  segment sizes are the tuning knobs. For `tiered`, local disk ≈ hot_retention × ingest
  rate × bytes/sample (+ head, WAL, 2× compaction scratch); cold tier ≈ (cold_retention
  − hot_retention) × ingest rate × bytes/sample in S3.

### 3.12 Crates and technology choices

| Concern | Choice |
|---|---|
| Web framework | laravel-rust 0.4.x (Axum handlers, Inertia, queues, scheduler, tasks) |
| Database | PostgreSQL via `database-postgres` |
| Cache/queue | Redis via `redis` (queue + locks) |
| Object storage | framework `s3` disk (`AWS_BUCKET`, custom `AWS_ENDPOINT`); `aws-sdk-s3` range GETs behind the storage trait if the disk API lacks them |
| OTLP messages | `opentelemetry-proto` + `prost` (official protobuf schema) |
| OTLP/gRPC | `tonic` (Phase 8, background task with scoped context) |
| Remote write | `snap` (snappy) + prost `prometheus.WriteRequest` (own proto module) |
| Compression | `zstd`, `flate2` (gzip) |
| Checksums | `crc32c` (Castagnoli) |
| Hashing | `xxhash-rust` or `ahash` for series fingerprints; `blake3` for block IDs if needed |
| IDs | `ulid` for blocks, `uuid` for entities |
| Regex | `regex` (linear-time; full-anchor matchers) |
| Trace blocks | `arrow` + `parquet` crates |
| Time | `chrono`/`time` (nanosecond timestamps as i64/u64) |
| Concurrency | `tokio` (via framework), `parking_lot`/`dashmap` for head shards, `semaphore` for query limits |
| Serialization | `serde`, `serde_json`, `serde_yaml` (configs/provisioning) |
| Frontend | starter Inertia + React + Vite + Tailwind; chart library of choice (e.g. uPlot/recharts) |
| Testing | framework `#[laravel::test]`, `cargo test`, `proptest`/`arbitrary` for codecs/parsers, `criterion` benches |

All crates must be checked at Phase 0 for MSRV (Rust 1.99), licenses, and compatibility
with laravel-rust 0.4's dependency versions (notably `opentelemetry`/`tracing`).

---

## 4. API Surface (v1)

**Ingest**

- `POST /v1/traces`, `POST /v1/metrics`, `POST /v1/logs` — OTLP/HTTP (protobuf + JSON,
  gzip). Responses: protobuf or JSON `Export*ServiceResponse`, including
  `partial_success`.
- `POST /api/v1/write` — Prometheus remote write (snappy protobuf, RW 1.0; RW 2.0 in
  Phase 7).
- `POST /loki/api/v1/push` — Loki push (JSON and snappy protobuf).
- `POST /api/v2/spans`, `POST /api/traces` — Jaeger/Zipkin (optional, Phase 6).
- gRPC `opentelemetry.proto.collector.{trace,metrics,logs}.v1.{Trace,Metrics,Logs}Service`
  on :4317 (Phase 8).

**Prometheus HTTP API**

`/api/v1/query`, `/api/v1/query_range`, `/api/v1/series`, `/api/v1/labels`,
`/api/v1/label/:name/values`, `/api/v1/metadata`, `/api/v1/targets`,
`/api/v1/rules`, `/api/v1/alerts`, `/api/v1/query_exemplars`,
`/api/v1/parse_query`, `/api/v1/format_query`, `/api/v1/status/{buildinfo,config,
flags,runtimeinfo,tsdb}`.

**Loki API subset**

`/loki/api/v1/query`, `/loki/api/v1/query_range`, `/loki/api/v1/labels`,
`/loki/api/v1/label/:name/values`, `/loki/api/v1/series`, `/loki/api/v1/tail`,
`/loki/api/v1/format_query`.

**Tempo-compatible traces API subset**

`GET /api/traces/:traceID`, `GET /api/search`, `GET /api/search/tag/:tag/values`,
`POST /api/search` (TraceQL), `GET /api/metrics/query` / `/api/metrics/query_range`
(TraceQL metrics).

**Alertmanager-compatible subset**

`/api/v2/alerts`, `/api/v2/alerts/groups`, `/api/v2/silences`, `/api/v2/silence/:id`,
`/api/v2/status`, `/api/v2/receivers`.

**Application API (session-authenticated, JSON or Inertia)**

- auth: `/login`, `/register`, `/logout`, `/forgot-password`, `/reset-password`
- orgs/projects/members/tokens CRUD
- dashboards: `/api/dashboards` CRUD, `/api/dashboards/:uid/versions`,
  `/api/dashboards/import`, `/api/dashboards/:uid/export`
- data sources, scrape configs/targets, retention, settings
- alert rules/groups, contact points, notification policies, silences, notification log
- explore queries reuse the signal APIs; live tail via SSE
- admin: users, audit logs, storage usage, health `/up` and `/health`

---

## 5. Database Schema Overview (PostgreSQL metadata)

| Table | Key columns |
|---|---|
| `users` | id, name, email (unique), password_hash, timestamps |
| `organizations` | id, name, slug (unique), timestamps |
| `organization_members` | org_id, user_id, role (owner/admin/editor/viewer) |
| `projects` | id, org_id, name, slug, retention settings, timestamps |
| `api_tokens` | id, project_id, name, token_hash, scopes, last_used_at, expires_at |
| `folders` | id, project_id, uid, title, parent_id |
| `dashboards` | id, project_id, folder_id, uid, title, tags, model (JSONB), version, created_by, updated_by |
| `dashboard_versions` | id, dashboard_id, version, model (JSONB), created_by, created_at |
| `data_sources` | id, project_id, name, type, url, json_data, secure_json_data (encrypted), is_default |
| `scrape_configs` | id, project_id, job_name, scrape_interval_ms, scrape_timeout_ms, metrics_path, scheme, relabel_configs (JSONB), config (JSONB) |
| `scrape_targets` | id, scrape_config_id, url, labels (JSONB), last_scrape_at, last_up, last_error |
| `alert_rule_groups` | id, project_id, name, interval_ms, evaluation_offset_ms, enabled |
| `alert_rules` | id, group_id, kind (record/alert), name, expr, for_ms, keep_firing_for_ms, labels (JSONB), annotations (JSONB), order |
| `alert_states` | id, project_id, rule_id, fingerprint, state, labels (JSONB), annotations (JSONB), active_at, fired_at, resolved_at, value |
| `contact_points` | id, project_id, name, type, settings (encrypted JSONB) |
| `notification_policies` | id, project_id, route (JSONB tree), group_wait_ms, group_interval_ms, repeat_interval_ms |
| `silences` | id, project_id, matchers (JSONB), starts_at, ends_at, created_by, comment, status |
| `inhibition_rules` | id, project_id, source_matchers, target_matchers, equal_labels |
| `notification_log` | id, project_id, alert_fingerprint, receiver, status, error, payload, created_at |
| `retention_policies` | id, project_id, signal (metrics/logs/traces), hot_retention_seconds, cold_retention_seconds, upload_policy, retention_bytes |
| `audit_logs` | id, project_id, user_id, action, target_type, target_id, metadata (JSONB), created_at |
| `settings` | project_id, key, value (JSONB) |
| framework tables | `jobs`, `failed_jobs`, `job_batches`, `job_batch_jobs`, sessions, cache |

Indexes: unique on slugs/uids/email; `(project_id, name)` for rules/groups; `(project_id,
state)` for alert states; GIN on JSONB only where queried.

---

## 6. Development Roadmap

Development is incremental. Every phase ends with a working, tested application and
recorded evidence (commands, outputs, benchmarks). Do not mark a phase complete based
on routes, schema or UI alone. If a gate fails, document the blocker and revise the
approach before proceeding.

### Phase 0 — Framework Validation, Spikes and Architecture Decisions

Tasks:

1. Generate the starter: `laravel new rusttel --rust`; inspect the full structure.
2. Read the version-matched docs inside the installed crate (`docs/`), especially
   routing/handlers, requests/responses, models/migrations, queues, tasks, scheduler,
   storage/S3, redis, inertia, testing, tracing.
3. Record exact versions: rustc, laravel-rust, cargo tree, Node/bun, PostgreSQL, Redis.
4. Spikes (each with a written result):
   - Read raw binary request bodies: `request.content() -> Option<&Bytes>` and raise
     `LimitBody` to 64 MiB for ingest routes; verify 64 MiB payloads are accepted and
     >limit returns 413.
   - Return binary responses with `Content-Type: application/x-protobuf` (Vec<u8> /
     Bytes) for OTLP responses.
   - Decode an OTLP `ExportTraceServiceRequest` / metrics / logs with
     `opentelemetry-proto` + `prost`; encode a response; handle gzip.
   - Snappy + protobuf remote-write decode (`snap`).
   - Background work: `task::spawn_blocking` for CPU-bound parse/encode; queue job
     round-trip; scheduler tick; context propagation into background tasks.
   - S3 disk with a MinIO/localstack bucket (or local disk fallback) for block
     put/get/delete/list; atomic local writes; custom endpoint + path style.
   - S3-only spike: measure PUT/GET latency and cost per segment at 1–8 MB, multipart
     upload, conditional PUT (`If-None-Match`), range GET for Parquet (framework disk
     vs `aws-sdk-s3`), prefix LIST behaviour, and behaviour when S3 is slow/unavailable
     (buffer cap → 503). Record the chosen `s3-only` ack mode and RPO.
   - Tiered spike: block upload on close + catalog state transitions, eviction job
     deleting local only after verified upload, query across the hot/cold boundary
     (local + S3 blocks), and behaviour when S3 is unavailable or local disk is full.
   - Tonic gRPC server as a scoped background task (feasibility only; implemented in
     Phase 8).
   - `opentelemetry` feature: point Laravel's own OTLP exporter at a local sink and
     confirm spans arrive (dogfooding path).
5. Decide and document (ADRs in `docs/adr/`): storage layout, block formats, canonical
   model, tenancy model, query engine structure, alerting model, UI data contract.
6. Establish CI (fmt, clippy `-D warnings`, tests, frontend build), health endpoint,
   initial migrations, base layout.

Deliverables: working starter app; capability report; ADRs; CI; `/health`; empty
dashboard shell; documented exact versions.

Exit criteria: app starts with the documented dev command; PostgreSQL migrations run;
frontend loads; every spike has a recorded result with the exact code path; no
unresolved feasibility blocker hidden behind a placeholder.

### Phase 1 — Identity, Projects and Metadata

Implement: users/auth (register/login/logout/password reset), organizations, members
and roles, projects (tenants), API tokens with scopes, sessions, audit log skeleton,
project switcher, settings/retention models, base Inertia layout, admin shell.

Acceptance: users can register/login, create an org and project, invite members,
issue/revoke API tokens; token auth works on an API route; roles enforced; tests cover
each flow; tenant isolation helper is in place and tested.

### Phase 2 — Metrics Ingestion (OTLP, Remote Write, Scrape)

Implement:

- OTLP/HTTP metrics: protobuf + JSON decoding, gzip, resource/scope/point mapping,
  temporality handling (delta→cumulative), label sanitization, `partial_success`
  responses, auth/tenant resolution, rate/body limits.
- Prometheus remote write: snappy protobuf decode, series/samples/metadata mapping,
  dedupe within batch, response 204/400 semantics.
- Scrape manager: config CRUD, static/DNS/file discovery, relabel engine, scrape loop,
  exposition parser (Prometheus text + OpenMetrics), synthetic `up`/scrape metrics.
- Head + WAL/segment write path: series creation, sample append, local WAL records and
  replay (local/s3), S3 segment log + replay (`s3-only`), checkpointing; in-memory
  query of recent data (debug endpoint).
- `target_info` generation and resource-attribute label policy.

Acceptance: OTLP metrics payload (generated by a real OTel SDK fixture and by the
collector) ingested and visible in the debug query; remote-write payload ingested;
a local `/metrics` target is scraped every interval with `up=1`; WAL replay restores
the head after restart (local/s3) and S3 segment replay restores the head in `s3-only`
(MinIO in CI); delta→cumulative conversion tests pass; limits return correct
status codes; unit + integration tests.

### Phase 3 — Metrics TSDB, PromQL and Prometheus API

Implement:

- Block format: index (symbols, series, postings, offsets, TOC, CRC), chunks (XOR
  encode/decode, CRC), `meta.json`, writer/reader, validation.
- Head cut to 2h blocks; compaction planner/executor (adjacent merge, dedupe, atomic
  replace); retention by time/size; tombstones; snapshot command.
- Block storage via the `StorageBackend`: local disk, S3 with read-through cache,
  `s3-only` (immutable segment/block objects, prefix-based catalog, no local durable
  disk), and `tiered` (hot local window default 7d, upload on close or at hot-window
  expiry, verified-upload eviction, cold query fan-out); per-tenant paths.
- Block catalog (`telemetry_blocks`): location/state transitions, rebuild from local
  + S3 listings, query planner integration.
- PromQL: lexer, parser, AST, type checking, selector evaluation with postings and
  time pruning, range/instant evaluation, staleness/lookback, operators and vector
  matching, core aggregations and functions; extended function list; subqueries,
  `offset`, `@`.
- Prometheus HTTP API (all endpoints in §4), JSON envelope, parameters, error types.
- Query limits (samples, series, range, timeout, concurrency).

Acceptance: samples ingested then queried via `/api/v1/query` and `query_range` match
expected values across restarts and compactions; XOR round-trip property tests; WAL
crash recovery test; `s3-only` restart/compaction test against MinIO (no local durable
state); `tiered` test with a short hot window (e.g. 1h) proving hot local blocks are
served locally, blocks older than the window are served from S3, eviction never deletes
before verified upload, and a range query across the boundary returns the same answers;
compaction correctness test (same answers before/after); a
conformance corpus of PromQL queries with expected outputs (from the Prometheus test
suite style) passes for the documented coverage matrix; API contract tests; Grafana
can be pointed at Rusttel as a Prometheus data source and renders a graph (smoke test
in docker compose).

### Phase 4 — Alerting

Implement:

- Rule groups/rules CRUD + YAML/JSON provisioning; recording rules writing to TSDB;
  alert rule evaluation job with evaluation timestamps, `for`, `keep_firing_for`,
  labels/annotations, Go-template subset.
- Alert state machine with persistence; `ALERTS` and `ALERTS_FOR_STATE` series.
- Alertmanager analog: alert API, fingerprint/dedupe, grouping, routing tree,
  inhibition, silences, receivers (webhook, email, Slack, PagerDuty, generic HTTP),
  notification log, retries/backoff.
- Alerting UI: rules, active alerts (pending/firing), silences, contact points,
  notification policies, history.

Acceptance: rule fires only after `for`; resolves and honors `keep_firing_for`;
recording rule output is queryable; routing/grouping/inhibition/silence unit tests
cover edge cases; webhook receiver receives exactly one grouped notification per
group interval; restart preserves pending/firing state; Alertmanager-compatible API
smoke tests.

### Phase 5 — Logs

Implement:

- OTLP logs ingest (protobuf/JSON, gzip) and Loki push (JSON + snappy protobuf);
  stream label derivation/allowlist; limits.
- Log chunk format (zstd blocks, symbol table, CRC), in-memory buffers, flush to
  chunks, index writer (postings, stream → chunk refs), storage via `StorageBackend`
  (local, S3, S3-only, tiered hot/cold), retention.
- LogQL engine (stream selectors, line filters, parsers, label filters, unwrap,
  metric queries) and Loki API subset.
- Logs UI: Explore logs, live tail (SSE), log-to-trace correlation (`trace_id` links),
  metric query panel support.
- Query limits: max entries, bytes scanned, timeout.

Acceptance: logs pushed via OTLP and Loki push are queryable by selector and line
filter; chunk/index round-trip and crash tests; LogQL unit tests including parsers and
metric queries; retention deletes old chunks; live tail streams new entries; tenant
isolation tests.

### Phase 6 — Traces

Implement:

- OTLP traces ingest (protobuf/JSON, gzip); span validation; optional Jaeger/Zipkin
  receivers.
- Trace block writer (Parquet via arrow/parquet) + index (trace-id lookup, block
  metadata, bloom/hash index), storage via `StorageBackend` (local, S3, S3-only, tiered
  hot/cold; range GETs for Parquet), retention, late-span handling.
- Trace-by-ID API, search API, TraceQL subset (attribute/duration/status/name
  matchers, logical and structural operators, select/by, metrics subset).
- Trace UI: search, trace waterfall, span details (attributes/events/links), service
  map from service-graph data, logs correlation.
- Metrics generator: span metrics (calls, duration histogram, errors) and service
  graph edges written to metrics TSDB; expose as normal PromQL series.

Acceptance: a multi-service trace (fixture with parent/child across services) is
ingested and retrieved by ID; TraceQL searches return the right traces; Parquet block
round-trip and index pruning tests; trace-by-ID lookup does not scan all blocks;
generated span metrics are queryable via PromQL; retention works; UI waterfall renders
a fixture trace.

### Phase 7 — Dashboards, Explore and Grafana Compatibility

Implement:

- Dashboard JSON model (classic), CRUD, versions, folders, import/export, provisioning
  from files.
- Panel renderer: timeseries, stat, gauge, table, logs, heatmap, trace list/waterfall,
  service map, text; grid layout; panel editor; variables (query/custom/constant/
  interval/textbox/datasource); transformations; annotations; links.
- Unified query endpoint `/api/ds/query` (optional) + native Prometheus/Loki/Tempo APIs
  for Grafana data sources.
- Explore page for all signals; query history; live tail; trace search.
- Grafana compatibility tests: docker compose with real Grafana pointing at Rusttel
  as Prometheus/Loki/Tempo data source; dashboard JSON import/export round-trip;
  documented compatibility matrix.
- Native histograms in PromQL (store, decode, functions); remote write 2.0 (optional
  if time allows; else documented as next).

Acceptance: a dashboard with variables and several panel types renders live data and
persists; imported Grafana dashboard JSON (classic model, supported panels) renders
correctly; exported JSON re-imports losslessly; Grafana can query Rusttel for metrics,
logs and traces; compatibility matrix is complete and tested.

### Phase 8 — Collector, gRPC, Object Storage, Operations and Hardening

Implement:

- OTLP/gRPC server on :4317 (Tonic, scoped Laravel context), sharing the HTTP ingest
  pipeline; message-size limits, gzip, partial success.
- Collector mode: YAML config, OTLP/Prometheus receivers, processors (memory limiter,
  batch, attributes/resource, filter, probabilistic + tail sampling, transform
  subset), OTLP/remote-write/debug exporters; single binary/command.
- Scaling/ops: worker role separation (queue names), S3-backed blocks for all signals,
  backup/restore commands, retention jobs, storage usage reporting, graceful shutdown
  (flush head/chunks), health/readiness endpoints, metrics for Rusttel itself
  (`/metrics` Prometheus exposition).
- Security: audit, rate limits, SSRF guard for scrapes, secret encryption, dependency
  audit, fuzz targets for parsers/codecs.
- Performance: criterion benches and load tests for ingest/query/compaction; record
  measured numbers against §3.11 targets; optimize hot paths found.
- Docs: deployment (single node, Docker/CI), configuration reference, API reference,
  storage format specs, operations runbook, upgrade notes.
- Dogfood: run Rusttel with the `opentelemetry` feature exporting to itself; add a
  dashboard for Rusttel's own metrics/traces/logs.

Acceptance: OTel SDK/collector sends over gRPC and HTTP; collector pipeline processes
and forwards all three signals; a crash during ingest loses no acknowledged data;
backup/restore reproduces query results; load tests meet or document deviations from
targets; security checklist complete; Rusttel dashboard shows its own telemetry.

---

## 7. Testing and Interoperability Strategy

- **Unit tests** (framework `#[laravel::test]` for app flows, `cargo test` for engines):
  label canonicalization, matchers, relabel actions, exposition parser, OTLP decoding
  for each signal, remote-write decoding, WAL replay, chunk XOR encode/decode,
  index build/query, block reader/writer, compaction, retention, LogQL/TraceQL/PromQL
  parsers and evaluators, alert state machine, template functions, notification
  routing.
- **Property tests** (`proptest`): chunk encode→decode equals input; index postings
  set operations; WAL record round-trip; parser never panics on arbitrary input
  (also fuzz targets).
- **Golden fixtures**: real payloads produced by OpenTelemetry SDKs and the
  OpenTelemetry Collector (committed under `tests/fixtures/otlp/`), Prometheus
  exposition files, remote-write payloads, Loki push payloads, Grafana dashboard JSON
  samples, TraceQL/LogQL/PromQL query corpora with expected results.
- **Compatibility harness**: docker compose with Prometheus, Grafana, Loki/Tempo
  (optional) to compare Rusttel's Prometheus API responses against Prometheus for the
  documented query corpus, and to verify Grafana can query Rusttel; run in CI nightly
  or on demand (not every commit if too heavy).
- **Integration tests**: end-to-end per signal (ingest → flush → query), restart/crash
  recovery (`kill -9` during ingest, WAL replay), compaction, retention, multi-tenant
  isolation, rate limits, auth scopes.
- **UI tests**: Inertia page tests with framework test client; browser smoke tests
  (optional) for dashboard rendering and explore.
- **Performance tests**: criterion benchmarks for codecs/index/query; load generator
  (Rust or k6) for OTLP/remote-write/logs; measure p50/p95 query latency, ingest
  throughput, memory, disk per sample.
- **Definition of a phase gate**: all new tests pass, `cargo fmt --check`,
  `cargo clippy --all-targets -- -D warnings`, frontend build passes, and the phase's
  acceptance list is demonstrated with recorded commands/output.

## 8. Performance Targets (v1, single node, to be measured in Phase 8)

| Path | Target |
|---|---|
| Metrics ingest (OTLP/remote write) | 50k samples/s sustained, p99 request latency < 200 ms for 10k-sample batches |
| Traces ingest | 10k spans/s sustained |
| Logs ingest | 10 MB/s sustained |
| Instant query (1 series, 1h) | p95 < 200 ms |
| Range query (100 series, 6h, 15s step) | p95 < 1 s |
| Log query (1h, 10 GB/day tenant, selective filter) | p95 < 2 s |
| Trace by ID | p95 < 300 ms |
| Compaction | 2h→6h block in < 60 s at 50k samples/s ingest |
| Memory | bounded head; steady state < 4 GB for target ingest |

These are engineering goals; the plan requires measuring and reporting actual numbers,
not assuming them.

## 9. Risks and Open Questions

| Risk | Mitigation / decision point |
|---|---|
| Custom TSDB correctness (index/chunk bugs) | Property tests, Prometheus format docs as reference, golden round-trips, compaction equivalence tests, conservative feature order |
| PromQL surface is large | Coverage matrix, phased waves, conformance corpus; do not claim full compatibility beyond tested list |
| OTLP binary bodies through laravel-rust | Phase 0 spike: `request.content()` bytes + `LimitBody`; binary responses via `Vec<u8>`/`Bytes`; fallback is a framework-compatible handler wrapper — decide in Phase 0, do not silently bypass the framework |
| gRPC server outside Laravel lifecycle | Phase 0 feasibility, Phase 8 implementation with `Context::scope` around every callback; HTTP ingest is the primary path until then |
| Memory pressure from high-cardinality metrics | Limits (series per tenant, samples per query), head bounds, cardinality warnings in UI, denylist for noisy attributes |
| Trace search performance | Parquet column pruning + block metadata + index; documented query limits; attribute inverted index as optimization |
| Alert evaluation at scale | Evaluate groups via queue with per-group scheduling, query limits, skip overlapping runs (lock per group) |
| S3 consistency / block visibility | Immutable ULID blocks/segments, upload-then-commit, checksum verify, read-through cache; readers dedupe overlapping blocks; test against MinIO |
| S3-only durability (no local WAL) | Ack-after-flush default (RPO 0 for acked writes), or explicit in-memory ack with documented RPO window; buffer cap + 503 backpressure; never silently drop |
| S3-only request cost/latency | Batch flush windows, ≥1 MB segments where possible, time-partitioned prefixes, parallel GETs, cache, block pruning; measure PUT/GET cost in the Phase 0 spike |
| Tiered local-disk loss before upload | Default `UPLOAD_POLICY=on_close` (completed blocks in S3, only head/WAL at risk); `after_hot_window` documented as losing up to the hot window; never delete local before verified upload |
| Tiered catalog drift / boundary bugs | Catalog rebuildable from local dirs + S3 prefix LIST; block-granular eviction (never split a block); boundary test in CI with a 1h hot window; query across boundary compared before/after eviction |
| Cold query latency | Block pruning via catalog, parallel S3 GETs, read-through cache, Range GET for Parquet, partial-result warning when S3 fails |
| Grafana JSON model evolution | Classic model first, versioned schema, compatibility matrix, import/export tests |
| Frontend complexity (dashboard editor) | Reuse starter components; build panel renderers incrementally; ship read-only/import first if needed but complete the editor in Phase 7 |
| Clock skew in distributed telemetry | Store source timestamps; document staleness/lookback; future: clock-skew warnings |
| Security of scrape targets (SSRF) | Admin-only config, private-IP policy, timeouts, redirect limits |
| Retention vs compaction space | 80–85% disk budget guidance; compaction planner checks free space; metrics for disk usage |

Open questions to resolve in Phase 0/early phases (record decisions in ADRs):

1. Exact OTLP JSON encoding coverage needed for v1 (protobuf is primary; JSON required
   by spec for HTTP — implement both).
2. Delta temporality storage choice: convert at ingest (chosen) vs store raw with
   temporality metadata (revisit if conversion loses precision).
3. Log label policy: fixed allowlist vs per-project configurable; default allowlist.
4. Trace block window and late-span handling (overlapping blocks vs small delay).
5. Whether `/api/ds/query` is needed in v1 given native Prometheus/Loki/Tempo APIs.
6. Retention granularity (per project per signal) and default values.
7. Single-node HA story: PostgreSQL/Redis are shared services; telemetry files are
   local in `local`/`s3` modes and S3-only in `s3-only` — document backup/restore as the
   v1 durability story (S3 versioning/lifecycle as an extra backstop).
8. Default `TELEMETRY_STORAGE` and `INGEST_ACK` values for production deployments;
   `s3-only` with `after_flush` is the proposed default when a bucket is configured.
9. Default hot window per signal for `tiered` (proposed: 7d for metrics, configurable
   per tenant/signal for logs and traces) and default `UPLOAD_POLICY` (proposed:
   `on_close`).

## 10. Definition of Done (v1)

- A user can register, create an org and project, issue tokens, and isolate tenants.
- OTel SDKs/collector can send metrics, logs and traces over OTLP/HTTP (and gRPC in
  Phase 8); Prometheus can remote-write and be scraped; Loki clients can push.
- Metrics are stored in the custom TSDB with WAL/segment log, blocks, compaction and
  retention;
  PromQL queries and the Prometheus HTTP API work for the documented coverage matrix.
- Logs are stored in the custom chunk/index store; LogQL queries and the Loki API
  subset work.
- Traces are stored in Parquet blocks with an index; trace-by-ID, search and the
  TraceQL subset work; span metrics and service graph are generated.
- Alert rules evaluate, fire, resolve and notify through grouped/routed/silenced
  channels; alerting UI works.
- Dashboards with variables and the supported panels render live data; Grafana JSON
  import/export works; real Grafana can query Rusttel as a data source.
- Collector/agent, object storage (local, s3, s3-only and tiered modes tested,
  including a 7-day-style hot window with cold S3 queries), backups, rate limits,
  audit, security checks and documentation are in place.
- All tests, fmt, clippy and frontend builds pass; benchmarks are measured and
  recorded; no phase acceptance item is left unverified.

## 11. Operating Rules for Implementation Agents

1. Inspect the installed laravel-rust version's own `docs/` before writing framework
   code; trust the crate's docs over memory or `main`.
2. Read the starter's `AGENTS.md` (if present) and follow its conventions.
3. Keep telemetry data out of PostgreSQL; PostgreSQL is metadata only.
4. Never introduce a second web framework, a workspace, or a separate service without
   an explicit requirement and a recorded ADR.
5. Every storage format change bumps a format version and adds round-trip tests.
6. Every query-language change adds parser/evaluator tests and updates the coverage
   matrix.
7. No silent fallbacks: if a framework capability is missing, document the blocker and
   the chosen alternative in the ADR, and verify it with a spike.
8. Preserve the official starter structure; add modules only when code exists.
9. Run `cargo fmt`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, and the
   frontend build before claiming completion.
10. Record exact commands and outputs as evidence for each phase gate.
11. Do not claim compatibility (PromQL/LogQL/TraceQL/Grafana/OTLP) beyond what the
    tests demonstrate.
12. Keep this plan current: update sections when a decision changes, and note the date.

## 12. References (official documentation)

- OpenTelemetry concepts — signals: https://opentelemetry.io/docs/concepts/signals/
- OpenTelemetry traces: https://opentelemetry.io/docs/concepts/signals/traces/
- OpenTelemetry metrics: https://opentelemetry.io/docs/concepts/signals/metrics/
- OpenTelemetry logs: https://opentelemetry.io/docs/concepts/signals/logs/
- Context propagation: https://opentelemetry.io/docs/concepts/context-propagation/
- OTLP specification: https://opentelemetry.io/docs/specs/otlp/
- Metrics data model: https://opentelemetry.io/docs/specs/otel/metrics/data-model/
- Logs data model: https://opentelemetry.io/docs/specs/otel/logs/data-model/
- Tracing API: https://opentelemetry.io/docs/specs/otel/trace/api/
- Collector architecture: https://opentelemetry.io/docs/collector/architecture/
- Prometheus overview: https://prometheus.io/docs/introduction/overview/
- Prometheus data model: https://prometheus.io/docs/concepts/data_model/
- Prometheus storage / TSDB: https://prometheus.io/docs/prometheus/latest/storage/
- Prometheus TSDB format (index/chunks): https://github.com/prometheus/prometheus/tree/main/tsdb/docs/format
- PromQL basics: https://prometheus.io/docs/prometheus/latest/querying/basics/
- Prometheus alerting rules: https://prometheus.io/docs/prometheus/latest/configuration/alerting_rules/
- Alertmanager: https://prometheus.io/docs/alerting/latest/alertmanager/
- Remote write 2.0 spec: https://prometheus.io/docs/specs/remote_write_spec_2_0/
- Grafana dashboard JSON model: https://grafana.com/docs/grafana/latest/visualizations/dashboards/build-dashboards/view-dashboard-json-model/
- Grafana provisioning: https://grafana.com/docs/grafana/latest/administration/provisioning/
- Grafana alerting provisioning: https://grafana.com/docs/grafana/latest/alerting/set-up/provision-alerting-resources/
- Loki architecture: https://grafana.com/docs/loki/latest/get-started/architecture/
- Tempo architecture: https://grafana.com/docs/tempo/latest/introduction/architecture/
- Tempo metrics-generator: https://grafana.com/docs/tempo/latest/metrics-from-traces/metrics-generator/
- Cortex architecture: https://cortexmetrics.io/docs/architecture/
- Thanos object storage contract: https://thanos.io/v0.30/proposals-done/201901-read-write-operations-bucket.md/
- laravel-rust docs: https://laravel.com/rust/docs (and the `docs/` folder in the installed crate)
