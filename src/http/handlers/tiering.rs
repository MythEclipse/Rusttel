use std::sync::Arc;

use crate::storage::s3::S3Store;
use crate::storage::tier::{self, TierConfig, UploadPolicy};
use crate::tsdb::Tsdb;

pub fn storage_mode() -> String {
    std::env::var("TELEMETRY_STORAGE")
        .unwrap_or_else(|_| "local".to_string())
        .trim()
        .to_ascii_lowercase()
}

pub fn ingest_ack() -> String {
    std::env::var("INGEST_ACK")
        .unwrap_or_else(|_| "after_flush".to_string())
        .trim()
        .to_ascii_lowercase()
}

fn uses_s3(mode: &str) -> bool {
    matches!(mode, "s3" | "s3-only" | "tiered")
}

/// Make sure cold blocks overlapping the query range are available locally.
pub async fn prefetch(tenant: &str, tsdb: &Arc<Tsdb>, start_ms: i64, end_ms: i64) -> Result<usize, String> {
    let mode = storage_mode();
    if !uses_s3(&mode) {
        return Ok(0);
    }
    let config = TierConfig::from_env();
    let now = chrono::Utc::now().timestamp_millis();
    if config.hot_retention_ms > 0 && start_ms >= now - config.hot_retention_ms {
        return Ok(0);
    }
    let store = S3Store::new();
    tier::prefetch_range(tsdb, &store, tenant, start_ms, end_ms).await
}

/// Called after ingest: flush when required and upload/evict blocks per mode.
pub async fn after_write(tenant: &str, tsdb: &Arc<Tsdb>) -> Result<(), String> {
    let mode = storage_mode();
    if !uses_s3(&mode) {
        return Ok(());
    }
    let store = S3Store::new();
    let mut config = TierConfig::from_env();
    match mode.as_str() {
        "s3" => {
            config.upload_policy = UploadPolicy::OnClose;
            config.hot_retention_ms = 0;
        }
        "s3-only" => {
            config.hot_retention_ms = 0;
            if ingest_ack() == "after_flush" {
                tsdb.flush()?;
            }
        }
        _ => {}
    }
    let now = chrono::Utc::now().timestamp_millis();
    tier::upload_blocks(tsdb, &store, tenant, &config, now).await?;
    tier::evict_hot_blocks(tsdb, &store, tenant, &config, now).await?;
    Ok(())
}

/// Make sure cold log chunks overlapping the query range are available locally.
pub async fn prefetch_logs(
    tenant: &str,
    logs: &Arc<crate::logs::LogsStore>,
    start_ns: i64,
    end_ns: i64,
) -> Result<usize, String> {
    if !uses_s3(&storage_mode()) {
        return Ok(0);
    }
    let store = S3Store::new();
    tier::prefetch_logs_range(logs, &store, tenant, start_ns, end_ns).await
}

pub async fn after_logs_write(tenant: &str, logs: &Arc<crate::logs::LogsStore>) -> Result<(), String> {
    let mode = storage_mode();
    if !uses_s3(&mode) {
        return Ok(());
    }
    let store = S3Store::new();
    let mut config = TierConfig::from_env();
    if mode == "s3" || mode == "s3-only" {
        config.upload_policy = UploadPolicy::OnClose;
        config.hot_retention_ms = 0;
    }
    if mode == "s3-only" {
        logs.flush()?;
    }
    let now = chrono::Utc::now().timestamp_millis();
    tier::upload_logs_chunks(logs, &store, tenant, &config, now).await?;
    tier::evict_logs_chunks(logs, &store, tenant, &config, now).await?;
    Ok(())
}

pub async fn prefetch_traces(
    tenant: &str,
    traces: &Arc<crate::traces::TraceStore>,
    start_ns: i64,
    end_ns: i64,
) -> Result<usize, String> {
    if !uses_s3(&storage_mode()) {
        return Ok(0);
    }
    let store = S3Store::new();
    tier::prefetch_traces_range(traces, &store, tenant, start_ns, end_ns).await
}

pub async fn after_traces_write(tenant: &str, traces: &Arc<crate::traces::TraceStore>) -> Result<(), String> {
    let mode = storage_mode();
    if !uses_s3(&mode) {
        return Ok(());
    }
    let store = S3Store::new();
    let mut config = TierConfig::from_env();
    if mode == "s3" || mode == "s3-only" {
        config.upload_policy = UploadPolicy::OnClose;
        config.hot_retention_ms = 0;
    }
    if mode == "s3-only" {
        traces.flush()?;
    }
    let now = chrono::Utc::now().timestamp_millis();
    tier::upload_trace_blocks(traces, &store, tenant, &config, now).await?;
    tier::evict_trace_blocks(traces, &store, tenant, &config, now).await?;
    Ok(())
}
