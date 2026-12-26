use std::collections::BTreeSet;

use laravel::http::{Request, Response};
use laravel::model::{create, update};
use laravel::prelude::*;
use serde::Deserialize;
use serde_json::json;

use crate::models::Dashboard;

use super::auth::resolve_project;
use super::telemetry_common::{bad_request, internal_error, parse_json, tenant_of};

pub const AUTO_DASHBOARD_UID: &str = "auto-all-stats";
const AUTO_DASHBOARD_TITLE: &str = "All stats (auto)";

#[derive(Deserialize)]
struct DashboardInput {
    title: Option<String>,
    uid: Option<String>,
    panels: Option<serde_json::Value>,
    variables: Option<serde_json::Value>,
    folder: Option<String>,
    tags: Option<serde_json::Value>,
}

pub async fn index(request: Request) -> Response {
    let project = match resolve_project(&request).await {
        Ok(project) => project,
        Err(response) => return response,
    };
    match Dashboard::query()
        .filter(Dashboard::project_id.eq(project.id))
        .order_by(Dashboard::id.asc())
        .get()
        .await
    {
        Ok(dashboards) => Json(json!({ "data": dashboards })).into_response(),
        Err(error) => internal_error(error.to_string()),
    }
}

pub async fn store(request: Request) -> Response {
    let project = match resolve_project(&request).await {
        Ok(project) => project,
        Err(response) => return response,
    };
    let input: DashboardInput = match parse_json(&request) {
        Ok(input) => input,
        Err(response) => return response,
    };
    let Some(title) = input.title.filter(|title| !title.trim().is_empty()) else {
        return bad_request("title is required");
    };
    let uid = input
        .uid
        .filter(|uid| !uid.trim().is_empty())
        .unwrap_or_else(|| ulid::Ulid::generate().to_string().to_lowercase());
    if let Ok(Some(_)) = Dashboard::query()
        .filter(Dashboard::project_id.eq(project.id) & Dashboard::uid.eq(&uid))
        .first()
        .await
    {
        return (
            StatusCode::CONFLICT,
            Json(json!({ "error": format!("dashboard uid {uid:?} already exists in this project") })),
        )
            .into_response();
    }
    let panels = input.panels.unwrap_or_else(|| json!([]));
    let folder = input.folder.unwrap_or_else(|| "General".to_string());
    match create!(Dashboard {
        project_id: project.id,
        uid,
        title,
        panels,
        variables: input.variables,
        folder,
        version: 1,
        tags: input.tags,
    })
    .await
    {
        Ok(dashboard) => (StatusCode::CREATED, Json(json!({ "data": dashboard }))).into_response(),
        Err(error) => internal_error(error.to_string()),
    }
}

/// Generates (or refreshes) the automatic dashboard from the tenant's metric catalogue.
/// Metrics are grouped by service prefix, counters become 5m rates, histogram buckets
/// become p95 panels, process start times become uptime stats and scalar Rusttel gauges
/// become stat panels. It is idempotent: when the generated panels have not changed, the
/// stored dashboard is returned without bumping its version.
pub async fn auto_generate(request: Request) -> Response {
    let project = match resolve_project(&request).await {
        Ok(project) => project,
        Err(response) => return response,
    };
    let tenant = tenant_of(&request).await;
    let tsdb = match crate::tsdb::for_tenant(&tenant) {
        Ok(tsdb) => tsdb,
        Err(error) => return internal_error(error),
    };
    if let Err(error) = tsdb.sync_blocks() {
        return internal_error(error);
    }

    let metrics = tsdb.label_values("__name__");
    let panels = build_auto_panels(&metrics);
    let title = AUTO_DASHBOARD_TITLE.to_string();
    let folder = "Auto".to_string();
    let tags = json!(["auto", "metrics", "all-stats"]);

    let existing = match Dashboard::query()
        .filter(Dashboard::project_id.eq(project.id) & Dashboard::uid.eq(AUTO_DASHBOARD_UID))
        .first()
        .await
    {
        Ok(existing) => existing,
        Err(error) => return internal_error(error.to_string()),
    };

    if let Some(mut dashboard) = existing {
        let unchanged = dashboard.panels == serde_json::Value::Array(panels.clone())
            && dashboard.title == title
            && dashboard.folder == folder
            && dashboard.tags.as_ref() == Some(&tags);
        if unchanged {
            return Json(json!({ "data": dashboard })).into_response();
        }
        let version = dashboard.version + 1;
        let panels_value = serde_json::Value::Array(panels);
        if let Err(error) = update!(dashboard {
            title,
            panels: panels_value,
            variables: None,
            folder,
            tags,
            version
        })
        .await
        {
            return internal_error(error.to_string());
        }
        match Dashboard::query()
            .filter(Dashboard::project_id.eq(project.id) & Dashboard::uid.eq(AUTO_DASHBOARD_UID))
            .first()
            .await
        {
            Ok(Some(dashboard)) => return Json(json!({ "data": dashboard })).into_response(),
            Ok(None) => {
                return (StatusCode::NOT_FOUND, Json(json!({ "error": "dashboard not found" }))).into_response();
            }
            Err(error) => return internal_error(error.to_string()),
        }
    }

    match create!(Dashboard {
        project_id: project.id,
        uid: AUTO_DASHBOARD_UID.to_string(),
        title,
        panels: serde_json::Value::Array(panels),
        variables: None,
        folder,
        version: 1,
        tags: Some(tags),
    })
    .await
    {
        Ok(dashboard) => (StatusCode::CREATED, Json(json!({ "data": dashboard }))).into_response(),
        Err(error) => internal_error(error.to_string()),
    }
}

