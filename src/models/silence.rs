use laravel::model::model;
use laravel::time::Timestamp;

#[model]
pub struct Silence {
    pub id: u64,
    pub project_id: u64,
    pub matchers: serde_json::Value,
    pub starts_at: i64,
    pub ends_at: i64,
    pub created_by: String,
    pub comment: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}
