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