fn build_auto_panels(metrics: &[String]) -> Vec<serde_json::Value> {
    let set: BTreeSet<&str> = metrics
        .iter()
        .map(String::as_str)
        .filter(|metric| !metric.is_empty())
        .collect();
    let mut handled: BTreeSet<String> = BTreeSet::new();
    let mut panels: Vec<serde_json::Value> = Vec::new();
    let mut prefixes: BTreeSet<String> = BTreeSet::new();
    for metric in &set {
        if let Some((prefix, _)) = metric.split_once('_')
            && !prefix.is_empty()
        {
            prefixes.insert(prefix.to_string());
        }
    }
    let services: Vec<(String, String)> = prefixes
        .iter()
        .map(|prefix| {
            let mut chars = prefix.chars();
            let label = match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => prefix.clone(),
            };
            (label, prefix.clone())
        })
        .collect();

    let mut overview: Vec<serde_json::Value> = Vec::new();
    if set.contains("up") {
        overview.push(json!({
            "type": "stat",
            "title": "Targets up",
            "query": "sum(up)",
        }));
        handled.insert("up".to_string());
    }
    for (label, prefix) in &services {
        let request_metric = format!("{prefix}_http_requests_total");
        if set.contains(request_metric.as_str()) {
            overview.push(json!({
                "type": "stat",
                "title": format!("{label} req/s"),
                "query": format!("sum(rate({request_metric}[5m]))"),
                "unit": "req/s",
            }));
            handled.insert(request_metric);
        }
    }
    if set.contains("scrape_duration_seconds") {
        overview.push(json!({
            "type": "stat",
            "title": "Worst scrape",
            "query": "max(scrape_duration_seconds)",
            "unit": "s",
        }));
    }
    if !overview.is_empty() {
        panels.push(json!({
            "type": "section",
            "title": "Overview",
            "query": "fleet health at a glance",
        }));
        panels.extend(overview);
    }

    for (label, prefix) in &services {
        let group_prefix = format!("{prefix}_");
        let group_metrics: Vec<&str> = metrics
            .iter()
            .map(String::as_str)
            .filter(|metric| metric.starts_with(&group_prefix))
            .collect();
        if group_metrics.is_empty() {
            continue;
        }
        let mut group_panels: Vec<serde_json::Value> = Vec::new();
        let mut histogram_bases: BTreeSet<String> = BTreeSet::new();
        for metric in &group_metrics {
            if let Some(base) = metric.strip_suffix("_bucket") {
                let count = format!("{base}_count");
                if group_metrics.contains(&count.as_str()) {
                    histogram_bases.insert(base.to_string());
                }
            }
        }
        for base in &histogram_bases {
            let bucket = format!("{base}_bucket");
            group_panels.push(json!({
                "type": "timeseries",
                "title": format!("{base} p95"),
                "query": format!("histogram_quantile(0.95, sum by (le) (rate({bucket}[5m])))"),
                "unit": "s",
            }));
            handled.insert(bucket);
            handled.insert(format!("{base}_count"));
            handled.insert(format!("{base}_sum"));
        }
        for metric in &group_metrics {
            if handled.contains(*metric) {
                continue;
            }
            let name = metric.to_string();
            if name.ends_with("_process_start_time_seconds") {
                group_panels.push(json!({
                    "type": "stat",
                    "title": format!("{name} uptime"),
                    "query": format!("time() - {name}"),
                    "unit": "s",
                }));
            } else if name.ends_with("_total") {
                group_panels.push(json!({
                    "type": "timeseries",
                    "title": name,
                    "query": format!("sum by (job, status) (rate({name}[5m]))"),
                }));
            } else if name.ends_with("_sum") || name.ends_with("_count") || name.ends_with("_bucket") {
                group_panels.push(json!({
                    "type": "timeseries",
                    "title": format!("{name} rate"),
                    "query": format!("sum by (job) (rate({name}[5m]))"),
                }));
            } else if prefix == "rusttel" {
                group_panels.push(json!({
                    "type": "stat",
                    "title": name,
                    "query": format!("sum({name})"),
                }));
            } else {
                group_panels.push(json!({
                    "type": "timeseries",
                    "title": name,
                    "query": name,
                }));
            }
            handled.insert(name);
        }
        if !group_panels.is_empty() {
            panels.push(json!({
                "type": "section",
                "title": label,
                "query": format!("{} metrics", group_metrics.len()),
            }));
            panels.extend(group_panels);
        }
    }

    let mut remaining: Vec<serde_json::Value> = Vec::new();
    for metric in metrics {
        if metric.is_empty() || handled.contains(metric) {
            continue;
        }
        let query = if metric.ends_with("_total") {
            format!("sum by (job, status) (rate({metric}[5m]))")
        } else {
            metric.clone()
        };
        remaining.push(json!({
            "type": "timeseries",
            "title": metric,
            "query": query,
        }));
    }
    if !remaining.is_empty() {
        panels.push(json!({
            "type": "section",
            "title": "Other metrics",
            "query": format!("{} metrics", remaining.len()),
        }));
        panels.extend(remaining);
    }

    if panels.is_empty() {
        panels.push(json!({
            "type": "text",
            "title": "No metrics yet",
            "text": "No metrics have been ingested or scraped for this tenant yet.",
        }));
    }
    panels
}

