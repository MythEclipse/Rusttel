use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::storage::tier::parse_duration_ms;
use crate::tsdb::labels::{LabelSet, canonicalize};

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct ScrapeConfig {
    #[serde(default)]
    pub scrape_configs: Vec<ScrapeJob>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct ScrapeJob {
    pub job_name: String,
    #[serde(default)]
    pub scrape_interval: Option<String>,
    #[serde(default)]
    pub scrape_timeout: Option<String>,
    #[serde(default)]
    pub metrics_path: Option<String>,
    #[serde(default)]
    pub scheme: Option<String>,
    #[serde(default)]
    pub params: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub tenant: Option<String>,
    #[serde(default)]
    pub static_configs: Vec<StaticConfig>,
    #[serde(default)]
    pub relabel_configs: Vec<RelabelConfig>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct StaticConfig {
    #[serde(default)]
    pub targets: Vec<String>,
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct RelabelConfig {
    #[serde(default)]
    pub source_labels: Vec<String>,
    #[serde(default)]
    pub separator: Option<String>,
    #[serde(default)]
    pub target_label: Option<String>,
    #[serde(default)]
    pub regex: Option<String>,
    #[serde(default)]
    pub modulus: Option<u64>,
    #[serde(default)]
    pub replacement: Option<String>,
    #[serde(default)]
    pub action: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct ScrapeReport {
    pub jobs: usize,
    pub targets: usize,
    pub up: usize,
    pub down: usize,
    pub samples: usize,
    pub errors: Vec<String>,
}

pub fn config_path() -> PathBuf {
    std::env::var("SCRAPE_CONFIG")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("config/scrape.yaml"))
}

pub fn load_config() -> Result<ScrapeConfig, String> {
    let path = config_path();
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(ScrapeConfig::default());
        }
        Err(error) => return Err(format!("read {}: {error}", path.display())),
    };
    serde_yaml::from_str(&text).map_err(|error| format!("parse {}: {error}", path.display()))
}

fn is_due(last_ms: i64, now_ms: i64, interval_ms: i64) -> bool {
    last_ms == i64::MIN || now_ms.saturating_sub(last_ms) >= interval_ms
}

fn interval_ms(job: &ScrapeJob) -> i64 {
    job.scrape_interval
        .as_deref()
        .and_then(parse_duration_ms)
        .unwrap_or(15_000)
        .max(1_000)
}

fn timeout_ms(job: &ScrapeJob) -> i64 {
    job.scrape_timeout
        .as_deref()
        .and_then(parse_duration_ms)
        .unwrap_or(10_000)
        .max(100)
}

fn last_scrapes() -> &'static Mutex<HashMap<String, i64>> {
    static LAST: OnceLock<Mutex<HashMap<String, i64>>> = OnceLock::new();
    LAST.get_or_init(|| Mutex::new(HashMap::new()))
}

fn anchored(pattern: &str) -> Result<Regex, String> {
    Regex::new(&format!("^(?:{pattern})$")).map_err(|error| format!("invalid relabel regex: {error}"))
}

fn expand_replacement(template: &str, regex: &Regex, value: &str) -> String {
    let Some(captures) = regex.captures(value) else {
        return template.to_string();
    };
    let mut out = String::new();
    let chars: Vec<char> = template.chars().collect();
    let mut index = 0usize;
    while index < chars.len() {
        if chars[index] == '$' && index + 1 < chars.len() {
            if chars[index + 1] == '$' {
                out.push('$');
                index += 2;
                continue;
            }
            if chars[index + 1] == '{' {
                let mut end = index + 2;
                let mut name = String::new();
                while end < chars.len() && chars[end] != '}' {
                    name.push(chars[end]);
                    end += 1;
                }
                if end < chars.len() {
                    let group: usize = name.parse().unwrap_or(0);
                    if let Some(matched) = captures.get(group) {
                        out.push_str(matched.as_str());
                    }
                    index = end + 1;
                    continue;
                }
            }
            let mut end = index + 1;
            while end < chars.len() && chars[end].is_ascii_digit() {
                end += 1;
            }
            if end > index + 1 {
                let group: usize = chars[index + 1..end].iter().collect::<String>().parse().unwrap_or(0);
                if let Some(matched) = captures.get(group) {
                    out.push_str(matched.as_str());
                }
                index = end;
                continue;
            }
        }
        out.push(chars[index]);
        index += 1;
    }
    out
}

