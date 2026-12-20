use laravel::testing::prelude::*;
use serde_json::json;

#[laravel::test]
async fn projects_tokens_and_dashboards(app: Application) {
    let slug = format!("proj-{}", ulid::Ulid::generate().to_string().to_lowercase());
    let response = app
        .post("/api/projects")
        .json(json!({ "name": "My Project", "slug": slug }))
        .await;
    response.assert_created();
    let project_id = response.json()["data"]["id"].as_u64().unwrap();

    let response = app.get("/api/project").header("x-scope-orgid", &slug).await;
    response.assert_ok();
    assert_eq!(response.json()["data"]["slug"], slug);

    let response = app
        .post("/api/tokens")
        .header("x-scope-orgid", &slug)
        .json(json!({ "name": "ci" }))
        .await;
    response.assert_created();
    let token = response.json()["token"].as_str().unwrap().to_string();
    assert!(token.starts_with("rt_"));

    let response = app
        .get("/api/project")
        .header("authorization", format!("Bearer {token}"))
        .await;
    response.assert_ok();
    assert_eq!(response.json()["data"]["id"], project_id);

    let response = app
        .post("/api/dashboards")
        .header("authorization", format!("Bearer {token}"))
        .json(json!({
            "title": "API overview",
            "panels": [{ "type": "timeseries", "title": "Requests", "query": "requests" }]
        }))
        .await;
    response.assert_created();
    let uid = response.json()["data"]["uid"].as_str().unwrap().to_string();

    let response = app
        .get(format!("/api/dashboards/{uid}"))
        .header("x-scope-orgid", &slug)
        .await;
    response.assert_ok();
    assert_eq!(response.json()["data"]["title"], "API overview");

    let response = app
        .put(format!("/api/dashboards/{uid}"))
        .header("x-scope-orgid", &slug)
        .json(json!({ "title": "API overview v2" }))
        .await;
    response.assert_ok();
    assert_eq!(response.json()["data"]["title"], "API overview v2");

    app.delete(format!("/api/dashboards/{uid}"))
        .header("x-scope-orgid", &slug)
        .await
        .assert_no_content();
    app.get(format!("/api/dashboards/{uid}"))
        .header("x-scope-orgid", &slug)
        .await
        .assert_status(404);

    // Telemetry endpoints accept the bearer token as tenant.
    app.post("/api/v1/exposition")
        .header("authorization", format!("Bearer {token}"))
        .body("auth_test_metric 7\n")
        .await
        .assert_no_content();
    let response = app
        .get("/api/v1/query?query=auth_test_metric")
        .header("authorization", format!("Bearer {token}"))
        .await;
    response.assert_ok();
    assert_eq!(response.json()["data"]["result"][0]["value"][1], "7");
}

