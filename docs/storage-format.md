# Storage format

## Local layout

```
storage/app/telemetry/            # TELEMETRY_DIR
└── tenants/<tenant>/
    ├── metrics/
    │   ├── wal/                  # append-only WAL segments (disabled in s3-only mode)
    │   └── blocks/<ulid>/        # meta.json, chunks/*.bin, index.bin
    ├── logs/
    │   └── chunks/<id>.zst       # zstd-compressed log chunks + meta.json
    └── traces/
        └── blocks/<ulid>.json    # trace blocks (spans grouped by trace)
```

### Metrics block

- `meta.json`: ULID, tenant, min/max time, series/sample counts, checksum.
- `chunks/*.bin`: Gorilla XOR chunk encoding (`RCH1` magic) — 16-byte header, delta
  timestamp encoding, XOR float encoding.
- `index.bin`: series labels + postings (label → series ids) for matcher pruning.

Head is in memory (per tenant). Flush writes a block (and rotates WAL). Compaction merges
adjacent blocks. Retention drops blocks whose max time is older than the cutoff.

### Logs chunk

Each flush writes a zstd-compressed chunk containing log entries (timestamp ns, line,
attributes, labels). Queries scan head + chunks in time range.

### Traces block

Each flush writes a JSON block of spans with min/max start timestamps; search and
trace-by-ID scan blocks overlapping the requested range.

## S3 object layout

```
<tenant>/metrics/<ulid>/{meta.json,index.bin,chunks/<n>.bin}
<tenant>/logs/<chunk_id>.zst
<tenant>/traces/<ulid>.json
backups/<name>/...               # telemetry:backup --s3
```

Keys are normalized (no leading `/`, no `..`). The `telemetry_blocks` PostgreSQL table records
block location (`local`, `s3`, `both`), state, checksum and S3 key.

## Tiering lifecycle

1. Flush closes a block/chunk locally.
2. `on_close` policy uploads it to S3 immediately (retaining the local copy during the hot
   window). `after_hot_window` uploads only once the block is older than `HOT_RETENTION`.
3. Once `max_time < now - HOT_RETENTION`, the local copy is evicted (only after confirming
   the S3 object exists).
4. Queries covering evicted ranges call `prefetch_*`, which downloads the object into
   `storage/cache/blocks` and reloads local indexes.
5. `COLD_RETENTION` deletes old S3 objects.

In `s3-only` mode there is no WAL and no local block directory: each flush writes an immutable
segment object straight to S3. With `INGEST_ACK=after_flush`, writes wait for the upload.
