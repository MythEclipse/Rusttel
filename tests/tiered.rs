use app::storage::ObjectStore;
use app::storage::s3::S3Store;
use app::storage::tier::{self, TierConfig, UploadPolicy};
use app::tsdb::Tsdb;
use app::tsdb::labels::Matcher;
use laravel::testing::prelude::*;

fn s3_configured() -> bool {
    let non_empty = |key: &str| {
        std::env::var(key)
            .map(|value| !value.trim().is_empty())
            .unwrap_or(false)
    };
    non_empty("AWS_BUCKET") && (non_empty("AWS_DEFAULT_REGION") || non_empty("AWS_REGION"))
}

#[laravel::test]
async fn s3_store_round_trip(_app: Application) {
    if !s3_configured() {
        eprintln!("skipping s3_store_round_trip: S3 is not configured");
        return;
    }
    let store = S3Store::new();
    let prefix = format!("tests/{}/", ulid::Ulid::generate().to_string().to_lowercase());
    let key = format!("{prefix}hello.txt");
    store.put(&key, b"hello s3".to_vec()).await.unwrap();
    assert!(store.exists(&key).await.unwrap());
    assert_eq!(store.get(&key).await.unwrap(), b"hello s3");
    let listed = store.list(&prefix).await.unwrap();
    assert_eq!(listed, vec![key.clone()]);
    store.delete(&key).await.unwrap();
    assert!(!store.exists(&key).await.unwrap());
}

#[laravel::test]
async fn tiered_upload_evict_and_prefetch(_app: Application) {
    if !s3_configured() {
        eprintln!("skipping tiered_upload_evict_and_prefetch: S3 is not configured");
        return;
    }
    let tenant = format!("tier-{}", ulid::Ulid::generate().to_string().to_lowercase());
    let root = std::env::temp_dir().join(format!("rusttel-tier-{}", ulid::Ulid::generate()));
    let store = S3Store::new();

    let tsdb = Tsdb::open(&root, &tenant).unwrap();
    let labels = vec![
        ("__name__".to_string(), "up".to_string()),
        ("job".to_string(), "api".to_string()),
    ];
    tsdb.append(labels, &[(1000, 1.0), (2000, 1.0)]).unwrap();
    let meta = tsdb.flush().unwrap().unwrap();

    let config = TierConfig {
        hot_retention_ms: 0,
        cold_retention_ms: 90 * 86_400_000,
        upload_policy: UploadPolicy::OnClose,
    };
    let now = 10_000;
    let uploaded = tier::upload_blocks(&tsdb, &store, &tenant, &config, now).await.unwrap();
    assert_eq!(uploaded, 1);
    let key = tier::block_key(&tenant, &meta.ulid, "meta.json");
    assert!(store.exists(&key).await.unwrap());

    let evicted = tier::evict_hot_blocks(&tsdb, &store, &tenant, &config, now)
        .await
        .unwrap();
    assert_eq!(evicted, 1);
    assert!(tsdb.local_blocks_meta().is_empty());
    assert!(tsdb.query(&[Matcher::equal("job", "api")], 0, 5000).unwrap().is_empty());

    let fetched = tier::prefetch_range(&tsdb, &store, &tenant, 0, 5000).await.unwrap();
    assert_eq!(fetched, 1);
    let rows = tsdb.query(&[Matcher::equal("job", "api")], 0, 5000).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].1.len(), 2);

    // Cleanup S3 objects and local files.
    let prefix = format!("{}/", tier::block_prefix(&tenant));
    for object in store.list(&prefix).await.unwrap() {
        let _ = store.delete(&object).await;
    }
    let _ = std::fs::remove_dir_all(&root);
}
