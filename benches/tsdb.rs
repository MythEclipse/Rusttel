use std::hint::black_box;

use criterion::{Criterion, criterion_group, criterion_main};

fn chunk_codec(c: &mut Criterion) {
    let mut samples = Vec::new();
    let mut timestamp = 1_700_000_000_000i64;
    let mut value = 42.0f64;
    for index in 0..3600 {
        timestamp += 15_000;
        value += ((index % 17) as f64 - 8.0) * 0.01;
        samples.push((timestamp, value));
    }
    let encoded = app::tsdb::chunk::encode(&samples);
    c.bench_function("chunk encode 3600 samples", |b| {
        b.iter(|| app::tsdb::chunk::encode(black_box(&samples)))
    });
    c.bench_function("chunk decode 3600 samples", |b| {
        b.iter(|| app::tsdb::chunk::decode(black_box(&encoded)).unwrap())
    });
}

fn label_fingerprint(c: &mut Criterion) {
    let labels: Vec<(String, String)> = vec![
        ("__name__".into(), "http_requests_total".into()),
        ("job".into(), "api".into()),
        ("instance".into(), "10.0.0.1:8080".into()),
        ("method".into(), "GET".into()),
        ("status".into(), "200".into()),
        ("path".into(), "/api/v1/query".into()),
    ];
    c.bench_function("label canonicalize+hash", |b| {
        b.iter(|| {
            let canonical = app::tsdb::labels::canonicalize(black_box(labels.clone()));
            app::tsdb::labels::fingerprint(&canonical)
        })
    });
}

fn promql_parse(c: &mut Criterion) {
    let query = r#"sum by (job, instance) (rate(http_requests_total{status=~"5..", job!="test"}[5m])) / on (job) group_left sum by (job) (rate(http_requests_total[5m]))"#;
    c.bench_function("promql parse", |b| {
        b.iter(|| app::query::promql::parse(black_box(query)).unwrap())
    });
}

fn exposition_parse(c: &mut Criterion) {
    let mut text = String::new();
    for metric in 0..50 {
        text.push_str(&format!(
            "# HELP test_metric_{metric} A test metric\n# TYPE test_metric_{metric} counter\n"
        ));
        for series in 0..20 {
            text.push_str(&format!(
                "test_metric_{metric}{{series=\"{series}\"}} {}\n",
                series as f64 * 1.5
            ));
        }
    }
    c.bench_function("exposition parse 1000 samples", |b| {
        b.iter(|| app::ingest::exposition::parse(black_box(&text)).unwrap())
    });
}

fn logql_parse(c: &mut Criterion) {
    let query = r#"{job="api"} |= "error" | json | status >= 500 | line_format "{{.msg}}""#;
    c.bench_function("logql parse", |b| {
        b.iter(|| app::logs::query::parse(black_box(query)).unwrap())
    });
}

criterion_group!(
    benches,
    chunk_codec,
    label_fingerprint,
    promql_parse,
    exposition_parse,
    logql_parse
);
criterion_main!(benches);
