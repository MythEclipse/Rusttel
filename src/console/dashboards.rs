use std::path::PathBuf;

use laravel::console::{Console, command};
use laravel::model::{create, update};
use serde::Deserialize;
use serde_json::json;

use crate::models::Dashboard;

#[derive(Deserialize)]
struct DashboardFile {
    uid: String,
    title: String,
    #[serde(default)]
    panels: serde_json::Value,
    #[serde(default)]
    variables: Option<serde_json::Value>,
    #[serde(default)]
    folder: Option<String>,
    #[serde(default)]
    tags: Option<serde_json::Value>,
}

async fn project_for_slug(slug: &str) -> Result<crate::models::Project, String> {
    if let Some(project) = crate::models::Project::query()
        .filter(crate::models::Project::slug.eq(slug))
        .first()
        .await
        .map_err(|error| error.to_string())?
    {
        return Ok(project);
    }
    create!(crate::models::Project {
        name: slug.to_string(),
        slug: slug.to_string(),
        description: Some("provisioned project".to_string()),
    })
    .await
    .map_err(|error| error.to_string())
}

/// Load dashboard JSON files from a directory into a project (create or update by uid).
#[command("dashboards:provision")]
pub async fn dashboards_provision(
    /// Directory containing dashboard JSON files (default config/dashboards).
    #[arg(long)]
    dir: Option<PathBuf>,
    /// Project slug that owns the dashboards (default "default").
    #[arg(long, default_value = "default")]
    project: String,
    console: &mut Console,
) -> laravel::Result<()> {
    let dir = dir.unwrap_or_else(|| PathBuf::from("config/dashboards"));
    let project = project_for_slug(&project).await.map_err(laravel::Error::msg)?;
    let entries = match std::fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            console.info(format!("no dashboard directory at {}", dir.display()));
            return Ok(());
        }
        Err(error) => return Err(laravel::Error::msg(error.to_string())),
    };
    let mut paths: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("json"))
        .collect();
    paths.sort();
    let mut created = 0usize;
    let mut updated = 0usize;
    for path in paths {
        let text = std::fs::read_to_string(&path)
            .map_err(|error| laravel::Error::msg(format!("{}: {error}", path.display())))?;
        let file: DashboardFile =
            serde_json::from_str(&text).map_err(|error| laravel::Error::msg(format!("{}: {error}", path.display())))?;
        let existing = Dashboard::query()
            .filter(Dashboard::project_id.eq(project.id) & Dashboard::uid.eq(&file.uid))
            .first()
            .await
            .map_err(|error| laravel::Error::msg(error.to_string()))?;
        let panels = if file.panels.is_null() { json!([]) } else { file.panels };
        let folder = file.folder.unwrap_or_else(|| "General".to_string());
        match existing {
            Some(mut dashboard) => {
                let version = dashboard.version + 1;
                let title = file.title;
                update!(dashboard {
                    title,
                    panels,
                    variables: file.variables,
                    folder,
                    tags: file.tags,
                    version
                })
                .await
                .map_err(|error| laravel::Error::msg(error.to_string()))?;
                updated += 1;
            }
            None => {
                create!(Dashboard {
                    project_id: project.id,
                    uid: file.uid,
                    title: file.title,
                    panels,
                    variables: file.variables,
                    folder,
                    version: 1,
                    tags: file.tags,
                })
                .await
                .map_err(|error| laravel::Error::msg(error.to_string()))?;
                created += 1;
            }
        }
    }
    console.success(format!(
        "provisioned dashboards for project {}: {created} created, {updated} updated",
        project.slug
    ));
    Ok(())
}
