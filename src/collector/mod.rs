pub mod config;
pub mod exporters;
pub mod processors;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::post;
use laravel::console::{Console, command};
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
use prost::Message;
use tonic::{Request as GrpcRequest, Response as GrpcResponse, Status};

use crate::telemetry::model::{AnyValue, LogRecord, MetricPoint, MetricValue, Scope, Span, Temporality};
use crate::tsdb::labels::canonicalize;

use self::config::CollectorConfig;

#[derive(Default)]
struct Buffers {
    metrics: Vec<MetricPoint>,
    logs: Vec<LogRecord>,
    traces: Vec<Span>,
}

pub struct Collector {
    pub config: CollectorConfig,
    buffers: Mutex<Buffers>,
}

impl Collector {
    pub fn new(config: CollectorConfig) -> Arc<Self> {
        Arc::new(Self {
            config,
            buffers: Mutex::new(Buffers::default()),
        })
    }

    fn batch_config(&self) -> Option<(usize, u64)> {
        self.config.processors.batch.as_ref().map(|batch| {
            let timeout = crate::storage::tier::parse_duration_ms(&batch.timeout)
                .unwrap_or(5_000)
                .max(100) as u64;
            (batch.send_batch_size.max(1), timeout)
        })
    }

    pub async fn ingest_metrics(&self, mut points: Vec<MetricPoint>) -> Result<(), String> {
        if processors::memory_limit_exceeded(&self.config) {
            return Err("collector memory limit exceeded; dropping metrics batch".to_string());
        }
        processors::process_metrics(&self.config, &mut points);
        if let Some((size, _)) = self.batch_config() {
            let ready = {
                let mut buffers = self.buffers.lock().map_err(|_| "collector buffers poisoned")?;
                buffers.metrics.extend(points);
                if buffers.metrics.len() >= size {
                    std::mem::take(&mut buffers.metrics)
                } else {
                    Vec::new()
                }
            };
            if !ready.is_empty() {
                exporters::export_metrics(&self.config, &ready).await?;
            }
            return Ok(());
        }
        exporters::export_metrics(&self.config, &points).await
    }

    pub async fn ingest_logs(&self, mut records: Vec<LogRecord>) -> Result<(), String> {
        if processors::memory_limit_exceeded(&self.config) {
            return Err("collector memory limit exceeded; dropping logs batch".to_string());
        }
        processors::process_logs(&self.config, &mut records);
        if let Some((size, _)) = self.batch_config() {
            let ready = {
                let mut buffers = self.buffers.lock().map_err(|_| "collector buffers poisoned")?;
                buffers.logs.extend(records);
                if buffers.logs.len() >= size {
                    std::mem::take(&mut buffers.logs)
                } else {
                    Vec::new()
                }
            };
            if !ready.is_empty() {
                exporters::export_logs(&self.config, &ready).await?;
            }
            return Ok(());
        }
        exporters::export_logs(&self.config, &records).await
    }

    pub async fn ingest_traces(&self, mut spans: Vec<Span>) -> Result<(), String> {
        if processors::memory_limit_exceeded(&self.config) {
            return Err("collector memory limit exceeded; dropping traces batch".to_string());
        }
        processors::process_traces(&self.config, &mut spans);
        if let Some((size, _)) = self.batch_config() {
            let ready = {
                let mut buffers = self.buffers.lock().map_err(|_| "collector buffers poisoned")?;
                buffers.traces.extend(spans);
                if buffers.traces.len() >= size {
                    std::mem::take(&mut buffers.traces)
                } else {
                    Vec::new()
                }
            };
            if !ready.is_empty() {
                exporters::export_traces(&self.config, &ready).await?;
            }
            return Ok(());
        }
        exporters::export_traces(&self.config, &spans).await
    }

    pub async fn flush(&self) -> Result<(), String> {
        let (metrics, logs, traces) = {
            let mut buffers = self.buffers.lock().map_err(|_| "collector buffers poisoned")?;
            (
                std::mem::take(&mut buffers.metrics),
                std::mem::take(&mut buffers.logs),
                std::mem::take(&mut buffers.traces),
            )
        };
        exporters::export_metrics(&self.config, &metrics).await?;
        exporters::export_logs(&self.config, &logs).await?;
        exporters::export_traces(&self.config, &traces).await?;
        Ok(())
    }
}

