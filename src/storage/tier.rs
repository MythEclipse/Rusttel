use std::collections::HashSet;
use std::fs;
use std::sync::{LazyLock, Mutex};

use serde::{Deserialize, Serialize};

use super::ObjectStore;

/// Blocks already confirmed present in S3 during this process lifetime, keyed by
/// `tenant/ulid`. Avoids an S3 HEAD on every flush tick for blocks uploaded earlier.
static UPLOADED: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(|| Mutex::new(HashSet::new()));

fn uploaded_key(tenant: &str, ulid: &str) -> String {
    format!("{tenant}/{ulid}")
}

fn known_uploaded(tenant: &str, ulid: &str) -> bool {
    UPLOADED
        .lock()
        .map(|set| set.contains(&uploaded_key(tenant, ulid)))
        .unwrap_or(false)
}

fn remember_uploaded(tenant: &str, ulid: &str) {
    if let Ok(mut set) = UPLOADED.lock() {
        set.insert(uploaded_key(tenant, ulid));
    }
}
use crate::tsdb::Tsdb;
use crate::tsdb::block::BlockMeta;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UploadPolicy {
    /// Upload every completed block as soon as it is cut; keep the local copy
    /// until it leaves the hot window.
    OnClose,
    /// Upload only blocks older than the hot window, then evict them.
    AfterHotWindow,
}

impl UploadPolicy {
    pub fn parse(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "after_hot_window" => UploadPolicy::AfterHotWindow,
            _ => UploadPolicy::OnClose,
        }
    }
}

#[derive(Clone, Debug)]
pub struct TierConfig {
    pub hot_retention_ms: i64,
    pub cold_retention_ms: i64,
    pub upload_policy: UploadPolicy,
}

impl TierConfig {
    pub fn from_env() -> Self {
        let hot = std::env::var("HOT_RETENTION").unwrap_or_else(|_| "7d".to_string());
        let cold = std::env::var("COLD_RETENTION").unwrap_or_else(|_| "90d".to_string());
        let policy = std::env::var("UPLOAD_POLICY").unwrap_or_else(|_| "on_close".to_string());
        Self {
            hot_retention_ms: parse_duration_ms(&hot).unwrap_or(7 * 86_400_000),
            cold_retention_ms: parse_duration_ms(&cold).unwrap_or(90 * 86_400_000),
            upload_policy: UploadPolicy::parse(&policy),
        }
    }
}

pub fn parse_duration_ms(text: &str) -> Option<i64> {
    let mut total = 0i64;
    let mut number = String::new();
    let mut unit = String::new();
    for ch in text.trim().chars() {
        if ch.is_ascii_digit() {
            if !unit.is_empty() {
                total += unit_part(&number, &unit)?;
                number.clear();
                unit.clear();
            }
            number.push(ch);
        } else if ch.is_ascii_alphabetic() {
            unit.push(ch);
        } else {
            return None;
        }
    }
    if number.is_empty() || unit.is_empty() {
        return None;
    }
    total += unit_part(&number, &unit)?;
    Some(total)
}

fn unit_part(number: &str, unit: &str) -> Option<i64> {
    let value: i64 = number.parse().ok()?;
    let multiplier = match unit {
        "ms" => 1,
        "s" => 1_000,
        "m" => 60_000,
        "h" => 3_600_000,
        "d" => 86_400_000,
        "w" => 604_800_000,
        "y" => 31_536_000_000,
        _ => return None,
    };
    value.checked_mul(multiplier)
}

pub fn block_prefix(tenant: &str) -> String {
    format!("tenants/{tenant}/metrics/blocks")
}

pub fn block_key(tenant: &str, ulid: &str, file: &str) -> String {
    format!("{}/{ulid}/{file}", block_prefix(tenant))
}

async fn upload_block(tsdb: &Tsdb, store: &dyn ObjectStore, tenant: &str, meta: &BlockMeta) -> Result<(), String> {
    let dir = tsdb.block_dir(&meta.ulid);
    let index_bytes = fs::read(dir.join("index")).map_err(|error| error.to_string())?;
    store
        .put(&block_key(tenant, &meta.ulid, "index"), index_bytes)
        .await
        .map_err(|error| error.to_string())?;
    let chunks_bytes = fs::read(dir.join("chunks").join("000001")).map_err(|error| error.to_string())?;
    store
        .put(&block_key(tenant, &meta.ulid, "chunks/000001"), chunks_bytes)
        .await
        .map_err(|error| error.to_string())?;
    // Write meta.json last so it acts as the commit marker for completed uploads.
    let meta_bytes = fs::read(dir.join("meta.json")).map_err(|error| error.to_string())?;
    store
        .put(&block_key(tenant, &meta.ulid, "meta.json"), meta_bytes)
        .await
        .map_err(|error| error.to_string())?;
    Ok(())
}

