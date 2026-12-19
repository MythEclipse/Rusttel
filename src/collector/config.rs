use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct CollectorConfig {
    #[serde(default)]
    pub receivers: Receivers,
    #[serde(default)]
    pub processors: Processors,
    #[serde(default)]
    pub exporters: Exporters,
    #[serde(default)]
    pub service: Service,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct Receivers {
    #[serde(default)]
    pub otlp: Option<OtlpReceiver>,
    #[serde(default)]
    pub prometheus: Option<PrometheusReceiver>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct OtlpReceiver {
    #[serde(default)]
    pub protocols: OtlpProtocols,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct OtlpProtocols {
    #[serde(default)]
    pub grpc: Option<OtlpEndpoint>,
    #[serde(default)]
    pub http: Option<OtlpEndpoint>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct OtlpEndpoint {
    #[serde(default)]
    pub endpoint: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct PrometheusReceiver {
    #[serde(default)]
    pub scrape_interval: Option<String>,
    #[serde(default)]
    pub targets: Vec<PromTarget>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct PromTarget {
    #[serde(default)]
    pub job: Option<String>,
    pub url: String,
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct Processors {
    #[serde(default)]
    pub memory_limiter: Option<MemoryLimiter>,
    #[serde(default)]
    pub batch: Option<Batch>,
    #[serde(default)]
    pub attributes: Option<AttributesProcessor>,
    #[serde(default)]
    pub resource: Option<ResourceProcessor>,
    #[serde(default)]
    pub filter: Option<FilterProcessor>,
    #[serde(default)]
    pub probabilistic_sampler: Option<ProbabilisticSampler>,
    #[serde(default)]
    pub tail_sampling: Option<TailSampling>,
    #[serde(default)]
    pub transform: Option<TransformProcessor>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct MemoryLimiter {
    #[serde(default = "default_limit_mib")]
    pub limit_mib: u64,
    #[serde(default = "default_check_interval")]
    pub check_interval: String,
}

fn default_limit_mib() -> u64 {
    512
}

fn default_check_interval() -> String {
    "1s".to_string()
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Batch {
    #[serde(default = "default_timeout")]
    pub timeout: String,
    #[serde(default = "default_batch_size")]
    pub send_batch_size: usize,
}

fn default_timeout() -> String {
    "5s".to_string()
}

fn default_batch_size() -> usize {
    1024
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct AttributesProcessor {
    #[serde(default)]
    pub actions: Vec<AttributeAction>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct AttributeAction {
    pub key: String,
    #[serde(default)]
    pub value: Option<String>,
    #[serde(default = "default_action")]
    pub action: String,
}

fn default_action() -> String {
    "upsert".to_string()
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct ResourceProcessor {
    #[serde(default)]
    pub attributes: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct FilterProcessor {
    #[serde(default)]
    pub metrics_exclude: Option<String>,
    #[serde(default)]
    pub logs_exclude: Option<String>,
    #[serde(default)]
    pub traces_exclude: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ProbabilisticSampler {
    #[serde(default = "default_percentage")]
    pub sampling_percentage: f64,
}

fn default_percentage() -> f64 {
    100.0
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct TailSampling {
    #[serde(default = "default_max_traces")]
    pub max_traces: usize,
    #[serde(default = "default_true")]
    pub error_always: bool,
}

fn default_max_traces() -> usize {
    500
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct TransformProcessor {
    #[serde(default)]
    pub statements: Vec<TransformStatement>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct TransformStatement {
    #[serde(default)]
    pub set: Option<String>,
    #[serde(default)]
    pub value: Option<String>,
    #[serde(default)]
    pub delete: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct Exporters {
    #[serde(default)]
    pub debug: Option<serde_yaml::Value>,
    #[serde(default)]
    pub rusttel: Option<RusttelExporter>,
    #[serde(default)]
    pub otlphttp: Option<OtlpHttpExporter>,
    #[serde(default)]
    pub prometheusremotewrite: Option<RemoteWriteExporter>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct RusttelExporter {
    #[serde(default)]
    pub tenant: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct OtlpHttpExporter {
    pub endpoint: String,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct RemoteWriteExporter {
    pub endpoint: String,
    #[serde(default)]
    pub tenant: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct Service {
    #[serde(default)]
    pub pipelines: BTreeMap<String, Pipeline>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct Pipeline {
    #[serde(default)]
    pub receivers: Vec<String>,
    #[serde(default)]
    pub processors: Vec<String>,
    #[serde(default)]
    pub exporters: Vec<String>,
}

pub fn config_path() -> PathBuf {
    std::env::var("COLLECTOR_CONFIG")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("config/collector.yaml"))
}

pub fn load(path: Option<PathBuf>) -> Result<CollectorConfig, String> {
    let path = path.unwrap_or_else(config_path);
    let text = std::fs::read_to_string(&path).map_err(|error| format!("read {}: {error}", path.display()))?;
    serde_yaml::from_str(&text).map_err(|error| format!("parse {}: {error}", path.display()))
}
