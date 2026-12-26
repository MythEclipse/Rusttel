use laravel::config;
use laravel::config::cors::{Allowed, Cors};
use laravel::http::header::HeaderName;
use laravel::http::{HeaderValue, Method};
use laravel::time::ToSpan;

#[config::section]
fn cors() -> Cors {
    let origins: Vec<HeaderValue> = std::env::var("CORS_ALLOWED_ORIGINS")
        .ok()
        .map(|raw| {
            raw.split(',')
                .map(str::trim)
                .filter(|origin| !origin.is_empty())
                .filter_map(|origin| HeaderValue::from_str(origin).ok())
                .collect::<Vec<_>>()
        })
        .filter(|list| !list.is_empty())
        .or_else(|| {
            std::env::var("APP_URL")
                .ok()
                .map(|url| url.trim().trim_end_matches('/').to_owned())
                .filter(|url| !url.is_empty())
                .and_then(|url| HeaderValue::from_str(&url).ok())
                .map(|val| vec![val])
        })
        .unwrap_or_default();

    Cors {
        paths: vec!["api/*".to_owned()],
        methods: Allowed::Only(vec![
            Method::GET,
            Method::POST,
            Method::PUT,
            Method::PATCH,
            Method::DELETE,
            Method::OPTIONS,
        ]),
        origins: Allowed::Only(origins),
        origin_patterns: Vec::new(),
        headers: Allowed::Only(vec![
            HeaderName::from_static("authorization"),
            HeaderName::from_static("content-type"),
            HeaderName::from_static("x-scope-orgid"),
            HeaderName::from_static("x-requested-with"),
            HeaderName::from_static("x-xsrf-token"),
        ]),
        exposed_headers: Vec::new(),
        max_age: Some(600.seconds().into()),
        credentials: true,
    }
}
