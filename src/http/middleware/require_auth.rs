use laravel::http::{IntoResponse, Json, Method, Middleware, Next, Redirect, Request, Response, StatusCode};
use serde_json::json;

use crate::http::handlers::social;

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