/// Upload local blocks according to the configured policy. Returns the number
/// of blocks uploaded.
pub async fn upload_blocks(
    tsdb: &Tsdb,
    store: &dyn ObjectStore,
    tenant: &str,
    config: &TierConfig,
    now_ms: i64,
) -> Result<usize, String> {
    let mut uploaded = 0usize;
    let cutoff = now_ms - config.hot_retention_ms;
    for meta in tsdb.local_blocks_meta() {
        let older_than_hot = meta.max_time < cutoff;
        let should_upload = match config.upload_policy {
            UploadPolicy::OnClose => true,
            UploadPolicy::AfterHotWindow => older_than_hot,
        };
        if !should_upload {
            continue;
        }
        if known_uploaded(tenant, &meta.ulid) {
            continue;
        }
        let key = block_key(tenant, &meta.ulid, "meta.json");
        if store.exists(&key).await.map_err(|error| error.to_string())? {
            remember_uploaded(tenant, &meta.ulid);
            continue;
        }
        upload_block(tsdb, store, tenant, &meta).await?;
        remember_uploaded(tenant, &meta.ulid);
        uploaded += 1;
    }
    Ok(uploaded)
}

/// Evict local blocks older than the hot window once their S3 copy is verified.
/// Returns the number of blocks evicted.
pub async fn evict_hot_blocks(
    tsdb: &Tsdb,
    store: &dyn ObjectStore,
    tenant: &str,
    config: &TierConfig,
    now_ms: i64,
) -> Result<usize, String> {
    let cutoff = now_ms - config.hot_retention_ms;
    let mut evicted = 0usize;
    for meta in tsdb.local_blocks_meta() {
        if meta.max_time >= cutoff {
            continue;
        }
        let key = block_key(tenant, &meta.ulid, "meta.json");
        let uploaded = store.exists(&key).await.map_err(|error| error.to_string())?;
        if !uploaded {
            continue;
        }
        if tsdb.remove_local_block(&meta.ulid)? {
            evicted += 1;
        }
    }
    Ok(evicted)
}

/// Download cold blocks overlapping the query range into the local cache and
/// reload the TSDB block list. Returns the number of blocks fetched.
pub async fn prefetch_range(
    tsdb: &Tsdb,
    store: &dyn ObjectStore,
    tenant: &str,
    start_ms: i64,
    end_ms: i64,
) -> Result<usize, String> {
    let prefix = format!("{}/", block_prefix(tenant));
    let keys = store.list(&prefix).await.map_err(|error| error.to_string())?;
    let mut fetched = 0usize;
    let mut seen: Vec<String> = Vec::new();
    for key in keys {
        if !key.ends_with("/meta.json") {
            continue;
        }
        let Some(ulid) = key
            .trim_start_matches(&prefix)
            .split('/')
            .next()
            .map(|value| value.to_string())
        else {
            continue;
        };
        if seen.contains(&ulid) {
            continue;
        }
        seen.push(ulid.clone());
        let cache_dir = tsdb.cache_block_dir(&ulid);
        if cache_dir.join("meta.json").exists() || tsdb.block_dir(&ulid).exists() {
            continue;
        }
        let meta_bytes = store.get(&key).await.map_err(|error| error.to_string())?;
        let meta: BlockMeta = serde_json::from_slice(&meta_bytes).map_err(|error| error.to_string())?;
        if meta.max_time < start_ms || meta.min_time > end_ms {
            continue;
        }
        fs::create_dir_all(cache_dir.join("chunks")).map_err(|error| error.to_string())?;
        let index = store
            .get(&block_key(tenant, &ulid, "index"))
            .await
            .map_err(|error| error.to_string())?;
        fs::write(cache_dir.join("index"), index).map_err(|error| error.to_string())?;
        let chunks = store
            .get(&block_key(tenant, &ulid, "chunks/000001"))
            .await
            .map_err(|error| error.to_string())?;
        fs::write(cache_dir.join("chunks").join("000001"), chunks).map_err(|error| error.to_string())?;
        // Write meta.json last so it acts as the commit marker for completed downloads.
        fs::write(cache_dir.join("meta.json"), &meta_bytes).map_err(|error| error.to_string())?;
        fetched += 1;
    }
    if fetched > 0 {
        tsdb.reload_blocks()?;
    }
    Ok(fetched)
}

