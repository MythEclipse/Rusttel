use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use opentelemetry_proto::tonic::collector::logs::v1::{
    ExportLogsServiceRequest, ExportLogsServiceResponse,
    logs_service_server::{LogsService, LogsServiceServer},
};
use opentelemetry_proto::tonic::collector::metrics::v1::{
    ExportMetricsServiceRequest, ExportMetricsServiceResponse,
    metrics_service_server::{MetricsService, MetricsServiceServer},
};
use opentelemetry_proto::tonic::collector::trace::v1::{
    ExportTraceServiceRequest, ExportTraceServiceResponse,
    trace_service_server::{TraceService, TraceServiceServer},
};
use tonic::{Request as GrpcRequest, Response as GrpcResponse, Status};

use crate::ingest::pipeline::DeltaState;

pub fn delta_state(tenant: &str) -> Arc<DeltaState> {
    static STATES: OnceLock<std::sync::Mutex<HashMap<String, Arc<DeltaState>>>> = OnceLock::new();
    let mut map = STATES
        .get_or_init(|| std::sync::Mutex::new(HashMap::new()))
        .lock()
        .expect("delta state map poisoned");
    map.entry(tenant.to_string())
        .or_insert_with(|| Arc::new(DeltaState::default()))
        .clone()
}

async fn tenant_from_metadata<T>(request: &GrpcRequest<T>) -> Result<String, Status> {
    let metadata = request.metadata();
    if let Some(token) = metadata
        .get("authorization")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer ").or_else(|| value.strip_prefix("bearer ")))
    {
        match crate::http::handlers::auth::project_for_token(token.trim()).await {
            Ok(Some(project)) => return Ok(project.slug),
            Ok(None) => return Err(Status::unauthenticated("invalid API token")),
            Err(error) => return Err(Status::internal(error.to_string())),
        }
    }
    if let Some(tenant) = metadata.get("x-scope-orgid").and_then(|value| value.to_str().ok())
        && !tenant.trim().is_empty()
    {
        return Ok(tenant.trim().to_string());
    }
    Ok("default".to_string())
}

pub struct OtlpGrpc;

#[tonic::async_trait]
impl MetricsService for OtlpGrpc {
    async fn export(
        &self,
        request: GrpcRequest<ExportMetricsServiceRequest>,
    ) -> Result<GrpcResponse<ExportMetricsServiceResponse>, Status> {
        let tenant = tenant_from_metadata(&request).await?;
        if let Err(limit) = crate::ratelimit::check(&tenant, 1) {
            return Err(Status::resource_exhausted(format!(
                "ingest rate limit exceeded ({limit} requests/second)"
            )));
        }
        let points = crate::ingest::otlp::metrics_from_request(request.into_inner());
        let tsdb = crate::tsdb::for_tenant(&tenant).map_err(Status::internal)?;
        let delta = delta_state(&tenant);
        crate::ingest::pipeline::apply_metrics(&tsdb, &points, &delta).map_err(Status::internal)?;
        crate::http::handlers::tiering::after_write(&tenant, &tsdb)
            .await
            .map_err(Status::internal)?;
        Ok(GrpcResponse::new(ExportMetricsServiceResponse {
            partial_success: None,
        }))
    }
}

#[tonic::async_trait]
impl LogsService for OtlpGrpc {
    async fn export(
        &self,
        request: GrpcRequest<ExportLogsServiceRequest>,
    ) -> Result<GrpcResponse<ExportLogsServiceResponse>, Status> {
        let tenant = tenant_from_metadata(&request).await?;
        if let Err(limit) = crate::ratelimit::check(&tenant, 1) {
            return Err(Status::resource_exhausted(format!(
                "ingest rate limit exceeded ({limit} requests/second)"
            )));
        }
        let records = crate::ingest::otlp::logs_from_request(request.into_inner());
        let store = crate::logs::for_tenant(&tenant).map_err(Status::internal)?;
        let entries: Vec<crate::logs::LogEntry> = records
            .into_iter()
            .map(crate::http::handlers::otlp::log_record_to_entry)
            .collect();
        store.push(entries).map_err(Status::internal)?;
        crate::http::handlers::tiering::after_logs_write(&tenant, &store)
            .await
            .map_err(Status::internal)?;
        Ok(GrpcResponse::new(ExportLogsServiceResponse { partial_success: None }))
    }
}

#[tonic::async_trait]
impl TraceService for OtlpGrpc {
    async fn export(
        &self,
        request: GrpcRequest<ExportTraceServiceRequest>,
    ) -> Result<GrpcResponse<ExportTraceServiceResponse>, Status> {
        let tenant = tenant_from_metadata(&request).await?;
        if let Err(limit) = crate::ratelimit::check(&tenant, 1) {
            return Err(Status::resource_exhausted(format!(
                "ingest rate limit exceeded ({limit} requests/second)"
            )));
        }
        let spans = crate::ingest::otlp::traces_from_request(request.into_inner());
        let store = crate::traces::for_tenant(&tenant).map_err(Status::internal)?;
        if !spans.is_empty()
            && let Ok(tsdb) = crate::tsdb::for_tenant(&tenant)
        {
            let now_ms = chrono::Utc::now().timestamp_millis();
            crate::traces::metrics::record_span_metrics(&tenant, &tsdb, &spans, now_ms).map_err(Status::internal)?;
        }
        store.push(spans).map_err(Status::internal)?;
        crate::http::handlers::tiering::after_traces_write(&tenant, &store)
            .await
            .map_err(Status::internal)?;
        Ok(GrpcResponse::new(ExportTraceServiceResponse { partial_success: None }))
    }
}

/// Serve the OTLP/gRPC collector (metrics, logs, traces) until shutdown.
pub async fn serve(addr: String) -> Result<(), String> {
    let listener = tokio::net::TcpListener::bind(&addr)
        .await
        .map_err(|error| format!("bind {addr}: {error}"))?;
    let incoming = tokio_stream::wrappers::TcpListenerStream::new(listener);
    const MAX_GRPC_MSG_BYTES: usize = 16 * 1024 * 1024;
    tonic::transport::Server::builder()
        .add_service(MetricsServiceServer::new(OtlpGrpc).max_decoding_message_size(MAX_GRPC_MSG_BYTES))
        .add_service(LogsServiceServer::new(OtlpGrpc).max_decoding_message_size(MAX_GRPC_MSG_BYTES))
        .add_service(TraceServiceServer::new(OtlpGrpc).max_decoding_message_size(MAX_GRPC_MSG_BYTES))
        .serve_with_incoming(incoming)
        .await
        .map_err(|error| format!("otlp grpc server: {error}"))
}
