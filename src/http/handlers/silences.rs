use laravel::http::{Request, Response};
use laravel::model::create;
use laravel::prelude::*;
use regex::Regex;
use serde::Deserialize;
use serde_json::json;

use crate::models::Silence;

use super::auth::resolve_project;
use super::telemetry_common::{bad_request, internal_error, parse_json};

#[derive(Clone, Debug, Deserialize, serde::Serialize)]
pub struct SilenceMatcher {
    pub name: String,
    #[serde(default)]
    pub value: String,
    #[serde(default, alias = "isRegex")]
    pub is_regex: bool,
}

#[derive(Deserialize)]
struct SilenceInput {
    matchers: Option<Vec<SilenceMatcher>>,
    #[serde(alias = "startsAt")]
    starts_at: Option<i64>,
    #[serde(alias = "endsAt")]
    ends_at: Option<i64>,
    #[serde(alias = "createdBy")]
    created_by: Option<String>,
    comment: Option<String>,
}

pub fn matchers_match(matchers: &[SilenceMatcher], labels: &std::collections::BTreeMap<String, String>) -> bool {
    for matcher in matchers {
        let Some(value) = labels.get(&matcher.name) else {
            return false;
        };
        if matcher.is_regex {
            match Regex::new(&format!("^(?:{})$", matcher.value)) {
                Ok(regex) if regex.is_match(value) => {}
                _ => return false,
            }
        } else if value != &matcher.value {
            return false;
        }
    }
    true
}

/// IDs of active silences matching the given alert labels.
pub async fn active_silence_ids(
    project_id: u64,
    labels: &std::collections::BTreeMap<String, String>,
    now_ms: i64,
) -> Result<Vec<u64>, String> {
    let silences = Silence::query()
        .filter(Silence::project_id.eq(project_id))
        .get()
        .await
        .map_err(|error| error.to_string())?;
    Ok(silences
        .into_iter()
        .filter(|silence| silence.starts_at <= now_ms && now_ms <= silence.ends_at)
        .filter(|silence| {
            serde_json::from_value::<Vec<SilenceMatcher>>(silence.matchers.clone())
                .map(|matchers| matchers_match(&matchers, labels))
                .unwrap_or(false)
        })
        .map(|silence| silence.id)
        .collect())
}

pub async fn index(request: Request) -> Response {
    let project = match resolve_project(&request).await {
        Ok(project) => project,
        Err(response) => return response,
    };
    match Silence::query()
        .filter(Silence::project_id.eq(project.id))
        .order_by(Silence::id.desc())
        .get()
        .await
    {
        Ok(silences) => Json(json!({ "data": silences })).into_response(),
        Err(error) => internal_error(error.to_string()),
    }
}

pub async fn store(request: Request) -> Response {
    let project = match resolve_project(&request).await {
        Ok(project) => project,
        Err(response) => return response,
    };
    let input: SilenceInput = match parse_json(&request) {
        Ok(input) => input,
        Err(response) => return response,
    };
    let matchers = input.matchers.unwrap_or_default();
    if matchers.is_empty() {
        return bad_request("matchers are required");
    }
    for matcher in &matchers {
        if matcher.is_regex && Regex::new(&matcher.value).is_err() {
            return bad_request(format!("invalid regex matcher {:?}", matcher.value));
        }
    }
    let now = chrono::Utc::now().timestamp_millis();
    let starts_at = input.starts_at.unwrap_or(now);
    let ends_at = input.ends_at.unwrap_or(now + 3_600_000);
    if ends_at <= starts_at {
        return bad_request("endsAt must be after startsAt");
    }
    match create!(Silence {
        project_id: project.id,
        matchers: serde_json::to_value(&matchers).unwrap_or_else(|_| json!([])),
        starts_at,
        ends_at,
        created_by: input.created_by.unwrap_or_default(),
        comment: input.comment.unwrap_or_default(),
    })
    .await
    {
        Ok(silence) => (
            StatusCode::CREATED,
            Json(json!({ "data": silence, "silenceID": silence.id })),
        )
            .into_response(),
        Err(error) => internal_error(error.to_string()),
    }
}

pub async fn destroy(Params(id): Params<String>, request: Request) -> Response {
    let project = match resolve_project(&request).await {
        Ok(project) => project,
        Err(response) => return response,
    };
    let Ok(id) = id.parse::<u64>() else {
        return bad_request("invalid silence id");
    };
    match Silence::find(id).await {
        Ok(Some(silence)) if silence.project_id == project.id => match silence.delete().await {
            Ok(()) => StatusCode::NO_CONTENT.into_response(),
            Err(error) => internal_error(error.to_string()),
        },
        Ok(_) => (StatusCode::NOT_FOUND, Json(json!({ "error": "silence not found" }))).into_response(),
        Err(error) => internal_error(error.to_string()),
    }
}
