//! Looptags (`docs/design/looptags.md`): the card's looptags for the UI, the
//! model aliases, and the one endpoint the MCP server forwards every looptag
//! tool call to.

use axum::{
    Json, Router,
    extract::{Path, Query, State},
    response::Json as ResponseJson,
    routing::{get, post, put},
};
use db::models::{looptag::LooptagEvent, session::Session, task::Task, workspace::Workspace};
use deployment::Deployment;
use executors::profile::ExecutorProfileId;
use local_deployment::looptags::{LooptagCaller, ModelAliasState, TaskLooptags};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use services::services::{config::save_config_to_file, looptags::definition::MODEL_ALIASES};
use ts_rs::TS;
use utils::{assets::config_path, response::ApiResponse};
use uuid::Uuid;

use crate::{DeploymentImpl, error::ApiError};

async fn load_task(deployment: &DeploymentImpl, task_id: Uuid) -> Result<Task, ApiError> {
    Task::find_by_id(&deployment.db().pool, task_id)
        .await?
        .ok_or_else(|| ApiError::BadRequest("Task not found".into()))
}

async fn operator(deployment: &DeploymentImpl, task: Task) -> Result<LooptagCaller, ApiError> {
    let workspace = Workspace::fetch_all(&deployment.db().pool, Some(task.id))
        .await?
        .into_iter()
        .next();
    Ok(LooptagCaller {
        task,
        workspace,
        session: None,
        looptag: None,
    })
}

pub async fn get_task_looptags(
    State(deployment): State<DeploymentImpl>,
    Path(task_id): Path<Uuid>,
) -> Result<ResponseJson<ApiResponse<TaskLooptags>>, ApiError> {
    let task = load_task(&deployment, task_id).await?;
    let state = deployment.local_container().task_looptags(&task).await?;
    Ok(ResponseJson(ApiResponse::success(state)))
}

#[derive(Debug, Deserialize, TS)]
pub struct AttachLooptagRequest {
    pub name: String,
    pub position: Option<usize>,
}

#[derive(Debug, Deserialize, TS)]
pub struct MoveLooptagRequest {
    pub position: usize,
}

async fn operator_tool(
    deployment: &DeploymentImpl,
    task_id: Uuid,
    tool: &str,
    args: Value,
) -> Result<ResponseJson<ApiResponse<TaskLooptags>>, ApiError> {
    let task = load_task(deployment, task_id).await?;
    let caller = operator(deployment, task.clone()).await?;
    let container = deployment.local_container();
    container
        .looptag_tool(&caller, tool, args)
        .await
        .map_err(ApiError::BadRequest)?;
    Ok(ResponseJson(ApiResponse::success(
        container.task_looptags(&task).await?,
    )))
}

pub async fn attach_looptag(
    State(deployment): State<DeploymentImpl>,
    Path(task_id): Path<Uuid>,
    Json(body): Json<AttachLooptagRequest>,
) -> Result<ResponseJson<ApiResponse<TaskLooptags>>, ApiError> {
    operator_tool(
        &deployment,
        task_id,
        "looptag_attach",
        serde_json::json!({"name": body.name, "position": body.position}),
    )
    .await
}

pub async fn detach_looptag(
    State(deployment): State<DeploymentImpl>,
    Path((task_id, name)): Path<(Uuid, String)>,
) -> Result<ResponseJson<ApiResponse<TaskLooptags>>, ApiError> {
    operator_tool(
        &deployment,
        task_id,
        "looptag_detach",
        serde_json::json!({"name": name}),
    )
    .await
}

pub async fn move_looptag(
    State(deployment): State<DeploymentImpl>,
    Path((task_id, name)): Path<(Uuid, String)>,
    Json(body): Json<MoveLooptagRequest>,
) -> Result<ResponseJson<ApiResponse<TaskLooptags>>, ApiError> {
    operator_tool(
        &deployment,
        task_id,
        "looptag_move",
        serde_json::json!({"name": name, "position": body.position}),
    )
    .await
}

pub async fn get_task_looptag_events(
    State(deployment): State<DeploymentImpl>,
    Path(task_id): Path<Uuid>,
) -> Result<ResponseJson<ApiResponse<Vec<LooptagEvent>>>, ApiError> {
    let events = LooptagEvent::find_by_task(&deployment.db().pool, task_id, 200).await?;
    Ok(ResponseJson(ApiResponse::success(events)))
}

pub async fn get_model_aliases(
    State(deployment): State<DeploymentImpl>,
) -> Result<ResponseJson<ApiResponse<ModelAliasState>>, ApiError> {
    Ok(ResponseJson(ApiResponse::success(
        deployment.local_container().looptag_alias_state().await?,
    )))
}

#[derive(Debug, Deserialize, TS)]
pub struct SetModelAliasRequest {
    /// `null` unmaps the alias.
    pub profile: Option<ExecutorProfileId>,
}

