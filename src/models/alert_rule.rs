use laravel::model::model;
use laravel::time::Timestamp;

#[model]
pub struct AlertRule {
    pub id: u64,
    pub project_id: u64,
    pub name: String,
    #[column("query")]
    pub promql: String,
    pub for_seconds: i64,
    pub keep_firing_for_seconds: i64,
    pub labels: serde_json::Value,
    pub annotations: serde_json::Value,
    pub enabled: bool,
    pub kind: String,
    pub record: Option<String>,
    pub group_name: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}