#[laravel::test]
async fn auto_dashboard_tracks_all_metrics(app: Application) {
    let slug = format!("auto-{}", ulid::Ulid::generate().to_string().to_lowercase());
    app.post("/api/projects")
        .json(json!({ "name": "Auto", "slug": slug }))
        .await
        .assert_created();
    app.post("/api/v1/exposition")
        .header("x-scope-orgid", &slug)
        .body(
            "up{job=\"api\"} 1\n\
             http_requests_total{job=\"api\"} 3\n\
             gitferrum_http_request_latency_seconds_bucket{le=\"0.5\"} 2\n\
             gitferrum_http_request_latency_seconds_count 2\n\
             gitferrum_http_request_latency_seconds_sum 1\n",
        )
        .await
        .assert_no_content();

    let response = app.post("/api/dashboards/auto").header("x-scope-orgid", &slug).await;
    response.assert_created();
    let body = response.json();
    assert_eq!(body["data"]["uid"], "auto-all-stats");
    assert_eq!(body["data"]["version"], 1);
    let panels = body["data"]["panels"].as_array().unwrap();
    assert!(
        panels
            .iter()
            .any(|panel| panel["type"] == "section" && panel["title"] == "Overview")
    );
    assert!(
        panels
            .iter()
            .any(|panel| panel["title"] == "Targets up" && panel["query"] == "sum(up)")
    );
    assert!(panels.iter().any(|panel| {
        panel["title"] == "http_requests_total"
            && panel["query"]
                .as_str()
                .unwrap_or("")
                .contains("rate(http_requests_total[5m])")
    }));
    assert!(panels.iter().any(|panel| {
        panel["title"] == "gitferrum_http_request_latency_seconds p95"
            && panel["query"]
                .as_str()
                .unwrap_or("")
                .contains("histogram_quantile(0.95")
    }));
    assert!(
        !panels
            .iter()
            .any(|panel| panel["title"] == "gitferrum_http_request_latency_seconds_bucket")
    );

    let response = app.post("/api/dashboards/auto").header("x-scope-orgid", &slug).await;
    response.assert_ok();
    assert_eq!(response.json()["data"]["version"], 1);

    app.post("/api/v1/exposition")
        .header("x-scope-orgid", &slug)
        .body("new_metric 5\n")
        .await
        .assert_no_content();
    let response = app.post("/api/dashboards/auto").header("x-scope-orgid", &slug).await;
    response.assert_ok();
    assert_eq!(response.json()["data"]["version"], 2);
    let panels = response.json()["data"]["panels"].as_array().unwrap().clone();
    assert!(panels.iter().any(|panel| panel["title"] == "new_metric"));

    app.get("/api/dashboards/auto-all-stats")
        .header("x-scope-orgid", &slug)
        .await
        .assert_ok()
        .assert_json_path("data.uid", "auto-all-stats");
}

#[laravel::test]
async fn alert_rules_evaluate_and_list_alerts(app: Application) {
    let slug = format!("alerts-{}", ulid::Ulid::generate().to_string().to_lowercase());
    app.post("/api/projects")
        .json(json!({ "name": "Alerts", "slug": slug }))
        .await
        .assert_created();

    app.post("/api/v1/exposition")
        .header("x-scope-orgid", &slug)
        .body("up{job=\"api\"} 0\n")
        .await
        .assert_no_content();

    let response = app
        .post("/api/alert-rules")
        .header("x-scope-orgid", &slug)
        .json(json!({
            "name": "InstanceDown",
            "query": "up == 0",
            "for_seconds": 0,
            "labels": { "severity": "critical" },
            "annotations": { "summary": "instance down" }
        }))
        .await;
    response.assert_created();
    let rule_id = response.json()["data"]["id"].as_u64().unwrap();

    let response = app
        .post("/api/alert-rules/evaluate")
        .header("x-scope-orgid", &slug)
        .await;
    response.assert_ok();
    let active = response.json()["data"]["active"].as_array().unwrap().clone();
    assert_eq!(active.len(), 1);
    assert_eq!(active[0]["labels"]["alertname"], "InstanceDown");
    assert_eq!(active[0]["labels"]["severity"], "critical");
    assert_eq!(active[0]["state"], "firing");

    let response = app.get("/api/alerts").header("x-scope-orgid", &slug).await;
    response.assert_ok();
    let alerts = response.json().as_array().unwrap().clone();
    assert_eq!(alerts.len(), 1);
    assert_eq!(alerts[0]["labels"]["alertname"], "InstanceDown");

    app.get(format!("/api/alert-rules/{rule_id}"))
        .header("x-scope-orgid", &slug)
        .await
        .assert_ok();
    app.delete(format!("/api/alert-rules/{rule_id}"))
        .header("x-scope-orgid", &slug)
        .await
        .assert_no_content();

    // Invalid PromQL is rejected.
    let response = app
        .post("/api/alert-rules")
        .header("x-scope-orgid", &slug)
        .json(json!({ "name": "bad", "query": "sum(" }))
        .await;
    response.assert_status(400);
}