/// Map (or unmap) one alias, then run any firings that were waiting for it.
pub async fn set_model_alias(
    State(deployment): State<DeploymentImpl>,
    Path(alias): Path<String>,
    Json(body): Json<SetModelAliasRequest>,
) -> Result<ResponseJson<ApiResponse<ModelAliasState>>, ApiError> {
    if !MODEL_ALIASES.contains(&alias.as_str()) {
        return Err(ApiError::BadRequest(format!(
            "unknown alias `{alias}`; the aliases are {}",
            MODEL_ALIASES.join(", ")
        )));
    }
    let mut config = deployment.config().read().await.clone();
    match body.profile {
        Some(p) => config.model_aliases.insert(alias, p),
        None => config.model_aliases.remove(&alias),
    };
    save_config_to_file(&config, &config_path())
        .await
        .map_err(|e| ApiError::BadRequest(format!("Failed to save config: {e}")))?;
    *deployment.config().write().await = config;
    let container = deployment.local_container();
    container.looptag_resume_paused().await?;
    Ok(ResponseJson(ApiResponse::success(
        container.looptag_alias_state().await?,
    )))
}

#[derive(Debug, Deserialize)]
pub struct McpQuery {
    pub container_ref: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct McpLooptagStatus {
    pub enabled: bool,
}

/// Whether the MCP server should offer the looptag tools.
pub async fn mcp_status(
    State(deployment): State<DeploymentImpl>,
    Query(_q): Query<McpQuery>,
) -> ResponseJson<ApiResponse<McpLooptagStatus>> {
    ResponseJson(ApiResponse::success(McpLooptagStatus {
        enabled: deployment.local_container().looptags_enabled().await,
    }))
}

/// One looptag tool call from an agent, through its MCP server.
#[derive(Debug, Serialize, Deserialize)]
pub struct McpToolCall {
    /// The MCP server's working directory: identifies the workspace.
    pub container_ref: String,
    /// `LR_SESSION_ID`, when the agent CLI passed it on.
    pub session_id: Option<Uuid>,
    /// The MCP server's own pid: its ancestors include the agent process.
    pub pid: Option<u32>,
    pub tool: String,
    #[serde(default)]
    pub args: Value,
}

pub async fn mcp_tool(
    State(deployment): State<DeploymentImpl>,
    Json(call): Json<McpToolCall>,
) -> Result<ResponseJson<ApiResponse<Value>>, ApiError> {
    let pool = &deployment.db().pool;
    let container = deployment.local_container();
    if !container.looptags_enabled().await {
        return Err(ApiError::BadRequest(
            "Looptags are turned off in Loop Rodeo's settings".into(),
        ));
    }
    let info = Workspace::resolve_container_ref_by_prefix(pool, &call.container_ref)
        .await
        .map_err(|_| ApiError::BadRequest("Not running in a Loop Rodeo workspace".into()))?;
    let workspace = Workspace::find_by_id(pool, info.workspace_id)
        .await?
        .ok_or_else(|| ApiError::BadRequest("Workspace not found".into()))?;
    let task = load_task(&deployment, info.task_id).await?;
    let session = container
        .looptag_resolve_caller(&workspace, call.session_id, call.pid)
        .await;
    let looptag = session.as_ref().and_then(|s| s.looptag_name.clone());
    // Looptags act only in the card's newest attempt.
    let newest = Workspace::fetch_all(pool, Some(task.id))
        .await?
        .into_iter()
        .next();
    if newest.as_ref().map(|w| w.id) != Some(workspace.id) {
        return Err(ApiError::BadRequest(
            "Looptags act only in the card's newest attempt, and this is an older one".into(),
        ));
    }
    let caller = LooptagCaller {
        task,
        workspace: Some(workspace),
        session,
        looptag,
    };
    let result = container
        .looptag_tool(&caller, &call.tool, call.args)
        .await
        .map_err(ApiError::BadRequest)?;
    Ok(ResponseJson(ApiResponse::success(result)))
}

/// Stop whatever is running in one session: lets the operator stop a
/// looptag agent without stopping the card's main agent.
pub async fn stop_session(
    State(deployment): State<DeploymentImpl>,
    Path(session_id): Path<Uuid>,
) -> Result<ResponseJson<ApiResponse<()>>, ApiError> {
    Session::find_by_id(&deployment.db().pool, session_id)
        .await?
        .ok_or_else(|| ApiError::BadRequest("Session not found".into()))?;
    deployment
        .local_container()
        .stop_session(session_id)
        .await?;
    Ok(ResponseJson(ApiResponse::success(())))
}

pub fn router() -> Router<DeploymentImpl> {
    Router::new()
        .route(
            "/tasks/{task_id}/looptags",
            get(get_task_looptags).post(attach_looptag),
        )
        .route(
            "/tasks/{task_id}/looptags/{name}",
            axum::routing::delete(detach_looptag),
        )
        .route("/tasks/{task_id}/looptags/{name}/move", post(move_looptag))
        .route(
            "/tasks/{task_id}/looptag-events",
            get(get_task_looptag_events),
        )
        .route("/looptags/model-aliases", get(get_model_aliases))
        .route("/looptags/model-aliases/{alias}", put(set_model_alias))
        .route("/looptags/mcp", get(mcp_status))
        .route("/looptags/tool", post(mcp_tool))
        .route("/sessions/{session_id}/stop", post(stop_session))
}
