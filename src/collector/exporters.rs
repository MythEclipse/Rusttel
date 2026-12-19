use bytes::Bytes;

use crate::telemetry::model::{LogRecord, MetricPoint, Span};

use super::config::CollectorConfig;

fn endpoint_url(base: &str, path: &str) -> String {
    format!("{}{}", base.trim_end_matches('/'), path)
}

async fn post_bytes(url: &str, body: Vec<u8>, content_type: &str, headers: &[(String, String)]) -> Result<(), String> {
    let mut request = laravel::http::client::post(url)
        .body(Bytes::from(body), content_type)
        .timeout(std::time::Duration::from_secs(10));
    for (name, value) in headers {
        request = request.header(name, value);
    }
    let response = request
        .await
        .map_err(|error| format!("export to {url} failed: {error}"))?;
    if !response.successful() {
        return Err(format!("export to {url} returned HTTP {}", response.status()));
    }
    Ok(())
}

fn active_exporters(config: &CollectorConfig, signal: &str) -> Vec<String> {
    match config.service.pipelines.get(signal) {
        Some(pipeline) if !pipeline.exporters.is_empty() => pipeline.exporters.clone(),
        _ => {
            let mut names = Vec::new();
            if config.exporters.debug.is_some() {
                names.push("debug".to_string());
            }
            if config.exporters.rusttel.is_some() {
                names.push("rusttel".to_string());
            }
            if config.exporters.otlphttp.is_some() {
                names.push("otlphttp".to_string());
            }
            if config.exporters.prometheusremotewrite.is_some() {
                names.push("prometheusremotewrite".to_string());
            }
            names
        }
    }
}

pub async fn export_metrics(config: &CollectorConfig, points: &[MetricPoint]) -> Result<(), String> {
    if points.is_empty() {
        return Ok(());
    }
    for name in active_exporters(config, "metrics") {
        match name.as_str() {
            "debug" => eprintln!("[collector] metrics: {} point(s)", points.len()),
            "rusttel" => {
                let tenant = config
                    .exporters
                    .rusttel
                    .as_ref()
                    .and_then(|exporter| exporter.tenant.clone())
                    .unwrap_or_else(|| "default".to_string());
                let tsdb = crate::tsdb::for_tenant(&tenant)?;
                let delta = crate::ingest::pipeline::DeltaState::default();
                crate::ingest::pipeline::apply_metrics(&tsdb, points, &delta)?;
                crate::http::handlers::tiering::after_write(&tenant, &tsdb).await?;
            }
            "otlphttp" => {
                if let Some(exporter) = &config.exporters.otlphttp {
                    let headers: Vec<(String, String)> = exporter
                        .headers
                        .iter()
                        .map(|(key, value)| (key.clone(), value.clone()))
                        .collect();
                    let body = crate::ingest::otlp_encode::encode_metrics(points);
                    post_bytes(
                        &endpoint_url(&exporter.endpoint, "/v1/metrics"),
                        body,
                        "application/x-protobuf",
                        &headers,
                    )
                    .await?;
                }
            }
            "prometheusremotewrite" => {
                if let Some(exporter) = &config.exporters.prometheusremotewrite {
                    let series = super::processors::points_to_remote_write(points);
                    let body = crate::ingest::remotewrite::encode(&series);
                    let headers: Vec<(String, String)> = exporter
                        .tenant
                        .iter()
                        .map(|tenant| ("X-Scope-OrgID".to_string(), tenant.clone()))
                        .collect();
                    post_bytes(&exporter.endpoint, body, "application/x-protobuf", &headers).await?;
                }
            }
            _ => {}
        }
    }
    Ok(())
}

pub async fn export_logs(config: &CollectorConfig, records: &[LogRecord]) -> Result<(), String> {
    if records.is_empty() {
        return Ok(());
    }
    for name in active_exporters(config, "logs") {
        match name.as_str() {
            "debug" => eprintln!("[collector] logs: {} record(s)", records.len()),
            "rusttel" => {
                let tenant = config
                    .exporters
                    .rusttel
                    .as_ref()
                    .and_then(|exporter| exporter.tenant.clone())
                    .unwrap_or_else(|| "default".to_string());
                let store = crate::logs::for_tenant(&tenant)?;
                let entries: Vec<crate::logs::LogEntry> = records
                    .iter()
                    .cloned()
                    .map(crate::http::handlers::otlp::log_record_to_entry)
                    .collect();
                store.push(entries)?;
                crate::http::handlers::tiering::after_logs_write(&tenant, &store).await?;
            }
            "otlphttp" => {
                if let Some(exporter) = &config.exporters.otlphttp {
                    let headers: Vec<(String, String)> = exporter
                        .headers
                        .iter()
                        .map(|(key, value)| (key.clone(), value.clone()))
                        .collect();
                    let body = crate::ingest::otlp_encode::encode_logs(records);
                    post_bytes(
                        &endpoint_url(&exporter.endpoint, "/v1/logs"),
                        body,
                        "application/x-protobuf",
                        &headers,
                    )
                    .await?;
                }
            }
            _ => {}
        }
    }
    Ok(())
}

pub async fn export_traces(config: &CollectorConfig, spans: &[Span]) -> Result<(), String> {
    if spans.is_empty() {
        return Ok(());
    }
    for name in active_exporters(config, "traces") {
        match name.as_str() {
            "debug" => eprintln!("[collector] traces: {} span(s)", spans.len()),
            "rusttel" => {
                let tenant = config
                    .exporters
                    .rusttel
                    .as_ref()
                    .and_then(|exporter| exporter.tenant.clone())
                    .unwrap_or_else(|| "default".to_string());
                let store = crate::traces::for_tenant(&tenant)?;
                if let Ok(tsdb) = crate::tsdb::for_tenant(&tenant) {
                    let now_ms = chrono::Utc::now().timestamp_millis();
                    crate::traces::metrics::record_span_metrics(&tenant, &tsdb, spans, now_ms)?;
                }
                store.push(spans.to_vec())?;
                crate::http::handlers::tiering::after_traces_write(&tenant, &store).await?;
            }
            "otlphttp" => {
                if let Some(exporter) = &config.exporters.otlphttp {
                    let headers: Vec<(String, String)> = exporter
                        .headers
                        .iter()
                        .map(|(key, value)| (key.clone(), value.clone()))
                        .collect();
                    let body = crate::ingest::otlp_encode::encode_traces(spans);
                    post_bytes(
                        &endpoint_url(&exporter.endpoint, "/v1/traces"),
                        body,
                        "application/x-protobuf",
                        &headers,
                    )
                    .await?;
                }
            }
            _ => {}
        }
    }
    Ok(())
}
