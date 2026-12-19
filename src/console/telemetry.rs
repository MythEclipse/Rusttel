use std::sync::Arc;

use laravel::console::{Console, command};

use crate::http::handlers::tiering;
use crate::storage::s3::S3Store;
use crate::storage::tier::{self, TierConfig};

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn uses_s3() -> bool {
    matches!(tiering::storage_mode().as_str(), "s3" | "s3-only" | "tiered")
}

/// Flush every tenant's in-memory heads to local blocks/chunks.
pub async fn flush_all() -> Result<(usize, usize, usize), String> {
    let mut blocks = 0usize;
    let mut logs_flushed = 0usize;
    let mut traces_flushed = 0usize;
    for tenant in crate::tsdb::known_tenants() {
        if let Ok(tsdb) = crate::tsdb::for_tenant(&tenant) {
            let flushed = tsdb.flush()?;
            eprintln!(
                "rusttel:flush tenant={tenant} flushed={} head={:?}",
                flushed.is_some(),
                tsdb.head_stats()
            );
            if flushed.is_some() {
                blocks += 1;
            }
            let _ = tiering::after_write(&tenant, &tsdb).await;
        }
        if let Ok(store) = crate::logs::for_tenant(&tenant) {
            logs_flushed += store.flush()?;
            let _ = tiering::after_logs_write(&tenant, &store).await;
        }
        if let Ok(store) = crate::traces::for_tenant(&tenant) {
            traces_flushed += store.flush()?;
            let _ = tiering::after_traces_write(&tenant, &store).await;
        }
    }
    Ok((blocks, logs_flushed, traces_flushed))
}

/// Flush heads/chunks to local blocks/chunks without waiting on S3 uploads.
/// Used during graceful shutdown so stopping stays within the shutdown timeout.
pub async fn flush_local_all() -> Result<(usize, usize, usize), String> {
    let mut blocks = 0usize;
    let mut logs_flushed = 0usize;
    let mut traces_flushed = 0usize;
    for tenant in crate::tsdb::known_tenants() {
        if let Ok(tsdb) = crate::tsdb::for_tenant(&tenant)
            && tsdb.flush()?.is_some()
        {
            blocks += 1;
        }
        if let Ok(store) = crate::logs::for_tenant(&tenant) {
            logs_flushed += store.flush()?;
        }
        if let Ok(store) = crate::traces::for_tenant(&tenant) {
            traces_flushed += store.flush()?;
        }
    }
    Ok((blocks, logs_flushed, traces_flushed))
}

pub async fn compact_all() -> Result<usize, String> {
    let mut compacted = 0usize;
    for tenant in crate::tsdb::known_tenants() {
        let tsdb = crate::tsdb::for_tenant(&tenant)?;
        if tsdb.compact()?.is_some() {
            compacted += 1;
        }
    }
    Ok(compacted)
}

pub async fn tier_sync() -> Result<(usize, usize), String> {
    if !uses_s3() {
        return Ok((0, 0));
    }
    let store = S3Store::new();
    let config = TierConfig::from_env();
    let now = now_ms();
    let mut uploaded = 0usize;
    let mut evicted = 0usize;
    for tenant in crate::tsdb::known_tenants() {
        if let Ok(tsdb) = crate::tsdb::for_tenant(&tenant) {
            uploaded += tier::upload_blocks(&tsdb, &store, &tenant, &config, now).await?;
            evicted += tier::evict_hot_blocks(&tsdb, &store, &tenant, &config, now).await?;
        }
        if let Ok(logs) = crate::logs::for_tenant(&tenant) {
            uploaded += tier::upload_logs_chunks(&logs, &store, &tenant, &config, now).await?;
            evicted += tier::evict_logs_chunks(&logs, &store, &tenant, &config, now).await?;
        }
        if let Ok(traces) = crate::traces::for_tenant(&tenant) {
            uploaded += tier::upload_trace_blocks(&traces, &store, &tenant, &config, now).await?;
            evicted += tier::evict_trace_blocks(&traces, &store, &tenant, &config, now).await?;
        }
    }
    Ok((uploaded, evicted))
}