pub async fn show(Params(uid): Params<String>, request: Request) -> Response {
    let project = match resolve_project(&request).await {
        Ok(project) => project,
        Err(response) => return response,
    };
    match Dashboard::query()
        .filter(Dashboard::project_id.eq(project.id) & Dashboard::uid.eq(&uid))
        .first()
        .await
    {
        Ok(Some(dashboard)) => Json(json!({ "data": dashboard })).into_response(),
        Ok(None) => (StatusCode::NOT_FOUND, Json(json!({ "error": "dashboard not found" }))).into_response(),
        Err(error) => internal_error(error.to_string()),
    }
}

pub async fn update(Params(uid): Params<String>, request: Request) -> Response {
    let project = match resolve_project(&request).await {
        Ok(project) => project,
        Err(response) => return response,
    };
    let input: DashboardInput = match parse_json(&request) {
        Ok(input) => input,
        Err(response) => return response,
    };
    let mut dashboard = match Dashboard::query()
        .filter(Dashboard::project_id.eq(project.id) & Dashboard::uid.eq(&uid))
        .first()
        .await
    {
        Ok(Some(dashboard)) => dashboard,
        Ok(None) => return (StatusCode::NOT_FOUND, Json(json!({ "error": "dashboard not found" }))).into_response(),
        Err(error) => return internal_error(error.to_string()),
    };
    let title = input.title.unwrap_or(dashboard.title.clone());
    let panels = input.panels.unwrap_or(dashboard.panels.clone());
    let variables = input.variables.or_else(|| dashboard.variables.clone());
    let folder = input.folder.unwrap_or(dashboard.folder.clone());
    let tags = input.tags.or_else(|| dashboard.tags.clone());
    let version = dashboard.version + 1;
    if let Err(error) = update!(dashboard {
        title,
        panels,
        variables,
        folder,
        tags,
        version
    })
    .await
    {
        return internal_error(error.to_string());
    }
    match Dashboard::query()
        .filter(Dashboard::project_id.eq(project.id) & Dashboard::uid.eq(&uid))
        .first()
        .await
    {
        Ok(Some(dashboard)) => Json(json!({ "data": dashboard })).into_response(),
        Ok(None) => (StatusCode::NOT_FOUND, Json(json!({ "error": "dashboard not found" }))).into_response(),
        Err(error) => internal_error(error.to_string()),
    }
}

pub async fn destroy(Params(uid): Params<String>, request: Request) -> Response {
    let project = match resolve_project(&request).await {
        Ok(project) => project,
        Err(response) => return response,
    };
    match Dashboard::query()
        .filter(Dashboard::project_id.eq(project.id) & Dashboard::uid.eq(&uid))
        .first()
        .await
    {
        Ok(Some(dashboard)) => match dashboard.delete().await {
            Ok(()) => StatusCode::NO_CONTENT.into_response(),
            Err(error) => internal_error(error.to_string()),
        },
        Ok(None) => (StatusCode::NOT_FOUND, Json(json!({ "error": "dashboard not found" }))).into_response(),
        Err(error) => internal_error(error.to_string()),
    }
}
