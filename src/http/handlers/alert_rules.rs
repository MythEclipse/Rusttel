use std::collections::BTreeMap;

use laravel::http::{Request, Response};
use laravel::model::{create, update};
use laravel::prelude::*;
use serde::Deserialize;
use serde_json::json;

use crate::alerting::{AlertManager, AlertRuleSpec};
use crate::models::AlertRule;

use super::auth::resolve_project;
use super::telemetry_common::{bad_request, internal_error, parse_json};

#[derive(Deserialize)]
struct RuleInput {
    name: Option<String>,
    #[serde(alias = "query")]
    promql: Option<String>,
    for_seconds: Option<i64>,
    keep_firing_for_seconds: Option<i64>,
    kind: Option<String>,
    record: Option<String>,
    group_name: Option<String>,
    labels: Option<BTreeMap<String, String>>,
    annotations: Option<BTreeMap<String, String>>,
    enabled: Option<bool>,
}

fn serialize_rule(rule: &AlertRule) -> serde_json::Value {
    let mut value = serde_json::to_value(rule).unwrap_or_else(|_| json!({}));
    if let Some(obj) = value.as_object_mut() {
        obj.insert("query".to_string(), json!(rule.promql));
    }
    value
}

pub async fn index(request: Request) -> Response {
    let project = match resolve_project(&request).await {
        Ok(project) => project,
        Err(response) => return response,
    };
    match AlertRule::query()
        .filter(AlertRule::project_id.eq(project.id))
        .order_by(AlertRule::id.asc())
        .get()
        .await
    {
        Ok(rules) => {
            let data: Vec<serde_json::Value> = rules.iter().map(serialize_rule).collect();
            Json(json!({ "data": data })).into_response()
        }
        Err(error) => internal_error(error.to_string()),
    }
}

pub async fn store(request: Request) -> Response {
    let project = match resolve_project(&request).await {
        Ok(project) => project,
        Err(response) => return response,
    };
    let input: RuleInput = match parse_json(&request) {
        Ok(input) => input,
        Err(response) => return response,
    };
    let Some(name) = input.name.filter(|name| !name.trim().is_empty()) else {
        return bad_request("name is required");
    };
    let Some(promql) = input.promql.filter(|query| !query.trim().is_empty()) else {
        return bad_request("query is required");
    };
    if let Err(error) = crate::query::promql::parse(&promql) {
        return bad_request(format!("invalid PromQL query: {error}"));
    }
    let labels = serde_json::to_value(input.labels.unwrap_or_default()).unwrap_or_else(|_| json!({}));
    let annotations = serde_json::to_value(input.annotations.unwrap_or_default()).unwrap_or_else(|_| json!({}));
    let kind = input.kind.unwrap_or_else(|| "alert".to_string());
    if kind != "alert" && kind != "record" {
        return bad_request("kind must be alert or record");
    }
    if kind == "record" && input.record.as_deref().unwrap_or("").trim().is_empty() {
        return bad_request("record metric name is required for recording rules");
    }
    match create!(AlertRule {
        project_id: project.id,
        name,
        promql,
        for_seconds: input.for_seconds.unwrap_or(0),
        keep_firing_for_seconds: input.keep_firing_for_seconds.unwrap_or(0),
        labels,
        annotations,
        enabled: input.enabled.unwrap_or(true),
        kind,
        record: input.record,
        group_name: input.group_name.unwrap_or_else(|| "default".to_string()),
    })
    .await
    {
        Ok(rule) => (StatusCode::CREATED, Json(json!({ "data": serialize_rule(&rule) }))).into_response(),
        Err(error) => internal_error(error.to_string()),
    }
}

pub async fn show(Params(id): Params<String>, request: Request) -> Response {
    let project = match resolve_project(&request).await {
        Ok(project) => project,
        Err(response) => return response,
    };
    let Ok(id) = id.parse::<u64>() else {
        return bad_request("invalid rule id");
    };
    match AlertRule::find(id).await {
        Ok(Some(rule)) if rule.project_id == project.id => {
            Json(json!({ "data": serialize_rule(&rule) })).into_response()
        }
        Ok(_) => (StatusCode::NOT_FOUND, Json(json!({ "error": "rule not found" }))).into_response(),
        Err(error) => internal_error(error.to_string()),
    }
}