/// Delete cold blocks beyond the cold retention window from S3.
pub async fn retain_cold(
    store: &dyn ObjectStore,
    tenant: &str,
    cold_retention_ms: i64,
    now_ms: i64,
) -> Result<usize, String> {
    let cutoff = now_ms - cold_retention_ms;
    let prefix = format!("{}/", block_prefix(tenant));
    let keys = store.list(&prefix).await.map_err(|error| error.to_string())?;
    let mut deleted = 0usize;
    let mut removed_blocks: Vec<String> = Vec::new();
    for key in keys {
        if !key.ends_with("/meta.json") {
            continue;
        }
        let Some(ulid) = key
            .trim_start_matches(&prefix)
            .split('/')
            .next()
            .map(|value| value.to_string())
        else {
            continue;
        };
        if removed_blocks.contains(&ulid) {
            continue;
        }
        let meta_bytes = match store.get(&key).await {
            Ok(bytes) => bytes,
            Err(_) => continue,
        };
        let Ok(meta) = serde_json::from_slice::<BlockMeta>(&meta_bytes) else {
            continue;
        };
        if meta.max_time >= cutoff {
            continue;
        }
        for file in ["meta.json", "index", "chunks/000001"] {
            let _ = store.delete(&block_key(tenant, &ulid, file)).await;
        }
        removed_blocks.push(ulid);
        deleted += 1;
    }
    Ok(deleted)
}

// ---------------------------------------------------------------------------
// Logs and traces tiering (same hot/cold policy as metrics blocks)
// ---------------------------------------------------------------------------

pub fn logs_prefix(tenant: &str) -> String {
    format!("tenants/{tenant}/logs/chunks")
}

pub fn logs_key(tenant: &str, id: &str, file: &str) -> String {
    format!("{}/{id}/{file}", logs_prefix(tenant))
}

pub fn traces_prefix(tenant: &str) -> String {
    format!("tenants/{tenant}/traces/blocks")
}

pub fn traces_key(tenant: &str, id: &str, file: &str) -> String {
    format!("{}/{id}/{file}", traces_prefix(tenant))
}

pub async fn upload_logs_chunks(
    logs: &crate::logs::LogsStore,
    store: &dyn ObjectStore,
    tenant: &str,
    config: &TierConfig,
    now_ms: i64,
) -> Result<usize, String> {
    let cutoff_ns = now_ms.saturating_sub(config.hot_retention_ms).saturating_mul(1_000_000);
    let dir = logs.chunk_dir();
    let mut uploaded = 0usize;
    for (id, _min_ts, max_ts) in logs.chunks_meta() {
        let should_upload = match config.upload_policy {
            UploadPolicy::OnClose => true,
            UploadPolicy::AfterHotWindow => max_ts < cutoff_ns,
        };
        if !should_upload {
            continue;
        }
        let meta_key = logs_key(tenant, &id, "meta.json");
        if store.exists(&meta_key).await.map_err(|error| error.to_string())? {
            continue;
        }
        let meta = fs::read(dir.join(format!("{id}.json"))).map_err(|error| error.to_string())?;
        let data = fs::read(dir.join(format!("{id}.zst"))).map_err(|error| error.to_string())?;
        store
            .put(&logs_key(tenant, &id, "data.zst"), data)
            .await
            .map_err(|error| error.to_string())?;
        store.put(&meta_key, meta).await.map_err(|error| error.to_string())?;
        uploaded += 1;
    }
    Ok(uploaded)
}