struct GrpcReceiver(Arc<Collector>);

#[tonic::async_trait]
impl MetricsService for GrpcReceiver {
    async fn export(
        &self,
        request: GrpcRequest<ExportMetricsServiceRequest>,
    ) -> Result<GrpcResponse<ExportMetricsServiceResponse>, Status> {
        let points = crate::ingest::otlp::metrics_from_request(request.into_inner());
        self.0.ingest_metrics(points).await.map_err(Status::internal)?;
        Ok(GrpcResponse::new(ExportMetricsServiceResponse {
            partial_success: None,
        }))
    }
}

#[tonic::async_trait]
impl LogsService for GrpcReceiver {
    async fn export(
        &self,
        request: GrpcRequest<ExportLogsServiceRequest>,
    ) -> Result<GrpcResponse<ExportLogsServiceResponse>, Status> {
        let records = crate::ingest::otlp::logs_from_request(request.into_inner());
        self.0.ingest_logs(records).await.map_err(Status::internal)?;
        Ok(GrpcResponse::new(ExportLogsServiceResponse { partial_success: None }))
    }
}

#[tonic::async_trait]
impl TraceService for GrpcReceiver {
    async fn export(
        &self,
        request: GrpcRequest<ExportTraceServiceRequest>,
    ) -> Result<GrpcResponse<ExportTraceServiceResponse>, Status> {
        let spans = crate::ingest::otlp::traces_from_request(request.into_inner());
        self.0.ingest_traces(spans).await.map_err(Status::internal)?;
        Ok(GrpcResponse::new(ExportTraceServiceResponse { partial_success: None }))
    }
}

async fn serve_grpc(addr: String, collector: Arc<Collector>) -> Result<(), String> {
    let listener = tokio::net::TcpListener::bind(&addr)
        .await
        .map_err(|error| format!("collector grpc bind {addr}: {error}"))?;
    let incoming = tokio_stream::wrappers::TcpListenerStream::new(listener);
    let metrics = MetricsServiceServer::new(GrpcReceiver(collector.clone()));
    let logs = LogsServiceServer::new(GrpcReceiver(collector.clone()));
    let traces = TraceServiceServer::new(GrpcReceiver(collector));
    tonic::transport::Server::builder()
        .add_service(metrics)
        .add_service(logs)
        .add_service(traces)
        .serve_with_incoming(incoming)
        .await
        .map_err(|error| format!("collector grpc server: {error}"))
}

fn is_json(headers: &HeaderMap) -> bool {
    headers
        .get("content-type")
        .and_then(|value| value.to_str().ok())
        .map(|value| value.to_ascii_lowercase().contains("json"))
        .unwrap_or(false)
}

async fn http_metrics(State(collector): State<Arc<Collector>>, headers: HeaderMap, body: Bytes) -> impl IntoResponse {
    let decoded = if is_json(&headers) {
        crate::ingest::otlp::decode_metrics_json(&body)
    } else {
        crate::ingest::otlp::decode_metrics_proto(&body)
    };
    match decoded {
        Ok(points) => match collector.ingest_metrics(points).await {
            Ok(()) if is_json(&headers) => (StatusCode::OK, b"{}".to_vec()).into_response(),
            Ok(()) => {
                let mut bytes = Vec::new();
                ExportMetricsServiceResponse { partial_success: None }
                    .encode(&mut bytes)
                    .expect("encode response");
                (
                    StatusCode::OK,
                    [(axum::http::header::CONTENT_TYPE, "application/x-protobuf")],
                    bytes,
                )
                    .into_response()
            }
            Err(error) => (StatusCode::INTERNAL_SERVER_ERROR, error).into_response(),
        },
        Err(error) => (StatusCode::BAD_REQUEST, error).into_response(),
    }
}

async fn http_logs(State(collector): State<Arc<Collector>>, headers: HeaderMap, body: Bytes) -> impl IntoResponse {
    let decoded = if is_json(&headers) {
        crate::ingest::otlp::decode_logs_json(&body)
    } else {
        crate::ingest::otlp::decode_logs_proto(&body)
    };
    match decoded {
        Ok(records) => match collector.ingest_logs(records).await {
            Ok(()) if is_json(&headers) => (StatusCode::OK, b"{}".to_vec()).into_response(),
            Ok(()) => {
                let mut bytes = Vec::new();
                ExportLogsServiceResponse { partial_success: None }
                    .encode(&mut bytes)
                    .expect("encode response");
                (
                    StatusCode::OK,
                    [(axum::http::header::CONTENT_TYPE, "application/x-protobuf")],
                    bytes,
                )
                    .into_response()
            }
            Err(error) => (StatusCode::INTERNAL_SERVER_ERROR, error).into_response(),
        },
        Err(error) => (StatusCode::BAD_REQUEST, error).into_response(),
    }
}

