# Upgrade notes

## Framework upgrades

Rusttel is built on Laravel for Rust. To upgrade the framework:

1. Read the bundled upgrade guide for the target release (`.agents/skills/upgrading-laravel-rust`
   or the `laravel-rust` docs) and apply applicable changes.
2. `cargo update -p laravel-rust` (and the `laravel-rust-*` crates) to the new version.
3. `cargo check --all-targets` and run `cargo test`.
4. Run `cargo run -- migrate --force`.

## Database migrations

Migrations are forward-only under `database/migrations/`:

- `0001_01_01_000004_create_telemetry_tables` — projects, api_tokens, dashboards,
  alert_rules, retention_policies, silences, telemetry_blocks.
- `0001_01_01_000005_alerting_extensions` — `keep_firing_for_seconds`, `kind`, `record`,
  `group_name` on `alert_rules`.
- `0001_01_01_000006_dashboard_variables` — `variables`, `folder`, `version`, `tags` on
  `dashboards`.

New columns are nullable or defaulted so older rows stay valid.

## Storage format compatibility

- Metric block format `RCH1` (XOR chunks) and `CHUNK_ENCODING_XOR` are stable; new encodings
  must be additive and selected via the block meta encoding field.
- Log chunk objects are zstd; trace blocks are JSON. S3 keys are immutable per block id; the
  `telemetry_blocks` catalog can be rebuilt from local directories and S3 listings.

## Configuration changes

- New env variables are listed in `docs/configuration.md` and `.env.example`; defaults keep
  the previous behavior (`TELEMETRY_STORAGE=local`, `UPLOAD_POLICY=on_close`,
  `INGEST_ACK=in_memory`).
