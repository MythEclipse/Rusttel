use laravel::testing::prelude::*;

fn tenant(prefix: &str) -> String {
    format!("{prefix}-{}", ulid::Ulid::generate().to_string().to_lowercase())
}

#[laravel::test]
async fn exposition_ingest_then_prometheus_query(app: Application) {
    let tenant = tenant("expo");
    app.post("/api/v1/exposition")
        .header("x-scope-orgid", &tenant)
        .body("up{job=\"api\"} 1\nup{job=\"db\"} 0\n")
        .await
        .assert_no_content();

    let response = app.get("/api/v1/query?query=up").header("x-scope-orgid", &tenant).await;
    response.assert_ok();
    let body = response.json();
    assert_eq!(body["status"], "success");
    assert_eq!(body["data"]["resultType"], "vector");
    let results = body["data"]["result"].as_array().unwrap();
    assert_eq!(results.len(), 2);

    let response = app
        .get("/api/v1/query?query=sum(up)")
        .header("x-scope-orgid", &tenant)
        .await;
    let body = response.json();
    assert_eq!(body["data"]["result"][0]["value"][1], "1");

    app.get("/api/v1/labels")
        .header("x-scope-orgid", &tenant)
        .await
        .assert_ok()
        .assert_json_path("data.0", "__name__");
}

#[laravel::test]
async fn prometheus_query_range_and_errors(app: Application) {
    let tenant = tenant("range");
    app.post("/api/v1/exposition")
        .header("x-scope-orgid", &tenant)
        .body("m 1 1000\nm 2 2000\nm 3 3000\n")
        .await
        .assert_no_content();
    let response = app
        .get("/api/v1/query_range?query=m&start=1&end=3&step=1s")
        .header("x-scope-orgid", &tenant)
        .await;
    response.assert_ok();
    let body = response.json();
    assert_eq!(body["data"]["resultType"], "matrix");
    assert_eq!(body["data"]["result"][0]["values"].as_array().unwrap().len(), 3);

    let response = app
        .get("/api/v1/query?query=nope%28")
        .header("x-scope-orgid", &tenant)
        .await;
    response.assert_status(400);
    assert_eq!(response.json()["status"], "error");
}

#[laravel::test]
async fn otlp_metrics_json_ingest(app: Application) {
    let tenant = tenant("otlp");
    let payload = json!({
        "resourceMetrics": [{
            "resource": { "attributes": [
                { "key": "service.name", "value": { "stringValue": "api" } }
            ]},
            "scopeMetrics": [{
                "metrics": [{
                    "name": "requests",
                    "gauge": { "dataPoints": [{
                        "timeUnixNano": "5000000000",
                        "asInt": "42",
                        "attributes": [{ "key": "method", "value": { "stringValue": "GET" } }]
                    }]}
                }]
            }]
        }]
    });
    app.post("/v1/metrics")
        .header("x-scope-orgid", &tenant)
        .json(payload)
        .await
        .assert_ok();

    let response = app
        .get("/api/v1/query?query=requests&time=5")
        .header("x-scope-orgid", &tenant)
        .await;
    response.assert_ok();
    let body = response.json();
    let metric = &body["data"]["result"][0]["metric"];
    assert_eq!(metric["method"], "GET");
    assert_eq!(metric["job"], "api");
    assert_eq!(body["data"]["result"][0]["value"][1], "42");
}

#[laravel::test]
async fn loki_push_and_query(app: Application) {
    let tenant = tenant("loki");
    let payload = json!({
        "streams": [{
            "stream": { "service_name": "api", "level": "error" },
            "values": [
                ["1700000000000000000", "boom database"],
                ["1700000001000000000", "ok"]
            ]
        }]
    });
    app.post("/loki/api/v1/push")
        .header("x-scope-orgid", &tenant)
        .json(payload)
        .await
        .assert_no_content();

    let response = app
        .get("/loki/api/v1/query_range?query=%7Bservice_name%3D%22api%22%7D%20%7C%3D%20%22boom%22&start=1699999999000000000&end=1700000002000000000")
        .header("x-scope-orgid", &tenant)
        .await;
    response.assert_ok();
    let body = response.json();
    let streams = body["data"]["result"].as_array().unwrap();
    assert_eq!(streams.len(), 1);
    assert_eq!(streams[0]["values"].as_array().unwrap().len(), 1);
    assert_eq!(streams[0]["values"][0][1], "boom database");
}

#[laravel::test]
async fn otlp_traces_then_tempo_search(app: Application) {
    let tenant = tenant("tempo");
    let payload = json!({
        "resourceSpans": [{
            "resource": { "attributes": [
                { "key": "service.name", "value": { "stringValue": "api" } }
            ]},
            "scopeSpans": [{
                "spans": [{
                    "traceId": "0102030405060708090a0b0c0d0e0f10",
                    "spanId": "0102030405060708",
                    "name": "GET /users",
                    "kind": 2,
                    "startTimeUnixNano": "1000000",
                    "endTimeUnixNano": "5000000",
                    "status": { "code": 2, "message": "boom" }
                }]
            }]
        }]
    });
    app.post("/v1/traces")
        .header("x-scope-orgid", &tenant)
        .json(payload)
        .await
        .assert_ok();

    let response = app
        .get("/api/search?q=%7Bresource.service.name%3D%22api%22%7D&start=0&end=1000000000000000000")
        .header("x-scope-orgid", &tenant)
        .await;
    response.assert_ok();
    let body = response.json();
    assert_eq!(body["traces"].as_array().unwrap().len(), 1);
    assert_eq!(body["traces"][0]["traceID"], "0102030405060708090a0b0c0d0e0f10");

    let response = app
        .get("/api/traces/0102030405060708090a0b0c0d0e0f10")
        .header("x-scope-orgid", &tenant)
        .await;
    response.assert_ok();
    let body = response.json();
    assert_eq!(body["batches"][0]["scopeSpans"][0]["spans"][0]["name"], "GET /users");

    app.get("/api/traces/ffffffffffffffffffffffffffffffff")
        .header("x-scope-orgid", &tenant)
        .await
        .assert_status(404);
}