pub async fn update(Params(id): Params<String>, request: Request) -> Response {
    let project = match resolve_project(&request).await {
        Ok(project) => project,
        Err(response) => return response,
    };
    let Ok(id) = id.parse::<u64>() else {
        return bad_request("invalid rule id");
    };
    let input: RuleInput = match parse_json(&request) {
        Ok(input) => input,
        Err(response) => return response,
    };
    let mut rule = match AlertRule::find(id).await {
        Ok(Some(rule)) if rule.project_id == project.id => rule,
        Ok(_) => return (StatusCode::NOT_FOUND, Json(json!({ "error": "rule not found" }))).into_response(),
        Err(error) => return internal_error(error.to_string()),
    };
    let name = input.name.unwrap_or(rule.name.clone());
    let promql = match input.promql {
        Some(promql) => {
            if let Err(error) = crate::query::promql::parse(&promql) {
                return bad_request(format!("invalid PromQL query: {error}"));
            }
            promql
        }
        None => rule.promql.clone(),
    };
    let for_seconds = input.for_seconds.unwrap_or(rule.for_seconds);
    let keep_firing_for_seconds = input.keep_firing_for_seconds.unwrap_or(rule.keep_firing_for_seconds);
    let kind = input.kind.unwrap_or_else(|| rule.kind.clone());
    if kind != "alert" && kind != "record" {
        return bad_request("kind must be alert or record");
    }
    let record = input.record.or_else(|| rule.record.clone());
    if kind == "record" && record.as_deref().unwrap_or("").trim().is_empty() {
        return bad_request("record metric name is required for recording rules");
    }
    let group_name = input.group_name.unwrap_or_else(|| rule.group_name.clone());
    let labels = input
        .labels
        .map(|labels| serde_json::to_value(labels).unwrap_or_else(|_| json!({})))
        .unwrap_or_else(|| rule.labels.clone());
    let annotations = input
        .annotations
        .map(|annotations| serde_json::to_value(annotations).unwrap_or_else(|_| json!({})))
        .unwrap_or_else(|| rule.annotations.clone());
    let enabled = input.enabled.unwrap_or(rule.enabled);
    if let Err(error) = update!(rule {
        name,
        promql,
        for_seconds,
        keep_firing_for_seconds,
        labels,
        annotations,
        enabled,
        kind,
        record,
        group_name
    })
    .await
    {
        return internal_error(error.to_string());
    }
    match AlertRule::find(id).await {
        Ok(Some(rule)) => Json(json!({ "data": serialize_rule(&rule) })).into_response(),
        Ok(None) => (StatusCode::NOT_FOUND, Json(json!({ "error": "rule not found" }))).into_response(),
        Err(error) => internal_error(error.to_string()),
    }
}

pub async fn destroy(Params(id): Params<String>, request: Request) -> Response {
    let project = match resolve_project(&request).await {
        Ok(project) => project,
        Err(response) => return response,
    };
    let Ok(id) = id.parse::<u64>() else {
        return bad_request("invalid rule id");
    };
    match AlertRule::find(id).await {
        Ok(Some(rule)) if rule.project_id == project.id => match rule.delete().await {
            Ok(()) => StatusCode::NO_CONTENT.into_response(),
            Err(error) => internal_error(error.to_string()),
        },
        Ok(_) => (StatusCode::NOT_FOUND, Json(json!({ "error": "rule not found" }))).into_response(),
        Err(error) => internal_error(error.to_string()),
    }
}

fn rule_spec(rule: &AlertRule) -> AlertRuleSpec {
    AlertRuleSpec::from_rule(rule)
}

