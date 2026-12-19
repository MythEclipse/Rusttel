# Configuration reference

Rusttel reads `.env` plus environment variables. Every variable below can be set either way.

## Application

| Variable | Default | Notes |
|---|---|---|
| `APP_NAME` | `Rusttel` | |
| `APP_ENV` | `local` | |
| `APP_KEY` | — | required; also seeds the `crypto` secret-encryption helper |
| `APP_URL` | `http://localhost:8000` | |
| `DATABASE_URL` | `postgres://postgres@127.0.0.1:5432/rusttel` | PostgreSQL metadata (projects, tokens, dashboards, rules, silences, block catalog) |
| `REDIS_URL` | `redis://127.0.0.1:6379` | optional queue/cache |

## Authentication

Dashboard pages (`/`, `/explore/*`, `/alerts`, `/dashboards*`, `/settings`, `/welcome`) require a
Google session whenever `GOOGLE_CLIENT_ID` and `GOOGLE_CLIENT_SECRET` are set. When they are
empty, the dashboard stays open (useful for local development and tests).

| Variable | Default | Notes |
|---|---|---|
| `GOOGLE_CLIENT_ID` | unset | Google OAuth Web client ID |
| `GOOGLE_CLIENT_SECRET` | unset | Google OAuth Web client secret |
| `GOOGLE_REDIRECT_URI` | `/auth/google/callback` | override if the redirect URI registered with Google differs; relative paths resolve against `APP_URL` |
| `GOOGLE_ALLOWED_EMAILS` | unset | comma-separated allowlist of verified Google email addresses; `*@domain` allows a whole domain. Empty or unset denies every account |

Google Cloud Console setup: create an **OAuth client ID** of type **Web application**, add
`${APP_URL}/auth/google/callback` (for example `http://localhost:8000/auth/google/callback` or
`https://rusttel.example.com/auth/google/callback`) under **Authorized redirect URIs**, then set
the client ID/secret and `GOOGLE_ALLOWED_EMAILS` in `.env`. Users are created on first successful
sign-in in the `users` table; accounts not listed in `GOOGLE_ALLOWED_EMAILS` are rejected and never
created. Telemetry ingest/query APIs and the token/X-Scope-OrgID management API are unaffected by
dashboard login.

## Telemetry storage

| Variable | Default | Notes |
|---|---|---|
| `TELEMETRY_STORAGE` | `local` | `local`, `s3`, `s3-only`, `tiered` |
| `TELEMETRY_DIR` | `storage/app/telemetry` | local root: `tenants/<tenant>/{metrics,logs,traces}` |
| `HOT_RETENTION` | `7d` | hot window kept on local disk in tiered mode |
| `UPLOAD_POLICY` | `on_close` | `on_close` (upload closed blocks immediately) or `after_hot_window` |
| `RETENTION` | `30d` | hot/local retention |
| `COLD_RETENTION` | `90d` | cold retention applied to S3 objects |
| `INGEST_ACK` | `in_memory` | `in_memory` (ack before flush) or `after_flush` (durable ack) |

### S3 / S3-compatible object storage

| Variable | Notes |
|---|---|
| `AWS_ENDPOINT` | custom endpoint (MinIO, TeleUploader); empty = AWS |
| `AWS_DEFAULT_REGION` | e.g. `us-east-1` |
| `AWS_ACCESS_KEY_ID` / `AWS_SECRET_ACCESS_KEY` | credentials from `~/teleuploader-s3-credentials.txt` |
| `AWS_BUCKET` | bucket name (`rusttel`) |
| `AWS_USE_PATH_STYLE_ENDPOINT` | `true` for MinIO/TeleUploader |

Storage modes:

- `local`: everything on disk; S3 unused.
- `s3`: blocks uploaded to S3 on close; local copies evicted after the hot window.
- `s3-only`: S3 is the only durable copy. WAL is disabled, head is in memory, each flush
  produces immutable segment objects. `INGEST_ACK=after_flush` waits for the S3 upload before
  acknowledging.
- `tiered` (recommended): hot blocks stay local for `HOT_RETENTION` (7d) and are uploaded to
  S3 on close; queries transparently prefetch cold blocks back from S3; blocks older than the
  hot window are evicted locally.

## Ingest and scraping

| Variable | Default | Notes |
|---|---|---|
| `OTLP_GRPC_ADDR` | unset | set e.g. `0.0.0.0:4317` to start the OTLP/gRPC collector in the web process |
| `SCRAPE_CONFIG` | `config/scrape.yaml` | Prometheus-compatible scrape jobs |
| `SCRAPE_ALLOW_PRIVATE` | `false` | allow scraping loopback/private/link-local addresses |
| `INGEST_RATE_LIMIT_RPS` | `0` | per-tenant fixed 1-second window limit; 0 disables |
| `ALERT_WEBHOOK_URL` | unset | single Alertmanager-style webhook receiver |
| `ALERT_WEBHOOK_URLS` | unset | comma-separated additional receivers |
| `COLLECTOR_CONFIG` | `config/collector.yaml` | standalone collector pipeline |

## Collector YAML (`config/collector.yaml`)

Top-level sections: `receivers`, `processors`, `exporters`, `service.pipelines`.

- Receivers: `otlp` (`protocols.grpc.endpoint`, `protocols.http.endpoint`), `prometheus`
  (`scrape_interval`, `targets[{job,url,labels}]`).
- Processors: `memory_limiter{limit_mib}`, `batch{timeout,send_batch_size}`,
  `attributes{actions[{key,value,action}]}` (`insert|update|upsert|delete`),
  `resource{attributes}`, `filter{metrics_exclude,logs_exclude,traces_exclude}` (regex),
  `probabilistic_sampler{sampling_percentage}`, `tail_sampling{max_traces,error_always}`,
  `transform{statements[{set|delete,value}]}` (`attributes.<key>` / `resource.<key>`).
- Exporters: `debug`, `rusttel{tenant}`, `otlphttp{endpoint,headers}`,
  `prometheusremotewrite{endpoint,tenant}`.
- `service.pipelines.{metrics,logs,traces}` lists receivers, processors and exporters in order.
