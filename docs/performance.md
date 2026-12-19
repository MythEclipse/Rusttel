# Performance

Measured on the development machine with `cargo bench --bench tsdb -- --warm-up-time 1 --measurement-time 2`
(Criterion). Numbers are indicative single-thread codec/parser costs; end-to-end ingest
throughput depends on disk, PostgreSQL and S3 latency.

| Benchmark | Result |
|---|---|
| Chunk encode, 3600 samples (15s step) | ~9.8 µs |
| Chunk decode, 3600 samples | ~8.4 µs |
| Label canonicalize + xxh3 fingerprint (6 labels) | ~426 ns |
| PromQL parse (rate/aggregation/group_left expression) | ~61 µs |
| Exposition parse, 1000 samples across 50 metrics | ~283 µs |
| LogQL parse | see `cargo bench` output |

## Running benchmarks

```shell
cargo bench --bench tsdb
```

## Load testing

A repeatable load test can be driven with `curl`/`k6` against the ingest endpoints:

- OTLP/HTTP: `POST /v1/metrics`, `/v1/logs`, `/v1/traces` (protobuf or JSON).
- Prometheus: `POST /api/v1/write` (remote write), `POST /api/v1/exposition`.
- Loki: `POST /loki/api/v1/push`.

Generate load with the Rusttel collector (`collector:run`) or any OpenTelemetry SDK pointed at
the HTTP/gRPC endpoints. Watch `GET /metrics` for head series/samples and block counts while
load runs, and check `telemetry:status` for per-tenant storage.

## Targets (PLAN.md §8)

| Path | Target | Status |
|---|---|---|
| Metrics ingest | 50k samples/s sustained | not yet measured end-to-end |
| Traces ingest | 10k spans/s sustained | not yet measured end-to-end |
| Logs ingest | 10 MB/s sustained | not yet measured end-to-end |
| Instant query (1 series, 1h) | p95 < 200 ms | not yet measured |
| Range query (100 series, 6h, 15s) | p95 < 1 s | not yet measured |
| Trace by ID | p95 < 300 ms | not yet measured |
| Compaction 2h→6h at 50k/s | < 60 s | not yet measured |

Codec and parser micro-benchmarks above are the first recorded numbers; end-to-end load
measurements remain to be recorded against a deployed instance.
