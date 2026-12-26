use axum::Json;
use axum::http::StatusCode;
use laravel::http::Response;
use laravel::prelude::*;

use crate::tsdb;

fn escape(value: &str) -> String {
    value.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n")
}

/// Prometheus exposition of Rusttel's own operational metrics.
pub async fn show() -> Response {
    let mut out = String::new();
    out.push_str("# HELP rusttel_up Whether Rusttel is up.\n# TYPE rusttel_up gauge\nrusttel_up 1\n");
    let tenants = tsdb::known_tenants();
    out.push_str(&format!(
        "# HELP rusttel_tenants Number of known telemetry tenants.\n# TYPE rusttel_tenants gauge\nrusttel_tenants {}\n",
        tenants.len()
    ));
    out.push_str("# HELP rusttel_tsdb_head_series Series in each tenant's in-memory head.\n# TYPE rusttel_tsdb_head_series gauge\n");
    for tenant in &tenants {
        if let Ok(handle) = tsdb::for_tenant(tenant) {
            let (series, samples) = handle.head_stats();
            let label = escape(tenant);
            out.push_str(&format!("rusttel_tsdb_head_series{{tenant=\"{label}\"}} {series}\n"));
            out.push_str(&format!("rusttel_tsdb_head_samples{{tenant=\"{label}\"}} {samples}\n"));
            out.push_str(&format!(
                "rusttel_tsdb_local_blocks{{tenant=\"{label}\"}} {}\n",
                handle.local_blocks_meta().len()
            ));
        }
        if let Ok(logs) = crate::logs::for_tenant(tenant) {
            out.push_str(&format!(
                "rusttel_log_chunks{{tenant=\"{}\"}} {}\n",
                escape(tenant),
                logs.chunks_meta().len()
            ));
        }
        if let Ok(traces) = crate::traces::for_tenant(tenant) {
            out.push_str(&format!(
                "rusttel_trace_blocks{{tenant=\"{}\"}} {}\n",
                escape(tenant),
                traces.blocks_meta().len()
            ));
        }
    }
    out.push_str("# HELP rusttel_storage_mode Configured telemetry storage mode.\n# TYPE rusttel_storage_mode info\n");
    out.push_str(&format!(
        "rusttel_storage_mode{{mode=\"{}\"}} 1\n",
        escape(&crate::http::handlers::tiering::storage_mode())
    ));
    let projects = crate::models::Project::query()
        .get()
        .await
        .map(|rows| rows.len())
        .unwrap_or(0);
    out.push_str("# HELP rusttel_projects Number of configured projects.\n# TYPE rusttel_projects gauge\n");
    out.push_str(&format!("rusttel_projects {projects}\n"));
    (StatusCode::OK, out)
        .into_response()
        .with_header("content-type", "text/plain; version=0.0.4; charset=utf-8")
}

/// Readiness probe: storage root writable and S3 configuration present when required.
pub async fn ready() -> Response {
    let root = crate::tsdb::data_root();
    if let Err(error) = std::fs::create_dir_all(&root) {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(serde_json::json!({ "status": "not ready", "error": format!("storage root: {error}") })),
        )
            .into_response();
    }
    let probe = root.join(format!(".ready-probe-{}", uuid::Uuid::new_v4().simple()));
    if let Err(error) = std::fs::write(&probe, b"ok") {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(serde_json::json!({ "status": "not ready", "error": format!("storage write: {error}") })),
        )
            .into_response();
    }
    let _ = std::fs::remove_file(&probe);
    let mode = crate::http::handlers::tiering::storage_mode();
    let mut checks = serde_json::json!({ "storage": "ok", "mode": mode });
    if matches!(mode.as_str(), "s3" | "s3-only" | "tiered") {
        let has_bucket = std::env::var("AWS_BUCKET")
            .map(|value| !value.trim().is_empty())
            .unwrap_or(false);
        if !has_bucket {
            return (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(serde_json::json!({ "status": "not ready", "error": "AWS_BUCKET is not configured for S3 storage mode", "checks": checks })),
            )
                .into_response();
        }
        checks["s3_config"] = serde_json::json!("ok");
    }
    Json(serde_json::json!({ "status": "ready", "checks": checks })).into_response()
}
