# Changelog

All notable changes to Rusttel are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).
Versions are assigned when releases are tagged; entries below are grouped under
`Unreleased` until then.

## [Unreleased]

### Added

- Rusttel observability platform on Laravel for Rust: OTLP/HTTP and gRPC ingestion,
  Prometheus remote-write/exposition and query API, Loki-compatible log push/query,
  Tempo-compatible trace search, custom TSDB/log/trace stores, PromQL/LogQL/TraceQL
  queries, alerting and recording rules, silences, dashboards, scraping, collector
  pipeline, and tiered local/S3 storage.
- Google OAuth dashboard login with a `GOOGLE_ALLOWED_EMAILS` account allowlist,
  login page, logout, and Inertia `auth` shared props.
- GitHub Actions deploy workflow targeting orangevps behind
  `https://otel.asepharyana.my.id`, with artifact-pull deployment, migrations,
  systemd web and scheduler units, health checks, and automatic rollback.
- Scrape jobs for GitFerrum (`https://git.imrnes.team/metrics`) and TeleUploader
  (`https://upload.asepharyana.my.id/metrics`) so their Laravel for Rust process metrics appear in
  the default Rusttel tenant.
- Dependabot auto-merge and CodeQL workflows from the ops template.
- Automatic "All stats (auto)" dashboard: `POST /api/dashboards/auto` generates one
  timeseries panel per metric in the tenant, updates idempotently as new metrics arrive,
  and is created automatically from the Dashboards page. The generator groups metrics into
  Overview/GitFerrum/TeleUploader/Rusttel/Scrape sections, converts counters to 5m rates,
  turns histogram buckets into p95 panels, process start times into uptime stats and scalar
  Rusttel gauges into stat panels; the dashboard grid is denser with section headers.

### Changed

- Full frontend restyle around a semantic token system (`ground/panel/line/ink/accent`
  plus chart colours), Instrument Serif display type, Instrument Sans UI and monospace data.
  The shell is now a masthead with numbered horizontal navigation, mobile drawer, tenant
  switcher, theme toggle (dark default, light paper theme) and no sidebar. Every page
  (overview, metrics, logs, traces, alerts, dashboards, settings, login, error, welcome)
  was rebuilt with shared `ui.tsx` primitives, hairline panels, token-driven SVG charts and
  reduced-motion-safe motion.
- Dashboard panels auto-refresh (30s default, configurable: off/15s/30s/1m) and panel
  queries run in parallel instead of sequentially. Timeseries panels fill the first series
  area and highlight on hover; flat series center instead of hugging the baseline.
- S3/tiered integration tests skip when S3 credentials are not configured, and
  workflow YAML is formatted to pass `npm run check`.

### Fixed

- The auto dashboard no longer dumps every metric as a raw timeseries: panels are grouped
  into Overview/GitFerrum/TeleUploader/Rusttel/Scrape with rate, p95, uptime and stat
  queries, and the dashboard grid uses section headers with area-filled charts and hover
  highlighting.
- The login page receives `version` and `storageMode` from the server so its masthead and
  footer no longer render blank values; faint text contrast is raised, display heading
  leading is loosened, the login endpoint list balances into two columns on mobile, and the
  overview stat strip uses a hairline gap grid instead of per-cell borders.
- Queries whose range lies entirely inside the hot retention window skip the S3 block
  listing and prefetch, so recent scraped metrics stay fast even as cold blocks accumulate.
- Query handlers rescan TSDB block directories when they change, so blocks flushed by the
  scheduler (including scraped metrics) are immediately queryable from the web process.
- Dependabot lanes are rendered from the manifests the repo has (root `package.json` and `Cargo.toml`), so lanes without a manifest no longer fail the scheduled Dependabot run; `minimatch` is overridden to 11.0.21 and `vite-plus` 1.11.1 is aligned with `vite-plus-core` 8.4.4001 (`df3a1fd`).