/// Apply Prometheus-style relabeling to a label set. A `drop` action removes
/// the target by returning `None`.
pub fn relabel(mut labels: LabelSet, configs: &[RelabelConfig]) -> Result<Option<LabelSet>, String> {
    for config in configs {
        let action = config.action.as_deref().unwrap_or("replace").to_ascii_lowercase();
        let separator = config.separator.as_deref().unwrap_or(";");
        let joined = config
            .source_labels
            .iter()
            .map(|name| {
                labels
                    .iter()
                    .find(|(key, _)| key == name)
                    .map(|(_, value)| value.clone())
                    .unwrap_or_default()
            })
            .collect::<Vec<_>>()
            .join(separator);
        let regex = anchored(config.regex.as_deref().unwrap_or("(.*)"))?;
        match action.as_str() {
            "replace" => {
                let Some(target) = config.target_label.as_deref() else {
                    continue;
                };
                let replacement = config.replacement.as_deref().unwrap_or("$1");
                if regex.is_match(&joined) {
                    let value = expand_replacement(replacement, &regex, &joined);
                    labels.retain(|(key, _)| key != target);
                    if !value.is_empty() {
                        labels.push((target.to_string(), value));
                    }
                }
            }
            "keep" => {
                if !regex.is_match(&joined) {
                    return Ok(None);
                }
            }
            "drop" => {
                if regex.is_match(&joined) {
                    return Ok(None);
                }
            }
            "labelmap" => {
                let mut added = Vec::new();
                for (key, value) in &labels {
                    if regex.is_match(key) {
                        added.push((expand_replacement("$1", &regex, key), value.clone()));
                    }
                }
                labels.extend(added);
            }
            "labeldrop" => {
                labels.retain(|(key, _)| !regex.is_match(key));
            }
            "labelkeep" => {
                labels.retain(|(key, _)| regex.is_match(key));
            }
            "hashmod" => {
                let Some(target) = config.target_label.as_deref() else {
                    continue;
                };
                let modulus = config.modulus.unwrap_or(1).max(1);
                let hash = xxhash_rust::xxh3::xxh3_64(joined.as_bytes()) % modulus;
                labels.retain(|(key, _)| key != target);
                labels.push((target.to_string(), hash.to_string()));
            }
            "lowercase" => {
                let Some(target) = config.target_label.as_deref() else {
                    continue;
                };
                labels.retain(|(key, _)| key != target);
                if !joined.is_empty() {
                    labels.push((target.to_string(), joined.to_lowercase()));
                }
            }
            "uppercase" => {
                let Some(target) = config.target_label.as_deref() else {
                    continue;
                };
                labels.retain(|(key, _)| key != target);
                if !joined.is_empty() {
                    labels.push((target.to_string(), joined.to_uppercase()));
                }
            }
            other => return Err(format!("unsupported relabel action {other:?}")),
        }
    }
    labels.sort();
    Ok(Some(labels))
}

fn target_labels(job: &ScrapeJob, target: &str, static_labels: &BTreeMap<String, String>) -> LabelSet {
    let mut labels: LabelSet = vec![
        ("__address__".to_string(), target.to_string()),
        (
            "__scheme__".to_string(),
            job.scheme.clone().unwrap_or_else(|| "http".to_string()),
        ),
        (
            "__metrics_path__".to_string(),
            job.metrics_path.clone().unwrap_or_else(|| "/metrics".to_string()),
        ),
        ("job".to_string(), job.job_name.clone()),
    ];
    for (key, value) in static_labels {
        labels.retain(|(existing, _)| existing != key);
        labels.push((key.clone(), value.clone()));
    }
    labels
}

