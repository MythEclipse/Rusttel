use laravel::testing::prelude::*;
use serde_json::json;

#[laravel::test]
async fn prometheus_exposition_fixture_round_trip(app: Application) {
    let tenant = format!("fx-{}", ulid::Ulid::generate().to_string().to_lowercase());
    let body = include_str!("fixtures/prometheus.txt");
    let response = app
        .post("/api/v1/exposition")
        .header("x-scope-orgid", &tenant)
        .body(body.to_string())
        .await;
    response.assert_no_content();

    let response = app
        .get("/api/v1/query?query=http_requests_total%7Bstatus%3D%22200%22%7D")
        .header("x-scope-orgid", &tenant)
        .await;
    response.assert_ok();
    let result = response.json()["data"]["result"].clone();
    assert_eq!(result.as_array().unwrap().len(), 1);
    assert_eq!(result[0]["metric"]["job"], "api");
}

#[laravel::test]
async fn otlp_metrics_json_fixture_ingests(app: Application) {
    let tenant = format!("fx-{}", ulid::Ulid::generate().to_string().to_lowercase());
    let body = include_str!("fixtures/otlp-metrics.json");
    let response = app
        .post("/v1/metrics")
        .header("x-scope-orgid", &tenant)
        .header("content-type", "application/json")
        .body(body.to_string())
        .await;
    response.assert_ok();

    let response = app
        .get("/api/v1/query?query=checkout_orders_total&time=1766000000")
        .header("x-scope-orgid", &tenant)
        .await;
    response.assert_ok();
    let result = response.json()["data"]["result"].clone();
    assert_eq!(result.as_array().unwrap().len(), 1);
    assert_eq!(result[0]["metric"]["service_name"], "checkout");
}

#[laravel::test]
async fn loki_push_fixture_queries(app: Application) {
    let tenant = format!("fx-{}", ulid::Ulid::generate().to_string().to_lowercase());
    let body = include_str!("fixtures/loki-push.json");
    let response = app
        .post("/loki/api/v1/push")
        .header("x-scope-orgid", &tenant)
        .header("content-type", "application/json")
        .body(body.to_string())
        .await;
    response.assert_no_content();

    let start: u64 = 1_765_999_000_000_000_000;
    let end: u64 = 1_766_000_100_000_000_000;
    let response = app
        .get(format!(
            "/loki/api/v1/query_range?query=%7Bjob%3D%22api%22%7D&start={start}&end={end}"
        ))
        .header("x-scope-orgid", &tenant)
        .await;
    response.assert_ok();
    let result = response.json()["data"]["result"].clone();
    assert_eq!(result.as_array().unwrap().len(), 1);
}

#[laravel::test]
async fn grafana_dashboard_fixture_imports(app: Application) {
    let tenant = format!("fx-{}", ulid::Ulid::generate().to_string().to_lowercase());
    let body: serde_json::Value = serde_json::from_str(include_str!("fixtures/grafana-dashboard.json")).unwrap();
    let payload = json!({
        "uid": body["uid"],
        "title": body["title"],
        "folder": body["folder"],
        "tags": body["tags"],
        "variables": body["variables"],
        "panels": body["panels"],
    });
    let response = app
        .post("/api/dashboards")
        .header("x-scope-orgid", &tenant)
        .json(payload)
        .await;
    response.assert_created();
    let response = app
        .get("/api/dashboards/fixture-dashboard")
        .header("x-scope-orgid", &tenant)
        .await;
    response.assert_ok();
    assert_eq!(response.json()["data"]["folder"], "Fixtures");
    assert_eq!(response.json()["data"]["variables"][0]["name"], "job");
}
