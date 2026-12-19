use laravel::prelude::*;

use crate::http::handlers::{social, ui, welcome};
use crate::http::middleware::RequireAuth;

pub fn routes(route: &mut Router) {
    route.get("/login", social::show_login);
    route.get("/auth/google/redirect", social::redirect);
    route.get("/auth/google/callback", social::callback);
    route.post("/logout", social::logout);

    route.middleware(RequireAuth).group(|route| {
        route.get("/", ui::overview);
        route.get("/welcome", welcome::show);
        route.get("/explore/metrics", ui::explore_metrics);
        route.get("/explore/logs", ui::explore_logs);
        route.get("/explore/traces", ui::explore_traces);
        route.get("/alerts", ui::alerts);
        route.get("/dashboards", ui::dashboards);
        route.get("/dashboards/{uid}", ui::dashboard_show);
        route.get("/settings", ui::settings);
    });

    route.fallback(async || laravel::abort(404));
}