/// Evaluate all enabled rules for the project at the current time.
pub async fn evaluate(request: Request) -> Response {
    let project = match resolve_project(&request).await {
        Ok(project) => project,
        Err(response) => return response,
    };
    let rules = match AlertRule::query()
        .filter(AlertRule::project_id.eq(project.id) & AlertRule::enabled.eq(true))
        .get()
        .await
    {
        Ok(rules) => rules,
        Err(error) => return internal_error(error.to_string()),
    };
    let tsdb = match crate::tsdb::for_tenant(&project.slug) {
        Ok(tsdb) => tsdb,
        Err(error) => return internal_error(error),
    };
    if let Err(error) = super::tiering::prefetch(&project.slug, &tsdb, 0, i64::MAX).await {
        return internal_error(error);
    }
    let manager: std::sync::Arc<AlertManager> = crate::alerting::for_tenant(&project.slug);
    let now_ms = chrono::Utc::now().timestamp_millis();
    let mut active = Vec::new();
    let mut resolved = Vec::new();
    for rule in &rules {
        if rule.kind == "record" {
            let Some(record_name) = rule.record.as_deref().filter(|name| !name.trim().is_empty()) else {
                continue;
            };
            match crate::query::promql::eval_query(&tsdb, &rule.promql, now_ms) {
                Ok(crate::query::promql::Value::Vector(samples)) => {
                    for sample in samples {
                        let mut labels = sample.labels;
                        labels.retain(|(k, _)| k != "__name__");
                        labels.push(("__name__".to_string(), record_name.to_string()));
                        if let serde_json::Value::Object(map) = &rule.labels {
                            for (k, v) in map {
                                if let Some(s) = v.as_str() {
                                    labels.retain(|(existing, _)| existing != k);
                                    labels.push((k.clone(), s.to_string()));
                                }
                            }
                        }
                        let _ = tsdb.append(
                            crate::tsdb::labels::canonicalize(labels),
                            &[(now_ms, sample.value)],
                        );
                    }
                }
                Ok(crate::query::promql::Value::Scalar(value)) => {
                    let mut labels = vec![("__name__".to_string(), record_name.to_string())];
                    if let serde_json::Value::Object(map) = &rule.labels {
                        for (k, v) in map {
                            if let Some(s) = v.as_str() {
                                labels.retain(|(existing, _)| existing != k);
                                labels.push((k.clone(), s.to_string()));
                            }
                        }
                    }
                    let _ = tsdb.append(crate::tsdb::labels::canonicalize(labels), &[(now_ms, value)]);
                }
                Ok(_) => {}
                Err(error) => return bad_request(format!("recording rule {}: {error}", rule.name)),
            }
            continue;
        }
        let spec = rule_spec(rule);
        match manager.evaluate(&tsdb, &spec, now_ms) {
            Ok((instances, resolved_instances)) => {
                active.extend(instances);
                resolved.extend(resolved_instances);
            }
            Err(error) => return bad_request(format!("rule {}: {error}", rule.name)),
        }
    }
    if let Err(error) = manager.send_notifications_with_project(Some(project.id)).await {
        return internal_error(error);
    }
    Json(json!({ "data": { "active": active, "resolved": resolved } })).into_response()
}

pub async fn active_alerts(request: Request) -> Response {
    let project = match resolve_project(&request).await {
        Ok(project) => project,
        Err(response) => return response,
    };
    let manager = crate::alerting::for_tenant(&project.slug);
    let alerts = manager.active();
    let now_ms = chrono::Utc::now().timestamp_millis();
    let mut data: Vec<serde_json::Value> = Vec::new();
    for alert in alerts {
        let starts_at = chrono::DateTime::from_timestamp_millis(alert.active_since_ms)
            .map(|dt| dt.to_rfc3339())
            .unwrap_or_default();
        let silenced_by = match super::silences::active_silence_ids(project.id, &alert.labels, now_ms).await {
            Ok(ids) => ids,
            Err(error) => return internal_error(error),
        };
        let state = if !silenced_by.is_empty() {
            "suppressed"
        } else if alert.state == crate::alerting::AlertState::Firing {
            "active"
        } else {
            "pending"
        };
        data.push(json!({
            "labels": alert.labels,
            "annotations": alert.annotations,
            "startsAt": starts_at,
            "endsAt": chrono::Utc::now().to_rfc3339(),
            "generatorURL": "",
            "status": {
                "state": state,
                "silencedBy": silenced_by,
                "inhibitedBy": [],
            },
            "value": alert.value.to_string(),
        }));
    }
    Json(json!(data)).into_response()
}