pub async fn evict_logs_chunks(
    logs: &crate::logs::LogsStore,
    store: &dyn ObjectStore,
    tenant: &str,
    config: &TierConfig,
    now_ms: i64,
) -> Result<usize, String> {
    let cutoff_ns = now_ms.saturating_sub(config.hot_retention_ms).saturating_mul(1_000_000);
    let mut evicted = 0usize;
    for (id, _min_ts, max_ts) in logs.chunks_meta() {
        if max_ts >= cutoff_ns {
            continue;
        }
        if !store
            .exists(&logs_key(tenant, &id, "meta.json"))
            .await
            .map_err(|error| error.to_string())?
        {
            continue;
        }
        if logs.remove_local_chunk(&id)? {
            evicted += 1;
        }
    }
    Ok(evicted)
}

pub async fn prefetch_logs_range(
    logs: &crate::logs::LogsStore,
    store: &dyn ObjectStore,
    tenant: &str,
    start_ns: i64,
    end_ns: i64,
) -> Result<usize, String> {
    let prefix = format!("{}/", logs_prefix(tenant));
    let keys = store.list(&prefix).await.map_err(|error| error.to_string())?;
    let dir = logs.chunk_dir();
    let mut fetched = 0usize;
    for key in keys {
        if !key.ends_with("/meta.json") {
            continue;
        }
        let Some(id) = key.trim_start_matches(&prefix).split('/').next().map(str::to_string) else {
            continue;
        };
        if dir.join(format!("{id}.json")).exists() {
            continue;
        }
        let meta_bytes = store.get(&key).await.map_err(|error| error.to_string())?;
        let Ok(meta) = serde_json::from_slice::<serde_json::Value>(&meta_bytes) else {
            continue;
        };
        let min_ts = meta.get("min_ts_ns").and_then(|v| v.as_i64()).unwrap_or(i64::MIN);
        let max_ts = meta.get("max_ts_ns").and_then(|v| v.as_i64()).unwrap_or(i64::MAX);
        if max_ts < start_ns || min_ts > end_ns {
            continue;
        }
        let data = store
            .get(&logs_key(tenant, &id, "data.zst"))
            .await
            .map_err(|error| error.to_string())?;
        fs::write(dir.join(format!("{id}.zst")), data).map_err(|error| error.to_string())?;
        fs::write(dir.join(format!("{id}.json")), &meta_bytes).map_err(|error| error.to_string())?;
        fetched += 1;
    }
    if fetched > 0 {
        logs.reload_chunks()?;
    }
    Ok(fetched)
}

pub async fn retain_logs_cold(
    store: &dyn ObjectStore,
    tenant: &str,
    cold_retention_ms: i64,
    now_ms: i64,
) -> Result<usize, String> {
    let cutoff_ns = now_ms.saturating_sub(cold_retention_ms).saturating_mul(1_000_000);
    let prefix = format!("{}/", logs_prefix(tenant));
    let keys = store.list(&prefix).await.map_err(|error| error.to_string())?;
    let mut deleted = 0usize;
    for key in keys {
        if !key.ends_with("/meta.json") {
            continue;
        }
        let Some(id) = key.trim_start_matches(&prefix).split('/').next().map(str::to_string) else {
            continue;
        };
        let Ok(meta_bytes) = store.get(&key).await else {
            continue;
        };
        let Ok(meta) = serde_json::from_slice::<serde_json::Value>(&meta_bytes) else {
            continue;
        };
        let max_ts = meta.get("max_ts_ns").and_then(|v| v.as_i64()).unwrap_or(i64::MAX);
        if max_ts >= cutoff_ns {
            continue;
        }
        let _ = store.delete(&logs_key(tenant, &id, "meta.json")).await;
        let _ = store.delete(&logs_key(tenant, &id, "data.zst")).await;
        deleted += 1;
    }
    Ok(deleted)
}

pub async fn upload_trace_blocks(
    traces: &crate::traces::TraceStore,
    store: &dyn ObjectStore,
    tenant: &str,
    config: &TierConfig,
    now_ms: i64,
) -> Result<usize, String> {
    let cutoff_ns = now_ms.saturating_sub(config.hot_retention_ms).saturating_mul(1_000_000);
    let dir = traces.block_dir();
    let mut uploaded = 0usize;
    for (id, _min_start, max_end) in traces.blocks_meta() {
        let should_upload = match config.upload_policy {
            UploadPolicy::OnClose => true,
            UploadPolicy::AfterHotWindow => max_end < cutoff_ns,
        };
        if !should_upload {
            continue;
        }
        let meta_key = traces_key(tenant, &id, "meta.json");
        if store.exists(&meta_key).await.map_err(|error| error.to_string())? {
            continue;
        }
        let meta = fs::read(dir.join(format!("{id}.json"))).map_err(|error| error.to_string())?;
        let data = fs::read(dir.join(format!("{id}.zst"))).map_err(|error| error.to_string())?;
        store
            .put(&traces_key(tenant, &id, "data.zst"), data)
            .await
            .map_err(|error| error.to_string())?;
        store.put(&meta_key, meta).await.map_err(|error| error.to_string())?;
        uploaded += 1;
    }
    Ok(uploaded)
}

