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

/// Generates (or refreshes) the automatic dashboard containing one timeseries panel for
/// every metric currently known in the tenant. It is idempotent: when the metric set has not
/// changed, the stored dashboard is returned without bumping its version.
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
    let mut panels: Vec<serde_json::Value> = metrics
        .into_iter()
        .filter(|metric| !metric.is_empty())
        .map(|metric| {
            json!({
                "type": "timeseries",
                "title": metric,
                "query": metric,
            })
        })
        .collect();
    if panels.is_empty() {
        panels.push(json!({
            "type": "text",
            "title": "No metrics yet",
            "text": "No metrics have been ingested or scraped for this tenant yet.",
        }));
    }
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