async fn http_traces(State(collector): State<Arc<Collector>>, headers: HeaderMap, body: Bytes) -> impl IntoResponse {
    let decoded = if is_json(&headers) {
        crate::ingest::otlp::decode_traces_json(&body)
    } else {
        crate::ingest::otlp::decode_traces_proto(&body)
    };
    match decoded {
        Ok(spans) => match collector.ingest_traces(spans).await {
            Ok(()) if is_json(&headers) => (StatusCode::OK, b"{}".to_vec()).into_response(),
            Ok(()) => {
                let mut bytes = Vec::new();
                ExportTraceServiceResponse { partial_success: None }
                    .encode(&mut bytes)
                    .expect("encode response");
                (
                    StatusCode::OK,
                    [(axum::http::header::CONTENT_TYPE, "application/x-protobuf")],
                    bytes,
                )
                    .into_response()
            }
            Err(error) => (StatusCode::INTERNAL_SERVER_ERROR, error).into_response(),
        },
        Err(error) => (StatusCode::BAD_REQUEST, error).into_response(),
    }
}

async fn serve_http(addr: String, collector: Arc<Collector>) -> Result<(), String> {
    let app = Router::new()
        .route("/v1/metrics", post(http_metrics))
        .route("/v1/logs", post(http_logs))
        .route("/v1/traces", post(http_traces))
        .layer(DefaultBodyLimit::max(64 * 1024 * 1024))
        .with_state(collector);
    let listener = tokio::net::TcpListener::bind(&addr)
        .await
        .map_err(|error| format!("collector http bind {addr}: {error}"))?;
    axum::serve(listener, app)
        .await
        .map_err(|error| format!("collector http server: {error}"))
}

fn parse_target_url(url: &str) -> Option<(String, String)> {
    let (scheme, rest) = url.split_once("://")?;
    let authority = rest.split('/').next().unwrap_or(rest);
    Some((scheme.to_string(), authority.to_string()))
}

async fn scrape_targets(config: &CollectorConfig, collector: Arc<Collector>) {
    let Some(receiver) = &config.receivers.prometheus else {
        return;
    };
    let interval = receiver
        .scrape_interval
        .as_deref()
        .and_then(crate::storage::tier::parse_duration_ms)
        .unwrap_or(15_000)
        .max(1_000) as u64;
    for target in &receiver.targets {
        let (job, url, labels) = (target.job.clone(), target.url.clone(), target.labels.clone());
        let collector = collector.clone();
        laravel::task::spawn(async move {
            loop {
                if let Some((scheme, authority)) = parse_target_url(&url) {
                    if let Err(error) = crate::scrape::check_target_allowed(&authority, &scheme) {
                        eprintln!("[collector] prometheus receiver: {error}");
                    } else {
                        match laravel::http::client::get(&url)
                            .timeout(std::time::Duration::from_secs(10))
                            .await
                        {
                            Ok(response) if response.successful() => {
                                let text = response.text().to_string();
                                match crate::ingest::exposition::parse(&text) {
                                    Ok(samples) => {
                                        let now_ns = chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0);
                                        let mut points = Vec::with_capacity(samples.len());
                                        for sample in samples {
                                            let mut labels_map: BTreeMap<String, String> =
                                                sample.labels.into_iter().collect();
                                            let name = labels_map
                                                .remove("__name__")
                                                .unwrap_or_else(|| "unnamed_metric".to_string());
                                            for (key, value) in &labels {
                                                labels_map.insert(key.clone(), value.clone());
                                            }
                                            if let Some(job) = &job {
                                                labels_map.entry("job".to_string()).or_insert_with(|| job.clone());
                                            }
                                            let time_ns =
                                                sample.timestamp_ms.map(|ms| ms * 1_000_000).unwrap_or(now_ns);
                                            let resource = labels_map
                                                .remove("service_name")
                                                .map(|service| {
                                                    [("service.name".to_string(), AnyValue::String(service))]
                                                        .into_iter()
                                                        .collect()
                                                })
                                                .unwrap_or_default();
                                            points.push(MetricPoint {
                                                name,
                                                description: String::new(),
                                                unit: String::new(),
                                                labels: labels_map,
                                                start_ns: time_ns,
                                                time_ns,
                                                value: MetricValue::Gauge(sample.value),
                                                temporality: Temporality::Cumulative,
                                                exemplars: Vec::new(),
                                                resource,
                                                scope: Scope::default(),
                                            });
                                        }
                                        if let Err(error) = collector.ingest_metrics(points).await {
                                            eprintln!("[collector] prometheus receiver: {error}");
                                        }
                                    }
                                    Err(error) => eprintln!("[collector] prometheus receiver parse: {error}"),
                                }
                            }
                            Ok(response) => {
                                eprintln!("[collector] prometheus receiver {url}: HTTP {}", response.status());
                            }
                            Err(error) => {
                                eprintln!("[collector] prometheus receiver {url}: {error}");
                            }
                        }
                    }
                }
                laravel::task::sleep(std::time::Duration::from_millis(interval)).await;
            }
        });
    }
}