pub async fn retain_all() -> Result<usize, String> {
    let now = now_ms();
    let config = TierConfig::from_env();
    let retention = std::env::var("RETENTION")
        .ok()
        .and_then(|text| tier::parse_duration_ms(&text))
        .unwrap_or(30 * 86_400_000);
    let local_cutoff_ms = now - retention;
    let mut removed = 0usize;
    for tenant in crate::tsdb::known_tenants() {
        if let Ok(tsdb) = crate::tsdb::for_tenant(&tenant) {
            removed += tsdb.retain(local_cutoff_ms)?;
        }
        if let Ok(logs) = crate::logs::for_tenant(&tenant) {
            removed += logs.retain(local_cutoff_ms * 1_000_000)?;
        }
        if let Ok(traces) = crate::traces::for_tenant(&tenant) {
            removed += traces.retain(local_cutoff_ms * 1_000_000)?;
        }
        if uses_s3() {
            let store = S3Store::new();
            let _ = tier::retain_cold(&store, &tenant, config.cold_retention_ms, now).await;
            let _ = tier::retain_logs_cold(&store, &tenant, config.cold_retention_ms, now).await;
            let _ = tier::retain_traces_cold(&store, &tenant, config.cold_retention_ms, now).await;
        }
    }
    Ok(removed)
}

pub async fn evaluate_alerts() -> Result<usize, String> {
    let projects = crate::models::Project::query()
        .get()
        .await
        .map_err(|error| error.to_string())?;
    let mut evaluated = 0usize;
    for project in &projects {
        evaluated += crate::alerting::evaluate_project(project).await?;
    }
    Ok(evaluated)
}

/// Flush in-memory telemetry to local blocks/chunks.
#[command("telemetry:flush")]
pub async fn telemetry_flush(console: &mut Console) -> laravel::Result<()> {
    let (blocks, logs, traces) = flush_all().await.map_err(laravel::Error::msg)?;
    console.success(format!(
        "flushed {blocks} metric block(s), {logs} log entries, {traces} spans"
    ));
    Ok(())
}

/// Compact adjacent metric blocks per tenant.
#[command("telemetry:compact")]
pub async fn telemetry_compact(console: &mut Console) -> laravel::Result<()> {
    let compacted = compact_all().await.map_err(laravel::Error::msg)?;
    console.success(format!("compacted {compacted} tenant(s)"));
    Ok(())
}

/// Upload closed blocks/chunks to S3 and evict expired hot copies.
#[command("telemetry:tier")]
pub async fn telemetry_tier(console: &mut Console) -> laravel::Result<()> {
    if !uses_s3() {
        console.info("TELEMETRY_STORAGE is not an S3 mode; nothing to tier.");
        return Ok(());
    }
    let (uploaded, evicted) = tier_sync().await.map_err(laravel::Error::msg)?;
    console.success(format!(
        "uploaded {uploaded} object(s), evicted {evicted} local block(s)/chunk(s)"
    ));
    Ok(())
}

/// Apply local and cold retention windows.
#[command("telemetry:retain")]
pub async fn telemetry_retain(console: &mut Console) -> laravel::Result<()> {
    let removed = retain_all().await.map_err(laravel::Error::msg)?;
    console.success(format!("removed {removed} expired local block(s)/chunk(s)"));
    Ok(())
}

/// Evaluate all enabled alert/recording rules and dispatch notifications.
#[command("alerts:evaluate")]
pub async fn alerts_evaluate(console: &mut Console) -> laravel::Result<()> {
    let evaluated = evaluate_alerts().await.map_err(laravel::Error::msg)?;
    console.success(format!("evaluated {evaluated} rule(s)"));
    Ok(())
}

/// Scrape every configured target once.
#[command("scrape:run")]
pub async fn scrape_run(console: &mut Console) -> laravel::Result<()> {
    let report = crate::scrape::scrape_all(true).await.map_err(laravel::Error::msg)?;
    console.line(serde_json::to_string_pretty(&report).unwrap_or_else(|_| "{}".to_string()));
    Ok(())
}

/// Print tenant storage statistics.
#[command("telemetry:status")]
pub async fn telemetry_status(console: &mut Console) -> laravel::Result<()> {
    let tenants = crate::tsdb::known_tenants();
    if tenants.is_empty() {
        console.info("no tenants yet");
        return Ok(());
    }
    for tenant in tenants {
        let mut line = format!("tenant {tenant}");
        if let Ok(tsdb) = crate::tsdb::for_tenant(&tenant) {
            let (series, samples) = tsdb.head_stats();
            line.push_str(&format!(
                ": head {series} series/{samples} samples, {} local block(s)",
                tsdb.local_blocks_meta().len()
            ));
        }
        if let Ok(logs) = crate::logs::for_tenant(&tenant) {
            line.push_str(&format!(", {} log chunk(s)", logs.chunks_meta().len()));
        }
        if let Ok(traces) = crate::traces::for_tenant(&tenant) {
            line.push_str(&format!(", {} trace block(s)", traces.blocks_meta().len()));
        }
        console.line(line);
    }
    Ok(())
}

#[allow(dead_code)]
fn _arc_marker(_store: Arc<S3Store>) {}
