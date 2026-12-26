use laravel::http::{IntoResponse, Json, Method, Middleware, Next, Redirect, Request, Response, StatusCode};
use serde_json::json;

use crate::http::handlers::{auth, social};

/// Requires a signed-in dashboard user whenever Google OAuth is configured. When Google
/// credentials are absent (for example local development or tests), requests pass through.
#[derive(Debug, Clone, Copy, Default)]
pub struct RequireAuth;

impl Middleware for RequireAuth {
    async fn handle(&self, request: Request, next: Next) -> laravel::Result<Response> {
        if !social::google_enabled() || request.authenticated().await? {
            return Ok(next.run(request).await);
        }
        Ok(reject_guest(&request))
    }
}

/// Protects API, query, and ingest endpoints.
/// - If an `Authorization: Bearer ...` header is present, it must match a valid `ApiToken`.
/// - When Google OAuth is configured, requests without a valid bearer token must have an
///   authenticated session (returns 401 JSON otherwise).
/// - When Google OAuth is not configured (local dev / tests), unauthenticated requests pass through.
#[derive(Debug, Clone, Copy, Default)]
pub struct RequireApiAuth;

impl Middleware for RequireApiAuth {
    async fn handle(&self, request: Request, next: Next) -> laravel::Result<Response> {
        if let Some(token) = auth::bearer_token(&request) {
            return match auth::project_for_token(&token).await {
                Ok(Some(_)) => Ok(next.run(request).await),
                Ok(None) => Ok((StatusCode::UNAUTHORIZED, Json(json!({ "error": "invalid api token" }))).into_response()),
                Err(error) => Err(error),
            };
        }
        if !social::google_enabled() {
            return Ok(next.run(request).await);
        }
        if request.authenticated().await.unwrap_or(false) {
            return Ok(next.run(request).await);
        }
        Ok((StatusCode::UNAUTHORIZED, Json(json!({ "error": "unauthenticated" }))).into_response())
    }
}

fn reject_guest(request: &Request) -> Response {
    if request.expects_json() {
        return (StatusCode::UNAUTHORIZED, Json(json!({ "error": "unauthenticated" }))).into_response();
    }

    if *request.method() == Method::GET
        && let Ok(session) = request.session()
    {
        session.put("url.intended", request.full_url());
    }

    Redirect::to("/login").into_response()
}