/// Run a collector pipeline until the process is stopped.
pub async fn run(config: CollectorConfig) -> Result<(), String> {
    let collector = Collector::new(config.clone());
    let otlp = config.receivers.otlp.clone();
    if let Some(otlp) = otlp {
        if let Some(grpc) = otlp.protocols.grpc {
            let addr = grpc.endpoint.unwrap_or_else(|| "0.0.0.0:4317".to_string());
            let collector = collector.clone();
            laravel::task::spawn(async move {
                if let Err(error) = serve_grpc(addr.clone(), collector).await {
                    eprintln!("[collector] grpc receiver stopped: {error}");
                }
            });
        }
        if let Some(http) = otlp.protocols.http {
            let addr = http.endpoint.unwrap_or_else(|| "0.0.0.0:4318".to_string());
            let collector = collector.clone();
            laravel::task::spawn(async move {
                if let Err(error) = serve_http(addr.clone(), collector).await {
                    eprintln!("[collector] http receiver stopped: {error}");
                }
            });
        }
    }
    scrape_targets(&config, collector.clone()).await;
    if let Some((_, timeout_ms)) = collector.batch_config() {
        let collector = collector.clone();
        laravel::task::spawn(async move {
            loop {
                laravel::task::sleep(std::time::Duration::from_millis(timeout_ms)).await;
                if let Err(error) = collector.flush().await {
                    eprintln!("[collector] batch flush failed: {error}");
                }
            }
        });
    }
    eprintln!("[collector] running");
    loop {
        laravel::task::sleep(std::time::Duration::from_secs(3600)).await;
    }
}

/// Run the standalone OTLP/collector pipeline from a YAML config.
#[command("collector:run", long_running)]
pub async fn collector_run(
    #[arg(long)] config: Option<std::path::PathBuf>,
    console: &mut Console,
) -> laravel::Result<()> {
    let path = config.unwrap_or_else(config::config_path);
    let parsed = config::load(Some(path)).map_err(laravel::Error::msg)?;
    console.info("starting collector pipeline");
    run(parsed).await.map_err(laravel::Error::msg)
}

/// Validate a collector YAML config without starting receivers.
#[command("collector:validate")]
pub async fn collector_validate(
    #[arg(long)] config: Option<std::path::PathBuf>,
    console: &mut Console,
) -> laravel::Result<()> {
    let path = config.unwrap_or_else(config::config_path);
    let parsed = config::load(Some(path)).map_err(laravel::Error::msg)?;
    console.success(format!(
        "config ok: {} receiver(s), {} pipeline(s)",
        usize::from(parsed.receivers.otlp.is_some()) + usize::from(parsed.receivers.prometheus.is_some()),
        parsed.service.pipelines.len()
    ));
    Ok(())
}

/// Convert an exposition sample label set into a canonical metric name + labels.
pub fn split_metric_name(labels: &[(String, String)]) -> (String, BTreeMap<String, String>) {
    let canonical = canonicalize(labels.to_vec());
    let mut map: BTreeMap<String, String> = canonical.into_iter().collect();
    let name = map.remove("__name__").unwrap_or_else(|| "unnamed_metric".to_string());
    (name, map)
}
