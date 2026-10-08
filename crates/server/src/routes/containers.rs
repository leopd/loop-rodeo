use axum::{
    Router,
    extract::{Query, State},
    response::Json as ResponseJson,
    routing::get,
};
use db::models::workspace::{Workspace, WorkspaceContext};
use deployment::Deployment;
use serde::{Deserialize, Serialize};
use utils::response::ApiResponse;
use uuid::Uuid;

use crate::{DeploymentImpl, error::ApiError};

#[derive(Debug, Deserialize, Serialize)]
pub struct ContainerQuery {
    #[serde(rename = "ref")]
    pub container_ref: String,
}

#[derive(Debug, Serialize)]
pub struct ContainerInfo {
    pub project_id: Uuid,
    pub task_id: Uuid,
    pub attempt_id: Uuid,
}

pub async fn get_container_info(
    Query(query): Query<ContainerQuery>,
    State(deployment): State<DeploymentImpl>,
) -> Result<ResponseJson<ApiResponse<ContainerInfo>>, ApiError> {
    let info = resolve_workspace_for_container_ref(
        &deployment.db().pool,
        &query.container_ref,
        "containers/info",
    )
    .await?;

    Ok(ResponseJson(ApiResponse::success(ContainerInfo {
        project_id: info.project_id,
        task_id: info.task_id,
        attempt_id: info.workspace_id,
    })))
}

pub async fn get_context(
    State(deployment): State<DeploymentImpl>,
    Query(payload): Query<ContainerQuery>,
) -> Result<ResponseJson<ApiResponse<WorkspaceContext>>, ApiError> {
    // MCP and the agent cwd are often the repo subfolder
    // (`container_ref/agent_working_dir`), not the workspace root stored on
    // `workspaces.container_ref`. Exact match alone 500s as DatabaseError.
    let info = resolve_workspace_for_container_ref(
        &deployment.db().pool,
        &payload.container_ref,
        "containers/attempt-context",
    )
    .await?;

    let ctx = Workspace::load_context(
        &deployment.db().pool,
        info.workspace_id,
        info.task_id,
        info.project_id,
    )
    .await?;
    Ok(ResponseJson(ApiResponse::success(ctx)))
}

async fn resolve_workspace_for_container_ref(
    pool: &sqlx::SqlitePool,
    container_ref: &str,
    route: &'static str,
) -> Result<db::models::workspace::ContainerInfo, ApiError> {
    match Workspace::resolve_container_ref_by_prefix(pool, container_ref).await {
        Ok(info) => Ok(info),
        Err(sqlx::Error::RowNotFound) => {
            tracing::error!(
                %route,
                container_ref,
                "no workspace matches container_ref"
            );
            Err(ApiError::BadRequest(format!(
                "no workspace found for container_ref '{container_ref}'"
            )))
        }
        Err(e) => {
            tracing::error!(
                %route,
                container_ref,
                error = %e,
                "database error resolving container_ref"
            );
            Err(ApiError::Database(e))
        }
    }
}

pub fn router(_deployment: &DeploymentImpl) -> Router<DeploymentImpl> {
    Router::new()
        // NOTE: /containers/info is required by the VSCode extension (vibe-kanban-vscode)
        // to auto-detect workspaces. It maps workspace_id to attempt_id for compatibility.
        // Do not remove this endpoint without updating the extension.
        .route("/containers/info", get(get_container_info))
        .route("/containers/attempt-context", get(get_context))
}
