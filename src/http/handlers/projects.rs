use laravel::http::{Request, Response};
use laravel::model::{create, update};
use laravel::prelude::*;
use serde::Deserialize;
use serde_json::json;

use crate::models::Project;

use super::auth::resolve_project;
use super::telemetry_common::{bad_request, internal_error, parse_json};

#[derive(Deserialize)]
struct ProjectInput {
    name: Option<String>,
    slug: Option<String>,
    description: Option<String>,
}

fn slugify(name: &str) -> String {
    let mut slug = String::new();
    let mut last_dash = false;
    for ch in name.trim().to_lowercase().chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch);
            last_dash = false;
        } else if !last_dash && !slug.is_empty() {
            slug.push('-');
            last_dash = true;
        }
    }
    slug.trim_matches('-').to_string()
}

pub async fn index(_request: Request) -> Response {
    match Project::query().order_by(Project::id.asc()).get().await {
        Ok(projects) => Json(json!({ "data": projects })).into_response(),
        Err(error) => internal_error(error.to_string()),
    }
}

pub async fn store(request: Request) -> Response {
    let input: ProjectInput = match parse_json(&request) {
        Ok(input) => input,
        Err(response) => return response,
    };
    let Some(name) = input.name.filter(|name| !name.trim().is_empty()) else {
        return bad_request("name is required");
    };
    let slug = input
        .slug
        .filter(|slug| !slug.trim().is_empty())
        .unwrap_or_else(|| slugify(&name));
    if slug.is_empty() {
        return bad_request("slug could not be derived from name");
    }
    if let Ok(Some(_)) = Project::first_where(Project::slug.eq(&slug)).await {
        return bad_request(format!("project slug {slug:?} already exists"));
    }
    match create!(Project {
        name,
        slug,
        description: input.description
    })
    .await
    {
        Ok(project) => (StatusCode::CREATED, Json(json!({ "data": project }))).into_response(),
        Err(error) => internal_error(error.to_string()),
    }
}

pub async fn show(Params(id): Params<String>, _request: Request) -> Response {
    let Ok(id) = id.parse::<u64>() else {
        return bad_request("invalid project id");
    };
    match Project::find(id).await {
        Ok(Some(project)) => Json(json!({ "data": project })).into_response(),
        Ok(None) => (StatusCode::NOT_FOUND, Json(json!({ "error": "project not found" }))).into_response(),
        Err(error) => internal_error(error.to_string()),
    }
}

pub async fn update(Params(id): Params<String>, request: Request) -> Response {
    let Ok(id) = id.parse::<u64>() else {
        return bad_request("invalid project id");
    };
    let input: ProjectInput = match parse_json(&request) {
        Ok(input) => input,
        Err(response) => return response,
    };
    let mut project = match Project::find(id).await {
        Ok(Some(project)) => project,
        Ok(None) => return (StatusCode::NOT_FOUND, Json(json!({ "error": "project not found" }))).into_response(),
        Err(error) => return internal_error(error.to_string()),
    };
    let name = input.name.unwrap_or(project.name.clone());
    let slug = input.slug.unwrap_or(project.slug.clone());
    if slug.trim().is_empty() {
        return bad_request("slug cannot be empty");
    }
    if slug != project.slug
        && let Ok(Some(_)) = Project::first_where(Project::slug.eq(&slug)).await
    {
        return bad_request(format!("project slug {slug:?} already exists"));
    }
    let description = input.description.or(project.description.clone());
    if let Err(error) = update!(project {
        name,
        slug,
        description
    })
    .await
    {
        return internal_error(error.to_string());
    }
    match Project::find(id).await {
        Ok(Some(project)) => Json(json!({ "data": project })).into_response(),
        Ok(None) => (StatusCode::NOT_FOUND, Json(json!({ "error": "project not found" }))).into_response(),
        Err(error) => internal_error(error.to_string()),
    }
}

pub async fn destroy(Params(id): Params<String>, _request: Request) -> Response {
    let Ok(id) = id.parse::<u64>() else {
        return bad_request("invalid project id");
    };
    match Project::find(id).await {
        Ok(Some(project)) => match project.delete().await {
            Ok(()) => StatusCode::NO_CONTENT.into_response(),
            Err(error) => internal_error(error.to_string()),
        },
        Ok(None) => (StatusCode::NOT_FOUND, Json(json!({ "error": "project not found" }))).into_response(),
        Err(error) => internal_error(error.to_string()),
    }
}

pub async fn current(request: Request) -> Response {
    match resolve_project(&request).await {
        Ok(project) => Json(json!({ "data": project })).into_response(),
        Err(response) => response,
    }
}
