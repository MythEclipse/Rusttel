use laravel::prelude::*;

use crate::http::handlers::{
    alert_rules, dashboards, loki, otlp, projects, prometheus, self_metrics, silences, tempo, tokens,
};
use crate::http::middleware::RequireApiAuth;

pub fn routes(route: &mut Router) {
    // Public health, readiness, echo, buildinfo, and self-metrics endpoints.
    route.get("/api/v1/status/buildinfo", prometheus::build_info);
    route.get("/api/echo", tempo::echo);
    route.get("/metrics", self_metrics::show);
    route.get("/ready", self_metrics::ready);

    route
        .middleware(laravel::cookie::EncryptCookies::default())
        .middleware(laravel::session::StartSession)
        .middleware(RequireApiAuth)
        .group(|route| {
        // OTLP/HTTP ingestion (default collector port 4318 paths).
        route.post("/v1/metrics", otlp::metrics);
        route.post("/v1/logs", otlp::logs);
        route.post("/v1/traces", otlp::traces);

        // Prometheus-compatible API + remote write.
        route.get("/api/v1/query", prometheus::query);
        route.post("/api/v1/query", prometheus::query);
        route.get("/api/v1/query_range", prometheus::query_range);
        route.post("/api/v1/query_range", prometheus::query_range);
        route.get("/api/v1/series", prometheus::series);
        route.post("/api/v1/series", prometheus::series);
        route.get("/api/v1/labels", prometheus::labels);
        route.get("/api/v1/label/{name}/values", prometheus::label_values_path);
        route.get("/api/v1/label/values", prometheus::label_values);
        route.post("/api/v1/write", prometheus::remote_write);
        route.post("/api/v1/exposition", prometheus::exposition_ingest);

        // Rusttel management endpoints.
        route.post("/api/v1/tsdb/flush", prometheus::flush);
        route.post("/api/v1/tsdb/compact", prometheus::compact);
        route.get("/api/v1/tsdb/stats", prometheus::stats);

        // Loki-compatible push/query API.
        route.post("/loki/api/v1/push", loki::push);
        route.get("/loki/api/v1/query_range", loki::query_range);
        route.get("/loki/api/v1/query", loki::query);
        route.get("/loki/api/v1/labels", loki::labels);
        route.get("/loki/api/v1/label/{name}/values", loki::label_values);
        route.get("/loki/api/v1/series", loki::series);

        // Tempo-compatible trace API.
        route.get("/api/search", tempo::search);
        route.get("/api/traces/{id}", tempo::trace_by_id);
        route.get("/api/v2/traces/{id}", tempo::trace_by_id_v2);
        route.get("/api/service-graph", tempo::service_graph);

        // Management API: projects, tokens, dashboards, alert rules.
        route.get("/api/projects", projects::index);
        route.post("/api/projects", projects::store);
        route.get("/api/project", projects::current);
        route.get("/api/projects/{id}", projects::show);
        route.put("/api/projects/{id}", projects::update);
        route.patch("/api/projects/{id}", projects::update);
        route.delete("/api/projects/{id}", projects::destroy);

        route.get("/api/tokens", tokens::index);
        route.post("/api/tokens", tokens::store);
        route.delete("/api/tokens/{id}", tokens::destroy);

        route.get("/api/dashboards", dashboards::index);
        route.post("/api/dashboards", dashboards::store);
        route.post("/api/dashboards/auto", dashboards::auto_generate);
        route.get("/api/dashboards/{uid}", dashboards::show);
        route.put("/api/dashboards/{uid}", dashboards::update);
        route.patch("/api/dashboards/{uid}", dashboards::update);
        route.delete("/api/dashboards/{uid}", dashboards::destroy);

        route.get("/api/alert-rules", alert_rules::index);
        route.post("/api/alert-rules", alert_rules::store);
        route.post("/api/alert-rules/evaluate", alert_rules::evaluate);
        route.get("/api/alert-rules/{id}", alert_rules::show);
        route.put("/api/alert-rules/{id}", alert_rules::update);
        route.patch("/api/alert-rules/{id}", alert_rules::update);
        route.delete("/api/alert-rules/{id}", alert_rules::destroy);

        route.get("/api/alerts", alert_rules::active_alerts);
        route.get("/api/v2/alerts", alert_rules::active_alerts);

        route.get("/api/v2/silences", silences::index);
        route.post("/api/v2/silences", silences::store);
        route.delete("/api/v2/silences/{id}", silences::destroy);

        route.post("/api/v1/scrape/run", crate::http::handlers::prometheus::scrape_run);
    });
}
