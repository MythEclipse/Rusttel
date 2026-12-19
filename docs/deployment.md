# Deployment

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
