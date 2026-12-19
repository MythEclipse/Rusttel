# Rusttel

Self-hosted observability platform for **metrics, logs and traces**, built as a single
[Laravel for Rust](https://laravel.com/rust) crate (HTTP API + Inertia/React UI + background
scheduler + collector) with native OpenTelemetry ingest.

- **Metrics**: custom Prometheus-style TSDB (head, WAL, XOR chunks, postings index, blocks,
  compaction, retention) with a PromQL engine and the Prometheus HTTP API.
- **Logs**: custom chunked log store with LogQL (line filters, parsers, metric queries) and the
  Loki push/query API.
- **Traces**: trace store with TraceQL subset, trace-by-ID, search, RED span metrics and a
  service graph.
- **Alerting**: alert rules (pending/firing/resolved, `for`, `keep_firing_for`), recording
  rules, silences and webhook notifications.
- **Dashboards**: dashboards with panels, variables, transformations, import/export and
  file provisioning.
- **Storage tiers**: `local`, `s3`, `s3-only` and `tiered` (hot local window, cold blocks in any
  S3-compatible bucket such as MinIO/TeleUploader).
- **Collector**: standalone OTLP/Prometheus receiver pipeline with processors and exporters.
- **Operations**: scheduler (flush/scrape/tier/compact/retain/alerts), backups/restore,
  rate limits, SSRF guard, self metrics at `/metrics`.

## Quick start

```shell
# Starter was generated with: laravel new rusttel-starter --rust
cp .env.example .env          # set APP_KEY, DATABASE_URL, AWS_* (S3)
cargo run -- migrate --force  # PostgreSQL metadata schema
npm install && npm run build  # frontend assets
cargo run                     # serve HTTP on :8000
```

In another terminal run the scheduler (flush every 5s, scrape, tier, compact, retain, alerts):

```shell
cargo run -- schedule:work
```

Send telemetry:

```shell
curl -X POST http://127.0.0.1:8000/v1/metrics -H 'Content-Type: application/json' -d @otlp-metrics.json
curl -X POST http://127.0.0.1:8000/api/v1/exposition -H 'X-Scope-OrgID: default' --data-binary @metrics.txt
```

Open <http://127.0.0.1:8000> for the UI (Overview, Metrics, Logs, Traces, Alerts, Dashboards,
Settings).

## Authentication

Dashboard pages use Google OAuth when `GOOGLE_CLIENT_ID` and `GOOGLE_CLIENT_SECRET` are set,
and only accounts listed in `GOOGLE_ALLOWED_EMAILS` may sign in:

```ini
GOOGLE_CLIENT_ID=<client-id>
GOOGLE_CLIENT_SECRET=<client-secret>
GOOGLE_ALLOWED_EMAILS=alice@example.com,bob@example.com
```

Register `${APP_URL}/auth/google/callback` as an authorized redirect URI in Google Cloud Console.
`GOOGLE_ALLOWED_EMAILS` also accepts `*@domain` entries. Leave the client ID/secret empty to keep
the dashboard open for local development. See `docs/configuration.md` for details.

## S3 credentials

S3 access is configured from `~/teleuploader-s3-credentials.txt` into `.env`:

| credentials file | `.env` |
|---|---|
| `S3_ENDPOINT` | `AWS_ENDPOINT` |
| `S3_REGION` | `AWS_DEFAULT_REGION` |
| `S3_ACCESS_KEY` | `AWS_ACCESS_KEY_ID` |
| `S3_SECRET_KEY` | `AWS_SECRET_ACCESS_KEY` |
| `S3_FORCE_PATH_STYLE` | `AWS_USE_PATH_STYLE_ENDPOINT` |

Bucket: `AWS_BUCKET=rusttel`. The credentials file is never read at runtime; only `.env` is.

## Commands

| Command | Purpose |
|---|---|
| `telemetry:flush` | Flush heads/chunks to local blocks |
| `telemetry:compact` | Compact adjacent metric blocks |
| `telemetry:tier` | Upload closed blocks/chunks to S3 and evict expired hot copies |
| `telemetry:retain` | Apply hot and cold retention |
| `telemetry:status` | Print per-tenant storage statistics |
| `telemetry:backup --to=<dir> [--s3]` | Checksummed backup of local telemetry storage |
| `telemetry:restore <dir> [--verify-only]` | Verify and restore a backup |
| `alerts:evaluate` | Evaluate alert/recording rules and send webhooks |
| `scrape:run` | Scrape configured Prometheus targets once |
| `collector:run --config=config/collector.yaml` | Run standalone collector pipeline |
| `collector:validate` | Validate collector YAML |
| `dashboards:provision --dir=config/dashboards --project=default` | Provision dashboards from JSON files |

## Documentation

- [docs/configuration.md](docs/configuration.md) — environment reference
- [docs/api.md](docs/api.md) — HTTP API reference
- [docs/storage-format.md](docs/storage-format.md) — on-disk and S3 object layout
- [docs/deployment.md](docs/deployment.md) — single-node, Docker, systemd
- [docs/operations.md](docs/operations.md) — runbook, backup/restore, alerts, tiering
- [docs/compatibility.md](docs/compatibility.md) — Prometheus/Loki/Tempo/Grafana/OTLP coverage
- [docs/upgrade.md](docs/upgrade.md) — upgrade notes
- [docs/performance.md](docs/performance.md) — measured benchmarks and load-test guidance
- `fuzz/` — cargo-fuzz targets for chunk decoding and query parsers (`cargo +nightly fuzz run promql_parse`)
- [PLAN.md](PLAN.md) — research and design plan
