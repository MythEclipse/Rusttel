# Operations runbook

## Health

- `GET /up` — liveness.
- `GET /metrics` — self metrics: `rusttel_up`, `rusttel_tenants`,
  `rusttel_tsdb_head_series{tenant}`, `rusttel_tsdb_head_samples{tenant}`,
  `rusttel_tsdb_local_blocks{tenant}`, `rusttel_log_chunks{tenant}`,
  `rusttel_trace_blocks{tenant}`, plus ingest/query counters.

## Scheduled work

`schedule:work` runs:

| Task | Interval |
|---|---|
| `flush_tick` (metrics/logs/traces heads → blocks) | 5s |
| `scrape_tick` (Prometheus scrape jobs) | 5s |
| `tier_tick` (upload to S3, evict hot, apply cold retention) | 5m |
| `compact_tick` | hourly |
| `retain_tick` | hourly |
| `alerts_tick` (evaluate rules, record rules, webhooks) | 30s |

Each is also available as an explicit command (`telemetry:flush`, `telemetry:tier`,
`telemetry:compact`, `telemetry:retain`, `alerts:evaluate`, `scrape:run`).

## Storage modes

Set `TELEMETRY_STORAGE`:

- `local` — disk only.
- `tiered` — recommended: hot local for `HOT_RETENTION` (default 7d), S3 for cold; upload
  policy `on_close` keeps an S3 safety copy of every closed block immediately.
- `s3` — S3 durable copy, local only as cache.
- `s3-only` — S3 is the only store; `INGEST_ACK=after_flush` for durable writes.

Verify S3 connectivity:

```shell
cargo run -- telemetry:status
cargo run -- telemetry:tier
```

## Backup and restore

`telemetry:backup --to=/backups/rusttel-2026-12-19 [--s3]` copies the local telemetry tree
with a `manifest.json` containing per-file SHA-256 checksums. With `--s3` the backup is also
uploaded under `backups/<name>/`.

`telemetry:restore /backups/rusttel-2026-12-19` verifies every checksum before copying into
`TELEMETRY_DIR` (use `--verify-only` to only check). Stop the scheduler during restore or
restore into a fresh directory.

Cold data in S3 is not part of the local backup; replicate the bucket with your S3 provider's
tooling if needed.

## Alerts

Rules live in PostgreSQL (`alert_rules`) and are managed via `/api/alert-rules` or the UI.
`kind=alert` rules evaluate `expr` over `[for_seconds]` with pending → firing → resolved state;
`kind=record` rules write the expression result back into the TSDB as a new series (`record`).

Notifications are sent to `ALERT_WEBHOOK_URL` and every URL in `ALERT_WEBHOOK_URLS`
(Alertmanager-compatible JSON payload). Silences (`/api/v2/silences`) suppress matching
alerts (matchers `key=value` / `key!=value`, `startsAt`, `endsAt`).

## Scraping and SSRF

`config/scrape.yaml` defines jobs. The scraper refuses loopback, private, link-local and
metadata addresses unless `SCRAPE_ALLOW_PRIVATE=true`.

Production jobs scrape Rusttel itself (`https://otel.asepharyana.my.id/metrics`), GitFerrum
(`https://git.imrnes.team/metrics`) and TeleUploader (`https://upload.asepharyana.my.id/metrics`). Loopback
targets require `SCRAPE_ALLOW_PRIVATE=true`; the GitFerrum and TeleUploader metrics are
labelled `job=gitferrum` and `job=teleuploader`.

## Rate limiting

`INGEST_RATE_LIMIT_RPS` enforces a per-tenant per-second request budget across all ingest
endpoints (OTLP, Prometheus remote-write/exposition, Loki push); excess returns 429.

## Troubleshooting

- Blocks not appearing in S3: check `telemetry:status`, `AWS_*` env, path-style setting for
  MinIO/TeleUploader, and that `telemetry:tier` or the scheduler is running.
- Cold query slow: first query prefetches from S3 into `storage/cache/blocks`; subsequent
  queries hit the local cache.
- OTLP gRPC not listening: `OTLP_GRPC_ADDR` must be set before starting the web process.
- Frontend assets missing: run `npm run build`.
