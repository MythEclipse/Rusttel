# API reference

Tenant selection: `X-Scope-OrgID: <tenant>` header, or `Authorization: Bearer rt_...` for an
API token (resolves to its project slug). Default tenant is `default`.

## OTLP ingest

| Method | Path | Notes |
|---|---|---|
| POST | `/v1/metrics` | OTLP protobuf or JSON (`Content-Type: application/json`) |
| POST | `/v1/logs` | OTLP protobuf or JSON |
| POST | `/v1/traces` | OTLP protobuf or JSON; also records RED span metrics |
| gRPC | `:4317` | OTLP MetricsService/LogsService/TraceService when `OTLP_GRPC_ADDR` is set |

## Prometheus API

| Method | Path | Notes |
|---|---|---|
| GET/POST | `/api/v1/query` | `query`, `time` |
| GET/POST | `/api/v1/query_range` | `query`, `start`, `end`, `step` |
| GET | `/api/v1/series` | `match[]`, `start`, `end` |
| GET | `/api/v1/labels` | label names |
| GET | `/api/v1/label/{name}/values` | label values |
| POST | `/api/v1/write` | Prometheus remote-write (snappy protobuf) |
| POST | `/api/v1/exposition` | Prometheus text exposition body |
| GET | `/api/v1/status/buildinfo` | build info |
| POST | `/api/v1/scrape/run` | run configured scrape jobs once |

## Loki API

| Method | Path | Notes |
|---|---|---|
| POST | `/loki/api/v1/push` | JSON push (`streams[{stream, values}]`) |
| GET | `/loki/api/v1/query` | instant LogQL query |
| GET | `/loki/api/v1/query_range` | range LogQL query; metric queries (`rate(...)`, `sum by (...) (count_over_time(...))`) return a matrix |
| GET | `/loki/api/v1/labels`, `/loki/api/v1/label/{name}/values` | label discovery |
| GET | `/loki/api/v1/format_query` | format a LogQL query |

## Tempo API

| Method | Path | Notes |
|---|---|---|
| GET | `/api/search` | `q` (TraceQL subset), `start`, `end`, `limit` |
| GET | `/api/traces/{id}`, `/api/v2/traces/{id}` | OTLP JSON batches |
| GET | `/api/service-graph` | `start`, `end`; nodes + edges (count, errorCount, avgDurationMs) |
| GET | `/api/echo` | readiness echo |

## Management API

| Method | Path | Notes |
|---|---|---|
| GET/POST | `/api/projects` | list/create projects (tenants) |
| GET/PUT/DELETE | `/api/projects/{id}` | show/update/delete |
| GET | `/api/project` | current project |
| GET/POST | `/api/tokens` | list/issue tokens (`rt_...`, shown once) |
| DELETE | `/api/tokens/{id}` | revoke |
| GET/POST | `/api/dashboards` | list/create dashboards (`uid,title,panels,variables,folder,tags`) |
| GET/PUT/DELETE | `/api/dashboards/{uid}` | show/update (increments `version`)/delete |
| GET/POST | `/api/alert-rules` | list/create rules (`kind: alert\|record`, `for_seconds`, `keep_firing_for_seconds`, `record`, `group_name`) |
| GET/PUT/DELETE | `/api/alert-rules/{id}` | show/update/delete |
| POST | `/api/alert-rules/evaluate` | evaluate rules now |
| GET | `/api/alerts` | active alerts (state `pending`, `active`, `suppressed`) |
| GET/POST | `/api/v2/silences` | list/create silences |
| DELETE | `/api/v2/silences/{id}` | delete silence |
| GET | `/metrics` | Rusttel self metrics (Prometheus exposition) |

## UI routes (Inertia)

`/`, `/explore/metrics`, `/explore/logs`, `/explore/traces`, `/alerts`, `/dashboards`,
`/dashboards/{uid}`, `/settings`, `/up` (health).
