use axum::{
    Extension, Json, Router, extract::State, middleware::from_fn_with_state,
    response::Json as ResponseJson, routing::get,
};
use chrono::{DateTime, Duration, Utc};
use db::models::{scheduled_follow_up::ScheduledFollowUp, session::Session};
use deployment::Deployment;
use executors::profile::ExecutorProfileId;
use serde::Deserialize;
use ts_rs::TS;
use utils::response::ApiResponse;

use crate::{DeploymentImpl, error::ApiError, middleware::load_session_middleware};

/// How far in the future a send may be scheduled. The UI only offers the next
/// 24 hours; the slack absorbs clock skew between browser and server.
const MAX_SCHEDULE_AHEAD: Duration = Duration::minutes(24 * 60 + 5);
/// How far in the past a requested time may be (clock skew, request latency).
const PAST_GRACE: Duration = Duration::seconds(30);

/// Request body for scheduling a follow-up message
#[derive(Debug, Deserialize, TS)]
pub struct ScheduleFollowUpRequest {
    pub prompt: String,
    pub executor_profile_id: ExecutorProfileId,
    pub scheduled_for: DateTime<Utc>,
}

fn validate_schedule(
    payload: &ScheduleFollowUpRequest,
    now: DateTime<Utc>,
) -> Result<(), &'static str> {
    if payload.prompt.trim().is_empty() {
        return Err("Cannot schedule an empty message");
    }
    if payload.scheduled_for < now - PAST_GRACE {
        return Err("Scheduled time is in the past");
    }
    if payload.scheduled_for > now + MAX_SCHEDULE_AHEAD {
        return Err("Scheduled time must be within the next 24 hours");
    }
    Ok(())
}

/// Schedule a follow-up message to be sent at a future time, replacing any
/// existing schedule for the session
pub async fn schedule_follow_up(
    Extension(session): Extension<Session>,
    State(deployment): State<DeploymentImpl>,
    Json(payload): Json<ScheduleFollowUpRequest>,
) -> Result<ResponseJson<ApiResponse<Option<ScheduledFollowUp>>>, ApiError> {
    if let Err(msg) = validate_schedule(&payload, Utc::now()) {
        return Err(ApiError::BadRequest(msg.to_string()));
    }

    let pool = &deployment.db().pool;
    let scheduled = ScheduledFollowUp::upsert(
        pool,
        session.id,
        &payload.prompt,
        &payload.executor_profile_id,
        payload.scheduled_for,
    )
    .await?;
    ScheduledFollowUp::notify_task(pool, session.id).await?;

    deployment
        .track_if_analytics_allowed(
            "follow_up_scheduled",
            serde_json::json!({
                "session_id": session.id.to_string(),
                "workspace_id": session.workspace_id.to_string(),
            }),
        )
        .await;

    Ok(ResponseJson(ApiResponse::success(Some(scheduled))))
}

/// Cancel a scheduled follow-up message
pub async fn cancel_scheduled_follow_up(
    Extension(session): Extension<Session>,
    State(deployment): State<DeploymentImpl>,
) -> Result<ResponseJson<ApiResponse<Option<ScheduledFollowUp>>>, ApiError> {
    let pool = &deployment.db().pool;
    if ScheduledFollowUp::delete(pool, session.id).await? {
        ScheduledFollowUp::notify_task(pool, session.id).await?;
        deployment
            .track_if_analytics_allowed(
                "follow_up_schedule_cancelled",
                serde_json::json!({
                    "session_id": session.id.to_string(),
                    "workspace_id": session.workspace_id.to_string(),
                }),
            )
            .await;
    }
    Ok(ResponseJson(ApiResponse::success(None)))
}

/// Get the scheduled follow-up for a session, if any
pub async fn get_scheduled_follow_up(
    Extension(session): Extension<Session>,
    State(deployment): State<DeploymentImpl>,
) -> Result<ResponseJson<ApiResponse<Option<ScheduledFollowUp>>>, ApiError> {
    let scheduled =
        ScheduledFollowUp::find_by_session_id(&deployment.db().pool, session.id).await?;
    Ok(ResponseJson(ApiResponse::success(scheduled)))
}

pub fn router(deployment: &DeploymentImpl) -> Router<DeploymentImpl> {
    Router::new()
        .route(
            "/",
            get(get_scheduled_follow_up)
                .put(schedule_follow_up)
                .delete(cancel_scheduled_follow_up),
        )
        .layer(from_fn_with_state(
            deployment.clone(),
            load_session_middleware,
        ))
}

#[cfg(test)]
mod tests {
    use executors::executors::BaseCodingAgent;

    use super::*;

    fn request(prompt: &str, scheduled_for: DateTime<Utc>) -> ScheduleFollowUpRequest {
        ScheduleFollowUpRequest {
            prompt: prompt.to_string(),
            executor_profile_id: ExecutorProfileId {
                executor: BaseCodingAgent::ClaudeCode,
                variant: None,
            },
            scheduled_for,
        }
    }

    #[test]
    fn accepts_times_within_the_next_day() {
        let now = Utc::now();
        assert!(validate_schedule(&request("hi", now + Duration::hours(3)), now).is_ok());
        assert!(validate_schedule(&request("hi", now + Duration::hours(24)), now).is_ok());
    }

    #[test]
    fn tolerates_slightly_stale_times_but_not_old_ones() {
        let now = Utc::now();
        assert!(validate_schedule(&request("hi", now - Duration::seconds(10)), now).is_ok());
        assert!(validate_schedule(&request("hi", now - Duration::minutes(5)), now).is_err());
    }

    #[test]
    fn rejects_times_beyond_a_day() {
        let now = Utc::now();
        assert!(validate_schedule(&request("hi", now + Duration::hours(25)), now).is_err());
    }

    #[test]
    fn rejects_blank_prompts() {
        let now = Utc::now();
        assert!(validate_schedule(&request("  \n", now + Duration::hours(1)), now).is_err());
    }
}
