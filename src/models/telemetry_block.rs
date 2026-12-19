use laravel::model::model;
use laravel::time::Timestamp;

#[model]
pub struct TelemetryBlock {
    pub id: u64,
    pub tenant: String,
    pub signal: String,
    pub block_ulid: String,
    pub min_time: i64,
    pub max_time: i64,
    pub series_count: i64,
    pub sample_count: i64,
    pub size_bytes: i64,
    pub checksum: String,
    pub location: String,
    pub s3_key: String,
    pub state: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}
