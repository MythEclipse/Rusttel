# Deployment

## Production: orangevps (`https://otel.asepharyana.my.id`)

Pushes to `main` run `.github/workflows/deploy.yml`:

1. **rust** — `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`
   against a PostgreSQL 18 service.
2. **frontend** — `npm ci`, `npm run types:check`, `npm run check`, `npm run build`.
3. **build** — builds `target/release/rusttel`, builds the dashboard, packs the payload
   (`rusttel`, `public/`, `resources/views/`, `config/`, `database/`, `deploy/systemd/`)
   into `rusttel-release` artifact with a sha256 digest.
4. **deploy** — ships `deploy/deploy.sh` and a short-lived `GITHUB_TOKEN` to orangevps over
   SSH; the host pulls the artifact of that run from the GitHub API, verifies the digest,
   installs `/opt/rusttel/releases/<sha>`, symlinks `current`, runs `migrate --force` with the
   new binary, restarts `rusttel.service` and `rusttel-scheduler.service`, checks
   `http://127.0.0.1:8000/up` (rolling back on failure), prunes old releases, and the runner
   verifies `https://otel.asepharyana.my.id/up` returns 200.

Repository configuration:

- secrets: `SSH_PRIVATE_KEY` (deploy key for `code@orangevps`), `VPS_HOST` (`45.127.35.244`),
  `VPS_USER` (`code`)
- variable: `DEPLOY_URL` (`https://otel.asepharyana.my.id`)

Host layout on orangevps:

- `/opt/rusttel/releases/<sha>` and `/opt/rusttel/current` symlink
- `/var/lib/rusttel/storage` — persistent storage (telemetry hot blocks, S3 block cache,
  backups); the release `storage` path is a symlink to it
- runtime environment: Bitwarden Secrets Manager project `orangevps`, keys prefixed
  `rusttel_` (mapped by `/usr/local/bin/bws-exec rusttel ...`); includes `APP_KEY`,
  `DATABASE_URL`, `AWS_*` S3 credentials, `TELEMETRY_STORAGE=tiered`, retention, etc.
- units: `rusttel.service` (`serve`, `127.0.0.1:8000`) and `rusttel-scheduler.service`
  (`schedule:work`)
- Caddy block in `MythEclipse/infra` (`infra/caddy/Caddyfile.prod`) proxies
  `otel.asepharyana.my.id` to `127.0.0.1:8000`; `OTLP_GRPC_ADDR` is left unset because the
  host's existing `otel.service` collector already owns `127.0.0.1:4317/4318` — Rusttel
  exposes OTLP/HTTP on the public domain (`/v1/metrics`, `/v1/logs`, `/v1/traces`).

Dashboard Google login is configured through BWS keys `rusttel_google_client_id`,
`rusttel_google_client_secret`, and `rusttel_google_allowed_emails` (see
`docs/configuration.md`); until those are set, the dashboard stays open.

## Single node (systemd)

Build the binary and frontend assets:

```shell
cargo build --release
npm ci && npm run build
```

`/etc/systemd/system/rusttel.service`:

```ini
[Unit]
Description=Rusttel
After=network.target postgresql.service

[Service]
User=rusttel
WorkingDirectory=/opt/rusttel
EnvironmentFile=/opt/rusttel/.env
ExecStart=/opt/rusttel/rusttel serve
ExecStartPost=/opt/rusttel/rusttel schedule:work
Restart=always
RestartSec=3

[Install]
WantedBy=multi-user.target
```

Run the scheduler as its own unit (`rusttel-scheduler.service`) with
`ExecStart=/opt/rusttel/rusttel schedule:work`, and run `rusttel migrate --force` once per
deploy before restarting the web service. Optional OTLP/gRPC: set `OTLP_GRPC_ADDR=0.0.0.0:4317`
in `.env`. For a separate collector host run
`rusttel collector:run --config=config/collector.yaml`.

## Docker / docker-compose

```shell
docker compose up -d --build
```

`docker-compose.yml` starts PostgreSQL 17 and Rusttel (built from `Dockerfile`). Mount a volume
for `/app/storage` so hot blocks and backups survive restarts. Provide S3 credentials via
environment or an `.env` file next to the compose file.

## CI

`.github/workflows/ci.yml` runs:

- `cargo fmt --check`
- `cargo clippy --all-targets -- -D warnings`
- `cargo test` (PostgreSQL service; S3 tests require `AWS_*` env and are skipped/fail without
  credentials — set them as repository secrets if running against MinIO)
- `npm run types:check`, `npm run check`, `npm run build`

## Upgrades

1. `git pull` / checkout new tag.
2. `cargo build --release && npm ci && npm run build`.
3. `rusttel migrate --force`.
4. Restart web + scheduler units; restart queue workers and collector if running.