/// Reject scrape targets that point at loopback/private/link-local addresses
/// unless `SCRAPE_ALLOW_PRIVATE=true` is set (SSRF guard).
pub fn check_target_allowed(address: &str, scheme: &str) -> Result<(), String> {
    if scheme != "http" && scheme != "https" {
        return Err(format!("unsupported scrape scheme {scheme:?}"));
    }
    if std::env::var("SCRAPE_ALLOW_PRIVATE")
        .map(|value| matches!(value.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
        .unwrap_or(false)
    {
        return Ok(());
    }
    let host = if let Some(rest) = address.strip_prefix('[') {
        rest.split(']').next().unwrap_or(rest).to_string()
    } else if address.matches(':').count() == 1 {
        address
            .rsplit_once(':')
            .map(|(host, _)| host)
            .unwrap_or(address)
            .to_string()
    } else {
        address.to_string()
    };
    let host = host.trim().to_ascii_lowercase();
    if host == "localhost" || host.ends_with(".localhost") || host == "metadata.google.internal" {
        return Err(format!("scrape target {address} blocked by SSRF guard (localhost)"));
    }
    let mut addresses: Vec<std::net::IpAddr> = Vec::new();
    if let Ok(ip) = host.parse::<std::net::IpAddr>() {
        addresses.push(ip);
    } else {
        let lookup_host = if address.contains(':') && !address.starts_with('[') {
            address.to_string()
        } else {
            format!("{host}:80")
        };
        if let Ok(resolved) = std::net::ToSocketAddrs::to_socket_addrs(&lookup_host) {
            for socket in resolved {
                addresses.push(socket.ip());
            }
        }
    }
    for ip in addresses {
        let blocked = match ip {
            std::net::IpAddr::V4(v4) => {
                let o = v4.octets();
                v4.is_loopback()
                    || v4.is_private()
                    || v4.is_link_local()
                    || v4.is_unspecified()
                    || v4.is_broadcast()
                    || v4.is_multicast()
                    || o[0] == 0
                    || (o[0] == 100 && (o[1] & 0xc0) == 64)
            }
            std::net::IpAddr::V6(v6) => {
                v6.is_loopback()
                    || v6.is_unspecified()
                    || v6.is_multicast()
                    || (v6.segments()[0] & 0xfe00) == 0xfc00
                    || (v6.segments()[0] & 0xffc0) == 0xfe80
                    || v6
                        .to_ipv4_mapped()
                        .map(|v4| {
                            let o = v4.octets();
                            v4.is_loopback()
                                || v4.is_private()
                                || v4.is_link_local()
                                || v4.is_unspecified()
                                || v4.is_broadcast()
                                || v4.is_multicast()
                                || o[0] == 0
                                || (o[0] == 100 && (o[1] & 0xc0) == 64)
                        })
                        .unwrap_or(false)
            }
        };
        if blocked {
            return Err(format!(
                "scrape target {address} blocked by SSRF guard (private address {ip})"
            ));
        }
    }
    Ok(())
}

async fn scrape_target(
    job: &ScrapeJob,
    target: &str,
    static_labels: &BTreeMap<String, String>,
) -> Result<(bool, usize, String), String> {
    let raw = target_labels(job, target, static_labels);
    let relabeled = match relabel(raw, &job.relabel_configs)? {
        Some(labels) => labels,
        None => return Ok((false, 0, String::new())),
    };
    let get = |name: &str| {
        relabeled
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.clone())
    };
    let address = get("__address__").unwrap_or_else(|| target.to_string());
    let scheme = get("__scheme__").unwrap_or_else(|| "http".to_string());
    let path = get("__metrics_path__").unwrap_or_else(|| "/metrics".to_string());
    let mut url = format!("{scheme}://{address}{path}");
    if !job.params.is_empty() {
        let query: Vec<String> = job
            .params
            .iter()
            .flat_map(|(key, values)| values.iter().map(move |value| format!("{key}={value}")))
            .collect();
        url.push('?');
        url.push_str(&query.join("&"));
    }
    let base_labels: LabelSet = relabeled
        .into_iter()
        .filter(|(key, _)| !key.starts_with("__"))
        .collect();
    if let Err(error) = check_target_allowed(&address, &scheme) {
        return Ok((false, 0, error));
    }
    let started = std::time::Instant::now();
    let result = laravel::http::client::get(&url)
        .timeout(std::time::Duration::from_millis(timeout_ms(job) as u64))
        .await;
    let duration = started.elapsed().as_secs_f64();
    let now_ms = chrono::Utc::now().timestamp_millis();
    match result {
        Ok(response) if response.successful() => {
            let text = response.text().to_string();
            let samples = crate::ingest::exposition::parse(&text).map_err(|error| format!("{url}: {error}"))?;
            let mut count = samples.len();
            let mut merged: Vec<(LabelSet, f64, Option<i64>)> = samples
                .into_iter()
                .map(|sample| {
                    let mut labels = sample.labels;
                    labels.extend(base_labels.clone());
                    (labels, sample.value, sample.timestamp_ms)
                })
                .collect();
            merged.push((with_metric(&base_labels, "up"), 1.0, Some(now_ms)));
            merged.push((
                with_metric(&base_labels, "scrape_duration_seconds"),
                duration,
                Some(now_ms),
            ));
            merged.push((
                with_metric(&base_labels, "scrape_samples_scraped"),
                count as f64,
                Some(now_ms),
            ));
            count += 3;
            ingest(job, merged, now_ms)?;
            Ok((true, count, String::new()))
        }
        Ok(response) => {
            let status = response.status();
            let merged = vec![
                (with_metric(&base_labels, "up"), 0.0, Some(now_ms)),
                (
                    with_metric(&base_labels, "scrape_duration_seconds"),
                    duration,
                    Some(now_ms),
                ),
            ];
            ingest(job, merged, now_ms)?;
            Ok((false, 0, format!("{url}: HTTP {status}")))
        }
        Err(error) => {
            let merged = vec![
                (with_metric(&base_labels, "up"), 0.0, Some(now_ms)),
                (
                    with_metric(&base_labels, "scrape_duration_seconds"),
                    duration,
                    Some(now_ms),
                ),
            ];
            ingest(job, merged, now_ms)?;
            Ok((false, 0, format!("{url}: {error}")))
        }
    }
}

fn with_metric(base: &LabelSet, name: &str) -> LabelSet {
    let mut labels = base.clone();
    labels.push(("__name__".to_string(), name.to_string()));
    canonicalize(labels)
}

fn ingest(job: &ScrapeJob, samples: Vec<(LabelSet, f64, Option<i64>)>, now_ms: i64) -> Result<(), String> {
    let tenant = job.tenant.clone().unwrap_or_else(|| "default".to_string());
    let tsdb = crate::tsdb::for_tenant(&tenant)?;
    for (labels, samples) in crate::ingest::pipeline::group_samples(samples, now_ms) {
        tsdb.append(labels, &samples)?;
    }
    Ok(())
}

/// Scrape every due target. With `force`, ignore the per-target interval.
pub async fn scrape_all(force: bool) -> Result<ScrapeReport, String> {
    let config = load_config()?;
    let mut report = ScrapeReport {
        jobs: config.scrape_configs.len(),
        ..Default::default()
    };
    let now_ms = chrono::Utc::now().timestamp_millis();
    for job in &config.scrape_configs {
        let interval = interval_ms(job);
        for static_config in &job.static_configs {
            for target in &static_config.targets {
                let key = format!("{}/{}", job.job_name, target);
                if !force {
                    let last = last_scrapes()
                        .lock()
                        .ok()
                        .and_then(|map| map.get(&key).copied())
                        .unwrap_or(i64::MIN);
                    if !is_due(last, now_ms, interval) {
                        continue;
                    }
                }
                if let Ok(mut map) = last_scrapes().lock() {
                    map.insert(key, now_ms);
                }
                report.targets += 1;
                match scrape_target(job, target, &static_config.labels).await {
                    Ok((true, count, _)) => {
                        report.up += 1;
                        report.samples += count;
                    }
                    Ok((false, _, error)) => {
                        report.down += 1;
                        if !error.is_empty() {
                            report.errors.push(error);
                        }
                    }
                    Err(error) => {
                        report.down += 1;
                        report.errors.push(error);
                    }
                }
            }
        }
    }
    for tenant in configured_tenants() {
        if let Ok(tsdb) = crate::tsdb::for_tenant(&tenant) {
            let _ = crate::http::handlers::tiering::after_write(&tenant, &tsdb).await;
        }
    }
    Ok(report)
}

/// Tenant slugs referenced by the scrape config (for tiering after a scrape).
pub fn configured_tenants() -> Vec<String> {
    let Ok(config) = load_config() else { return Vec::new() };
    let mut tenants: Vec<String> = config
        .scrape_configs
        .into_iter()
        .map(|job| job.tenant.unwrap_or_else(|| "default".to_string()))
        .collect();
    tenants.sort();
    tenants.dedup();
    tenants
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_scrape_is_due_and_interval_is_enforced() {
        assert!(is_due(i64::MIN, 1_000, 15_000));
        assert!(!is_due(990_000, 1_000_000, 15_000));
        assert!(is_due(985_000, 1_000_000, 15_000));
    }

    #[test]
    fn blocks_private_and_loopback_targets() {
        assert!(check_target_allowed("127.0.0.1:8080", "http").is_err());
        assert!(check_target_allowed("localhost:8080", "http").is_err());
        assert!(check_target_allowed("10.0.0.5:9100", "http").is_err());
        assert!(check_target_allowed("169.254.169.254:80", "http").is_err());
        assert!(check_target_allowed("[::1]:8080", "http").is_err());
        assert!(check_target_allowed("93.184.216.34:9100", "http").is_ok());
        assert!(check_target_allowed("93.184.216.34:9100", "ftp").is_err());
    }
}
