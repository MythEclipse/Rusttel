use laravel::model::model;
use laravel::time::Timestamp;

#[model]
pub struct RetentionPolicy {
    pub id: u64,
    pub project_id: u64,
    pub signal: String,
    pub hot_retention_seconds: i64,
    pub cold_retention_seconds: i64,
    pub upload_policy: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}
