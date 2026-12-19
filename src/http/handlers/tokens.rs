use laravel::http::{Request, Response};
use laravel::model::create;
use laravel::prelude::*;
use serde::Deserialize;
use serde_json::json;

use crate::models::ApiToken;

use super::auth::{hash_token, resolve_project};
use super::telemetry_common::{bad_request, internal_error, parse_json};

#[derive(Deserialize)]
struct TokenInput {
    name: Option<String>,
}

pub async fn index(request: Request) -> Response {
    let project = match resolve_project(&request).await {
        Ok(project) => project,
        Err(response) => return response,
    };
    match ApiToken::query()
        .filter(ApiToken::project_id.eq(project.id))
        .order_by(ApiToken::id.desc())
        .get()
        .await
    {
        Ok(tokens) => Json(json!({ "data": tokens })).into_response(),
        Err(error) => internal_error(error.to_string()),
    }
}

pub async fn store(request: Request) -> Response {
    let project = match resolve_project(&request).await {
        Ok(project) => project,
        Err(response) => return response,
    };
    let input: TokenInput = match parse_json(&request) {
        Ok(input) => input,
        Err(response) => return response,
    };
    let name = input.name.unwrap_or_else(|| "default".to_string());
    let token = format!("rt_{}", uuid::Uuid::new_v4().simple());
    let token_hash = hash_token(&token);
    let token_prefix = token.chars().take(12).collect::<String>();
    match create!(ApiToken {
        project_id: project.id,
        name,
        token_hash,
        token_prefix,
        last_used_at: None,
    })
    .await
    {
        Ok(row) => (StatusCode::CREATED, Json(json!({ "data": row, "token": token }))).into_response(),
        Err(error) => internal_error(error.to_string()),
    }
}

pub async fn destroy(Params(id): Params<String>, request: Request) -> Response {
    let project = match resolve_project(&request).await {
        Ok(project) => project,
        Err(response) => return response,
    };
    let Ok(id) = id.parse::<u64>() else {
        return bad_request("invalid token id");
    };
    match ApiToken::find(id).await {
        Ok(Some(token)) if token.project_id == project.id => match token.delete().await {
            Ok(()) => StatusCode::NO_CONTENT.into_response(),
            Err(error) => internal_error(error.to_string()),
        },
        Ok(_) => (StatusCode::NOT_FOUND, Json(json!({ "error": "token not found" }))).into_response(),
        Err(error) => internal_error(error.to_string()),
    }
}
