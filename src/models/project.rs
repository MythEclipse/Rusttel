use laravel::model::model;
use laravel::time::Timestamp;

#[model]
pub struct Project {
    pub id: u64,
    pub name: String,
    pub slug: String,
    pub description: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}
