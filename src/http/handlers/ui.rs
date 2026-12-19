use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use serde_json::json;

use crate::tsdb;

async fn base_props() -> serde_json::Value {
    let projects = crate::models::Project::query()
        .order_by(crate::models::Project::id.asc())
        .get()
        .await
        .unwrap_or_default();
    let tenants: Vec<serde_json::Value> = tsdb::known_tenants()
        .into_iter()
        .map(|tenant| {
            let (series, samples) = tsdb::for_tenant(&tenant)
                .map(|handle| handle.head_stats())
                .unwrap_or((0, 0));
            json!({ "slug": tenant, "series": series, "samples": samples })
        })
        .collect();
    json!({
        "projects": projects,
        "tenants": tenants,
        "storageMode": super::tiering::storage_mode(),
        "version": env!("CARGO_PKG_VERSION"),
    })
}

#[laravel::auth::page(home)]
pub async fn overview() -> Page {
    let base = base_props().await;
    let projects = crate::models::Project::query().get().await.unwrap_or_default();
    let mut rules = 0usize;
    let mut firing = 0usize;
    for project in &projects {
        if let Ok(rows) = crate::models::AlertRule::query()
            .filter(crate::models::AlertRule::project_id.eq(project.id))
            .get()
            .await
        {
            rules += rows.len();
        }
        firing += crate::alerting::for_tenant(&project.slug).active().len();
    }
    inertia::render(
        "Overview",
        props! {
            projects => base["projects"].clone(),
            tenants => base["tenants"].clone(),
            storageMode => base["storageMode"].clone(),
            version => base["version"].clone(),
            alertRules => rules,
            activeAlerts => firing,
        },
    )
}

pub async fn explore_metrics() -> Page {
    let base = base_props().await;
    inertia::render(
        "Explore/Metrics",
        props! {
            projects => base["projects"].clone(),
            tenants => base["tenants"].clone(),
            storageMode => base["storageMode"].clone(),
            version => base["version"].clone(),
        },
    )
}

pub async fn explore_logs() -> Page {
    let base = base_props().await;
    inertia::render(
        "Explore/Logs",
        props! {
            projects => base["projects"].clone(),
            tenants => base["tenants"].clone(),
            storageMode => base["storageMode"].clone(),
            version => base["version"].clone(),
        },
    )
}

pub async fn explore_traces() -> Page {
    let base = base_props().await;
    inertia::render(
        "Explore/Traces",
        props! {
            projects => base["projects"].clone(),
            tenants => base["tenants"].clone(),
            storageMode => base["storageMode"].clone(),
            version => base["version"].clone(),
        },
    )
}

pub async fn alerts() -> Page {
    let base = base_props().await;
    inertia::render(
        "Alerts",
        props! {
            projects => base["projects"].clone(),
            tenants => base["tenants"].clone(),
            storageMode => base["storageMode"].clone(),
            version => base["version"].clone(),
        },
    )
}

pub async fn dashboards() -> Page {
    let base = base_props().await;
    inertia::render(
        "Dashboards/Index",
        props! {
            projects => base["projects"].clone(),
            tenants => base["tenants"].clone(),
            storageMode => base["storageMode"].clone(),
            version => base["version"].clone(),
        },
    )
}

pub async fn dashboard_show(Params(uid): Params<String>) -> Page {
    let base = base_props().await;
    inertia::render(
        "Dashboards/Show",
        props! {
            uid => uid,
            projects => base["projects"].clone(),
            tenants => base["tenants"].clone(),
            storageMode => base["storageMode"].clone(),
            version => base["version"].clone(),
        },
    )
}

pub async fn settings() -> Page {
    let base = base_props().await;
    inertia::render(
        "Settings",
        props! {
            projects => base["projects"].clone(),
            tenants => base["tenants"].clone(),
            storageMode => base["storageMode"].clone(),
            version => base["version"].clone(),
        },
    )
}
