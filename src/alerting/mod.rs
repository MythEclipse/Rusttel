use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::query::promql::eval::{Value, eval_query};
use crate::tsdb::Tsdb;
use crate::tsdb::labels::canonicalize;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AlertRuleSpec {
    pub name: String,
    pub query: String,
    pub for_seconds: i64,
    #[serde(default)]
    pub keep_firing_for_seconds: i64,
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
    #[serde(default)]
    pub annotations: BTreeMap<String, String>,
    #[serde(default = "default_enabled")]
    pub enabled: bool,
}

fn default_enabled() -> bool {
    true
}

impl AlertRuleSpec {
    pub fn from_rule(rule: &crate::models::AlertRule) -> Self {
        let labels: BTreeMap<String, String> = serde_json::from_value(rule.labels.clone()).unwrap_or_default();
        let annotations: BTreeMap<String, String> =
            serde_json::from_value(rule.annotations.clone()).unwrap_or_default();
        Self {
            name: rule.name.clone(),
            query: rule.promql.clone(),
            for_seconds: rule.for_seconds,
            keep_firing_for_seconds: rule.keep_firing_for_seconds,
            labels,
            annotations,
            enabled: rule.enabled,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AlertState {
    Pending,
    Firing,
}

#[derive(Clone, Debug, Serialize)]
pub struct AlertInstance {
    pub rule: String,
    pub labels: BTreeMap<String, String>,
    pub annotations: BTreeMap<String, String>,
    pub state: AlertState,
    pub active_since_ms: i64,
    pub value: f64,
}

#[derive(Clone, Debug, Serialize)]
pub struct AlertNotification {
    pub status: String,
    pub fingerprint: String,
    pub labels: BTreeMap<String, String>,
    pub annotations: BTreeMap<String, String>,
    pub starts_at_ms: i64,
    pub ends_at_ms: i64,
    pub value: f64,
}

struct ActiveAlert {
    rule: String,
    labels: BTreeMap<String, String>,
    annotations: BTreeMap<String, String>,
    state: AlertState,
    active_since_ms: i64,
    last_active_ms: i64,
    value: f64,
}

/// Evaluates alert rules against a TSDB and tracks pending/firing state.
pub struct AlertManager {
    active: Mutex<HashMap<String, ActiveAlert>>,
    notified: Mutex<HashMap<String, String>>,
    outbox: Mutex<Vec<AlertNotification>>,
}

impl Default for AlertManager {
    fn default() -> Self {
        Self::new()
    }
}

impl AlertManager {
    pub fn new() -> Self {
        Self {
            active: Mutex::new(HashMap::new()),
            notified: Mutex::new(HashMap::new()),
            outbox: Mutex::new(Vec::new()),
        }
    }

    /// Evaluate a rule at `now_ms`. Returns the currently active instances and
    /// the keys that resolved since the previous evaluation.
    pub fn evaluate(
        &self,
        tsdb: &Tsdb,
        rule: &AlertRuleSpec,
        now_ms: i64,
    ) -> Result<(Vec<AlertInstance>, Vec<AlertInstance>), String> {
        let mut current = Vec::new();
        if rule.enabled {
            match eval_query(tsdb, &rule.query, now_ms)? {
                Value::Vector(vector) => {
                    for sample in vector {
                        let mut labels: BTreeMap<String, String> = BTreeMap::new();
                        labels.insert("alertname".to_string(), rule.name.clone());
                        for (name, value) in &sample.labels {
                            if name != "__name__" {
                                labels.insert(name.clone(), value.clone());
                            }
                        }
                        for (name, value) in &rule.labels {
                            labels.insert(name.clone(), value.clone());
                        }
                        current.push((labels, sample.value));
                    }
                }
                Value::Scalar(value) => {
                    let mut labels = rule.labels.clone();
                    labels.insert("alertname".to_string(), rule.name.clone());
                    current.push((labels, value));
                }
                _ => {}
            }
        }

        let mut active = self.active.lock().map_err(|_| "alert state poisoned".to_string())?;
        let mut notified = self.notified.lock().map_err(|_| "alert state poisoned".to_string())?;
        let mut outbox = self.outbox.lock().map_err(|_| "alert state poisoned".to_string())?;
        let mut instances = Vec::new();
        let mut seen = Vec::new();
        for (labels, value) in current {
            let key = alert_key(&rule.name, &labels);
            seen.push(key.clone());
            let entry = active.entry(key.clone()).or_insert_with(|| ActiveAlert {
                rule: rule.name.clone(),
                labels: labels.clone(),
                annotations: rule.annotations.clone(),
                state: AlertState::Pending,
                active_since_ms: now_ms,
                last_active_ms: now_ms,
                value,
            });
            entry.value = value;
            entry.last_active_ms = now_ms;
            entry.annotations = rule.annotations.clone();
            if entry.state == AlertState::Pending && now_ms - entry.active_since_ms >= rule.for_seconds * 1000 {
                entry.state = AlertState::Firing;
            }
            if entry.state == AlertState::Firing && notified.get(&key).map(String::as_str) != Some("firing") {
                notified.insert(key.clone(), "firing".to_string());
                outbox.push(AlertNotification {
                    status: "firing".to_string(),
                    fingerprint: fingerprint(&key),
                    labels: entry.labels.clone(),
                    annotations: entry.annotations.clone(),
                    starts_at_ms: entry.active_since_ms,
                    ends_at_ms: now_ms,
                    value: entry.value,
                });
            }
            instances.push(AlertInstance {
                rule: entry.rule.clone(),
                labels: entry.labels.clone(),
                annotations: entry.annotations.clone(),
                state: entry.state,
                active_since_ms: entry.active_since_ms,
                value: entry.value,
            });
        }

        let prefix = format!("{}\u{0}", rule.name);
        let mut resolved = Vec::new();
        let stale: Vec<String> = active
            .keys()
            .filter(|key| key.starts_with(&prefix) && !seen.contains(key))
            .cloned()
            .collect();
        for key in stale {
            let keep_firing = active.get(&key).is_some_and(|entry| {
                entry.state == AlertState::Firing
                    && rule.keep_firing_for_seconds > 0
                    && now_ms - entry.last_active_ms < rule.keep_firing_for_seconds * 1000
            });
            if keep_firing {
                if let Some(entry) = active.get(&key) {
                    instances.push(AlertInstance {
                        rule: entry.rule.clone(),
                        labels: entry.labels.clone(),
                        annotations: entry.annotations.clone(),
                        state: entry.state,
                        active_since_ms: entry.active_since_ms,
                        value: entry.value,
                    });
                }
                continue;
            }
            if let Some(entry) = active.remove(&key) {
                let was_firing = entry.state == AlertState::Firing;
                if was_firing {
                    notified.remove(&key);
                    outbox.push(AlertNotification {
                        status: "resolved".to_string(),
                        fingerprint: fingerprint(&key),
                        labels: entry.labels.clone(),
                        annotations: entry.annotations.clone(),
                        starts_at_ms: entry.active_since_ms,
                        ends_at_ms: now_ms,
                        value: entry.value,
                    });
                }
                resolved.push(AlertInstance {
                    rule: entry.rule,
                    labels: entry.labels,
                    annotations: entry.annotations,
                    state: entry.state,
                    active_since_ms: entry.active_since_ms,
                    value: entry.value,
                });
            }
        }
        drop(active);
        drop(notified);
        drop(outbox);

        write_alerts_series(tsdb, rule, &instances, now_ms);
        Ok((instances, resolved))
    }

    pub fn active(&self) -> Vec<AlertInstance> {
        self.active
            .lock()
            .map(|active| {
                active
                    .values()
                    .map(|entry| AlertInstance {
                        rule: entry.rule.clone(),
                        labels: entry.labels.clone(),
                        annotations: entry.annotations.clone(),
                        state: entry.state,
                        active_since_ms: entry.active_since_ms,
                        value: entry.value,
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Drain queued firing/resolved transitions and POST them to
    /// `ALERT_WEBHOOK_URL` as an Alertmanager-style payload.
    pub async fn send_notifications(&self) -> Result<usize, String> {
        self.send_notifications_with_project(None).await
    }

    pub async fn send_notifications_with_project(&self, project_id: Option<u64>) -> Result<usize, String> {
        let notifications: Vec<AlertNotification> = {
            let mut outbox = self.outbox.lock().map_err(|_| "alert state poisoned".to_string())?;
            std::mem::take(&mut *outbox)
        };
        if notifications.is_empty() {
            return Ok(0);
        }
        let now_ms = chrono::Utc::now().timestamp_millis();
        let mut unsilenced: Vec<AlertNotification> = Vec::with_capacity(notifications.len());
        for notification in notifications {
            if let Some(pid) = project_id
                && let Ok(silences) =
                    crate::http::handlers::silences::active_silence_ids(pid, &notification.labels, now_ms).await
                && !silences.is_empty()
            {
                continue;
            }
            unsilenced.push(notification);
        }
        if unsilenced.is_empty() {
            return Ok(0);
        }
        let mut urls: Vec<String> = Vec::new();
        if let Ok(url) = std::env::var("ALERT_WEBHOOK_URL")
            && !url.trim().is_empty()
        {
            urls.push(url.trim().to_string());
        }
        if let Ok(list) = std::env::var("ALERT_WEBHOOK_URLS") {
            for url in list.split(',') {
                let url = url.trim();
                if !url.is_empty() && !urls.iter().any(|existing| existing == url) {
                    urls.push(url.to_string());
                }
            }
        }
        if urls.is_empty() {
            return Ok(0);
        }
        let has_firing = unsilenced.iter().any(|n| n.status == "firing");
        let top_status = if has_firing { "firing" } else { "resolved" };
        let alerts: Vec<serde_json::Value> = unsilenced
            .iter()
            .map(|notification| {
                serde_json::json!({
                    "status": notification.status,
                    "labels": notification.labels,
                    "annotations": notification.annotations,
                    "startsAt": iso(notification.starts_at_ms),
                    "endsAt": iso(notification.ends_at_ms),
                    "generatorURL": "",
                    "fingerprint": notification.fingerprint,
                    "value": notification.value.to_string(),
                })
            })
            .collect();
        let payload = serde_json::json!({
            "version": "4",
            "groupKey": "{}",
            "status": top_status,
            "receiver": "webhook",
            "groupLabels": {},
            "commonLabels": {},
            "commonAnnotations": {},
            "externalURL": "",
            "alerts": alerts,
        });
        let mut delivered = 0usize;
        let mut errors: Vec<String> = Vec::new();
        for url in &urls {
            match laravel::http::client::post(url)
                .json(&payload)
                .timeout(std::time::Duration::from_secs(10))
                .await
            {
                Ok(response) if response.successful() => delivered += unsilenced.len(),
                Ok(response) => errors.push(format!("{url}: HTTP {}", response.status())),
                Err(error) => errors.push(format!("{url}: {error}")),
            }
        }
        if !errors.is_empty() && delivered == 0 {
            if let Ok(mut outbox) = self.outbox.lock() {
                outbox.extend(unsilenced);
            }
            return Err(format!("alert webhook failed: {}", errors.join("; ")));
        }
        Ok(delivered)
    }
}

fn iso(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms)
        .map(|dt| dt.to_rfc3339())
        .unwrap_or_default()
}

fn fingerprint(key: &str) -> String {
    format!("{:016x}", xxhash_rust::xxh3::xxh3_64(key.as_bytes()))
}

fn write_alerts_series(tsdb: &Tsdb, rule: &AlertRuleSpec, instances: &[AlertInstance], now_ms: i64) {
    for instance in instances {
        let state = match instance.state {
            AlertState::Pending => "pending",
            AlertState::Firing => "firing",
        };
        let mut labels: Vec<(String, String)> = vec![
            ("__name__".to_string(), "ALERTS".to_string()),
            ("alertstate".to_string(), state.to_string()),
        ];
        for (name, value) in &instance.labels {
            labels.push((name.clone(), value.clone()));
        }
        let labels = canonicalize(labels);
        let _ = tsdb.append(labels, &[(now_ms, 1.0)]);

        let mut for_labels: Vec<(String, String)> = vec![("__name__".to_string(), "ALERTS_FOR_STATE".to_string())];
        for (name, value) in &instance.labels {
            for_labels.push((name.clone(), value.clone()));
        }
        let for_labels = canonicalize(for_labels);
        let _ = tsdb.append(for_labels, &[(now_ms, instance.active_since_ms as f64 / 1000.0)]);
    }
    // Record that the rule was evaluated with no active series.
    if instances.is_empty() {
        let labels = canonicalize(vec![
            ("__name__".to_string(), "ALERTS".to_string()),
            ("alertname".to_string(), rule.name.clone()),
            ("alertstate".to_string(), "inactive".to_string()),
        ]);
        let _ = tsdb.append(labels, &[(now_ms, 0.0)]);
    }
}

fn alert_key(rule: &str, labels: &BTreeMap<String, String>) -> String {
    let mut parts: Vec<String> = labels.iter().map(|(name, value)| format!("{name}={value}")).collect();
    parts.sort();
    format!("{rule}\u{0}{}", parts.join(","))
}

fn registry() -> &'static Mutex<HashMap<String, std::sync::Arc<AlertManager>>> {
    static REGISTRY: std::sync::OnceLock<Mutex<HashMap<String, std::sync::Arc<AlertManager>>>> =
        std::sync::OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn for_tenant(tenant: &str) -> std::sync::Arc<AlertManager> {
    let mut map = registry().lock().expect("alert registry poisoned");
    map.entry(tenant.to_string())
        .or_insert_with(|| std::sync::Arc::new(AlertManager::new()))
        .clone()
}

/// Evaluate every enabled rule stored for a project and dispatch webhook
/// notifications. Used by the scheduler and console commands.
pub async fn evaluate_project(project: &crate::models::Project) -> Result<usize, String> {
    let rules = crate::models::AlertRule::query()
        .filter(crate::models::AlertRule::project_id.eq(project.id))
        .filter(crate::models::AlertRule::enabled.eq(true))
        .get()
        .await
        .map_err(|error| error.to_string())?;
    let tsdb = crate::tsdb::for_tenant(&project.slug)?;
    if let Err(error) = crate::http::handlers::tiering::prefetch(&project.slug, &tsdb, 0, i64::MAX).await {
        eprintln!("alert prefetch failed for {}: {error}", project.slug);
    }
    let manager = for_tenant(&project.slug);
    let now_ms = chrono::Utc::now().timestamp_millis();
    let mut evaluated = 0usize;
    for rule in &rules {
        let spec = AlertRuleSpec::from_rule(rule);
        if rule.kind == "record" {
            let Some(metric) = rule.record.as_deref().filter(|name| !name.is_empty()) else {
                continue;
            };
            match eval_query(&tsdb, &spec.query, now_ms) {
                Ok(Value::Vector(vector)) => {
                    for sample in vector {
                        let mut labels: Vec<(String, String)> = sample
                            .labels
                            .iter()
                            .filter(|(name, _)| name != "__name__")
                            .map(|(name, value)| (name.clone(), value.clone()))
                            .collect();
                        for (name, value) in &spec.labels {
                            labels.push((name.clone(), value.clone()));
                        }
                        labels.push(("__name__".to_string(), metric.to_string()));
                        let _ = tsdb.append(canonicalize(labels), &[(now_ms, sample.value)]);
                    }
                    evaluated += 1;
                }
                Ok(Value::Scalar(value)) => {
                    let mut labels: Vec<(String, String)> = vec![("__name__".to_string(), metric.to_string())];
                    for (name, v) in &spec.labels {
                        labels.push((name.clone(), v.clone()));
                    }
                    let _ = tsdb.append(canonicalize(labels), &[(now_ms, value)]);
                    evaluated += 1;
                }
                Ok(_) => {}
                Err(error) => {
                    eprintln!("recording rule {} eval failed: {error}", rule.name);
                }
            }
            continue;
        }
        manager.evaluate(&tsdb, &spec, now_ms)?;
        evaluated += 1;
    }
    manager.send_notifications_with_project(Some(project.id)).await?;
    Ok(evaluated)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pending_then_firing_then_resolved() {
        let dir = std::env::temp_dir().join(format!("rusttel-alert-{}", ulid::Ulid::generate()));
        std::fs::create_dir_all(&dir).unwrap();
        let tsdb = Tsdb::open(&dir, "t").unwrap();
        let labels = vec![
            ("__name__".to_string(), "up".to_string()),
            ("job".to_string(), "api".to_string()),
        ];
        tsdb.append(labels, &[(0, 0.0)]).unwrap();
        let manager = AlertManager::new();
        let rule = AlertRuleSpec {
            name: "Down".into(),
            query: "up == 0".into(),
            for_seconds: 60,
            keep_firing_for_seconds: 0,
            labels: BTreeMap::new(),
            annotations: BTreeMap::new(),
            enabled: true,
        };
        let (active, _) = manager.evaluate(&tsdb, &rule, 1000).unwrap();
        assert_eq!(active.len(), 1);
        assert_eq!(active[0].state, AlertState::Pending);
        let (active, _) = manager.evaluate(&tsdb, &rule, 62_000).unwrap();
        assert_eq!(active[0].state, AlertState::Firing);
        let (active, _) = manager.evaluate(&tsdb, &rule, 63_000).unwrap();
        assert_eq!(active[0].state, AlertState::Firing);
        // A rule that matches nothing resolves the alert.
        let quiet = AlertRuleSpec {
            query: "up == 5".into(),
            ..rule.clone()
        };
        let (active, resolved2) = manager.evaluate(&tsdb, &quiet, 64_000).unwrap();
        assert!(active.is_empty());
        assert_eq!(resolved2.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn keep_firing_for_holds_then_resolves() {
        let dir = std::env::temp_dir().join(format!("rusttel-alert-kff-{}", ulid::Ulid::generate()));
        std::fs::create_dir_all(&dir).unwrap();
        let tsdb = Tsdb::open(&dir, "t").unwrap();
        tsdb.append(vec![("__name__".to_string(), "up".to_string())], &[(0, 0.0)])
            .unwrap();
        let manager = AlertManager::new();
        let rule = AlertRuleSpec {
            name: "Down".into(),
            query: "up == 0".into(),
            for_seconds: 0,
            keep_firing_for_seconds: 30,
            labels: BTreeMap::new(),
            annotations: BTreeMap::new(),
            enabled: true,
        };
        let (active, _) = manager.evaluate(&tsdb, &rule, 1000).unwrap();
        assert_eq!(active[0].state, AlertState::Firing);
        let quiet = AlertRuleSpec {
            query: "up == 5".into(),
            ..rule.clone()
        };
        let (active, resolved) = manager.evaluate(&tsdb, &quiet, 10_000).unwrap();
        assert_eq!(active.len(), 1);
        assert!(resolved.is_empty());
        let (active, resolved) = manager.evaluate(&tsdb, &quiet, 40_000).unwrap();
        assert!(active.is_empty());
        assert_eq!(resolved.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