pub async fn evict_trace_blocks(
    traces: &crate::traces::TraceStore,
    store: &dyn ObjectStore,
    tenant: &str,
    config: &TierConfig,
    now_ms: i64,
) -> Result<usize, String> {
    let cutoff_ns = now_ms.saturating_sub(config.hot_retention_ms).saturating_mul(1_000_000);
    let mut evicted = 0usize;
    for (id, _min_start, max_end) in traces.blocks_meta() {
        if max_end >= cutoff_ns {
            continue;
        }
        if !store
            .exists(&traces_key(tenant, &id, "meta.json"))
            .await
            .map_err(|error| error.to_string())?
        {
            continue;
        }
        if traces.remove_local_block(&id)? {
            evicted += 1;
        }
    }
    Ok(evicted)
}

pub async fn prefetch_traces_range(
    traces: &crate::traces::TraceStore,
    store: &dyn ObjectStore,
    tenant: &str,
    start_ns: i64,
    end_ns: i64,
) -> Result<usize, String> {
    let prefix = format!("{}/", traces_prefix(tenant));
    let keys = store.list(&prefix).await.map_err(|error| error.to_string())?;
    let dir = traces.block_dir();
    let mut fetched = 0usize;
    for key in keys {
        if !key.ends_with("/meta.json") {
            continue;
        }
        let Some(id) = key.trim_start_matches(&prefix).split('/').next().map(str::to_string) else {
            continue;
        };
        if dir.join(format!("{id}.json")).exists() {
            continue;
        }
        let meta_bytes = store.get(&key).await.map_err(|error| error.to_string())?;
        let Ok(meta) = serde_json::from_slice::<serde_json::Value>(&meta_bytes) else {
            continue;
        };
        let min_start = meta.get("min_start_ns").and_then(|v| v.as_i64()).unwrap_or(i64::MIN);
        let max_end = meta.get("max_end_ns").and_then(|v| v.as_i64()).unwrap_or(i64::MAX);
        if max_end < start_ns || min_start > end_ns {
            continue;
        }
        let data = store
            .get(&traces_key(tenant, &id, "data.zst"))
            .await
            .map_err(|error| error.to_string())?;
        fs::write(dir.join(format!("{id}.zst")), data).map_err(|error| error.to_string())?;
        fs::write(dir.join(format!("{id}.json")), &meta_bytes).map_err(|error| error.to_string())?;
        fetched += 1;
    }
    if fetched > 0 {
        traces.reload_blocks()?;
    }
    Ok(fetched)
}

pub async fn retain_traces_cold(
    store: &dyn ObjectStore,
    tenant: &str,
    cold_retention_ms: i64,
    now_ms: i64,
) -> Result<usize, String> {
    let cutoff_ns = now_ms.saturating_sub(cold_retention_ms).saturating_mul(1_000_000);
    let prefix = format!("{}/", traces_prefix(tenant));
    let keys = store.list(&prefix).await.map_err(|error| error.to_string())?;
    let mut deleted = 0usize;
    for key in keys {
        if !key.ends_with("/meta.json") {
            continue;
        }
        let Some(id) = key.trim_start_matches(&prefix).split('/').next().map(str::to_string) else {
            continue;
        };
        let Ok(meta_bytes) = store.get(&key).await else {
            continue;
        };
        let Ok(meta) = serde_json::from_slice::<serde_json::Value>(&meta_bytes) else {
            continue;
        };
        let max_end = meta.get("max_end_ns").and_then(|v| v.as_i64()).unwrap_or(i64::MAX);
        if max_end >= cutoff_ns {
            continue;
        }
        let _ = store.delete(&traces_key(tenant, &id, "meta.json")).await;
        let _ = store.delete(&traces_key(tenant, &id, "data.zst")).await;
        deleted += 1;
    }
    Ok(deleted)
}
