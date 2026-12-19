use laravel::model::model;
use laravel::time::Timestamp;

#[model]
pub struct Dashboard {
    pub id: u64,
    pub project_id: u64,
    pub uid: String,
    pub title: String,
    pub panels: serde_json::Value,
    pub variables: Option<serde_json::Value>,
    pub folder: String,
    pub version: i64,
    pub tags: Option<serde_json::Value>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}
