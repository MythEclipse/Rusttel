use laravel::http::{Request, Response};
use laravel::model::create;
use laravel::prelude::*;
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::models::{ApiToken, Project};

use super::telemetry_common::internal_error;

pub fn hash_token(token: &str) -> String {
    crate::telemetry::model::hex(&Sha256::digest(token.as_bytes()))
}

pub fn bearer_token(request: &Request) -> Option<String> {
    let header = request.header("authorization")?;
    let token = header
        .strip_prefix("Bearer ")
        .or_else(|| header.strip_prefix("bearer "))?
        .trim();
    if token.is_empty() {
        None
    } else {
        Some(token.to_string())
    }
}

pub async fn project_for_token(token: &str) -> Result<Option<Project>, laravel::Error> {
    let hash = hash_token(token);
    let Some(mut row) = ApiToken::query().filter(ApiToken::token_hash.eq(hash)).first().await? else {
        return Ok(None);
    };
    let project_id = row.project_id;
    let now = laravel::now();
    let should_touch = row
        .last_used_at
        .as_ref()
        .is_none_or(|last| now.timestamp().as_second() - last.as_second() >= 60);
    if should_touch {
        let _ = laravel::model::update!(row {
            last_used_at: Some(now),
        })
        .await;
    }
    Project::find(project_id).await
}

pub async fn ensure_project(slug: &str) -> Result<Project, laravel::Error> {
    if let Some(project) = Project::first_where(Project::slug.eq(slug)).await? {
        return Ok(project);
    }
    let name = if slug == "default" {
        "Default".to_string()
    } else {
        slug.to_string()
    };
    create!(Project {
        name,
        slug,
        description: None
    })
    .await
}

/// Resolve the project for management endpoints: bearer token, then
/// `X-Scope-OrgID` slug, then the default project.
pub async fn resolve_project(request: &Request) -> Result<Project, Response> {
    if let Some(token) = bearer_token(request) {
        return match project_for_token(&token).await {
            Ok(Some(project)) => Ok(project),
            Ok(None) => Err((StatusCode::UNAUTHORIZED, Json(json!({ "error": "invalid api token" }))).into_response()),
            Err(error) => Err(internal_error(error.to_string())),
        };
    }
    let slug = request
        .header("x-scope-orgid")
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("default");
    ensure_project(slug)
        .await
        .map_err(|error| internal_error(error.to_string()))
}

pub async fn tenant_of(request: &Request) -> String {
    if let Some(token) = bearer_token(request)
        && let Ok(Some(project)) = project_for_token(&token).await
    {
        return project.slug;
    }
    request
        .header("x-scope-orgid")
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| value.to_string())
        .unwrap_or_else(|| "default".to_string())
}
