use proptest::prelude::*;

fn sample_strategy() -> impl Strategy<Value = (i64, f64)> {
    (0i64..1_000_000_000, -1.0e9f64..1.0e9f64)
}

proptest! {
    #[test]
    fn chunk_round_trip(samples in proptest::collection::vec(sample_strategy(), 1..200)) {
        let mut sorted: Vec<(i64, f64)> = samples;
        sorted.sort_by_key(|(timestamp, _)| *timestamp);
        sorted.dedup_by_key(|(timestamp, _)| *timestamp);
        let encoded = app::tsdb::chunk::encode(&sorted);
        let decoded = app::tsdb::chunk::decode(&encoded).expect("valid chunk");
        prop_assert_eq!(decoded, sorted);
    }

    #[test]
    fn chunk_decode_never_panics(bytes in proptest::collection::vec(any::<u8>(), 0..512)) {
        let _ = app::tsdb::chunk::decode(&bytes);
    }

    #[test]
    fn parsers_never_panic(input in ".*") {
        let _ = app::query::promql::parse(&input);
        let _ = app::query::promql::lexer::tokenize(&input);
        let _ = app::logs::query::parse(&input);
        let _ = app::traces::traceql::parse(&input);
        let _ = app::ingest::exposition::parse(&input);
    }

    #[test]
    fn logql_metric_parser_never_panics(input in ".*") {
        let _ = app::logs::metric::parse_metric(&input);
    }
}
