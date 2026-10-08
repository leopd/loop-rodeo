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
        Err(e) => Err(api_error_for_container_resolve(route, container_ref, e)),
    }
}

/// Map a failed container_ref lookup to a client-facing error.
///
/// `RowNotFound` is an expected miss (wrong cwd / stale path), not a server
/// fault — returning `ApiError::Database` made it an opaque 500.
fn api_error_for_container_resolve(
    route: &'static str,
    container_ref: &str,
    e: sqlx::Error,
) -> ApiError {
    match e {
        sqlx::Error::RowNotFound => {
            tracing::error!(
                %route,
                container_ref,
                "no workspace matches container_ref"
            );
            ApiError::BadRequest(format!(
                "no workspace found for container_ref '{container_ref}'"
            ))
        }
        other => {
            tracing::error!(
                %route,
                container_ref,
                error = %other,
                "database error resolving container_ref"
            );
            ApiError::Database(other)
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

#[cfg(test)]
mod tests {
    use axum::{http::StatusCode, response::IntoResponse};
    use db::models::{
        project::{CreateProject, Project},
        task::{CreateTask, Task},
        workspace::{CreateWorkspace, Workspace},
    };
    use sqlx::{
        SqlitePool,
        sqlite::{SqliteConnectOptions, SqlitePoolOptions},
    };
    use uuid::Uuid;

    use super::*;

    async fn test_pool() -> SqlitePool {
        let options = SqliteConnectOptions::new()
            .filename(":memory:")
            .create_if_missing(true);
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await
            .expect("in-memory sqlite");
        sqlx::migrate!("../db/migrations")
            .run(&pool)
            .await
            .expect("migrations");
        pool
    }

    #[test]
    fn missing_workspace_is_bad_request_not_500() {
        let err = api_error_for_container_resolve(
            "containers/attempt-context",
            "/tmp/vk-worktree/vibe-kanban",
            sqlx::Error::RowNotFound,
        );
        match &err {
            ApiError::BadRequest(msg) => {
                assert!(msg.contains("/tmp/vk-worktree/vibe-kanban"));
            }
            other => panic!("expected BadRequest, got {other:?}"),
        }
        let response = err.into_response();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn attempt_context_resolves_repo_subdir_via_prefix() {
        let pool = test_pool().await;
        let project_id = Uuid::new_v4();
        Project::create(
            &pool,
            &CreateProject {
                name: "p".to_string(),
                repositories: vec![],
            },
            project_id,
        )
        .await
        .unwrap();
        let task_id = Uuid::new_v4();
        Task::create(
            &pool,
            &CreateTask::from_title_description(project_id, "t".to_string(), None),
            task_id,
        )
        .await
        .unwrap();
        let workspace_id = Uuid::new_v4();
        Workspace::create(
            &pool,
            &CreateWorkspace {
                branch: "main".to_string(),
                agent_working_dir: Some("vibe-kanban".to_string()),
            },
            workspace_id,
            task_id,
        )
        .await
        .unwrap();
        Workspace::update_container_ref(&pool, workspace_id, "/tmp/vk-worktree")
            .await
            .unwrap();

        let info = resolve_workspace_for_container_ref(
            &pool,
            "/tmp/vk-worktree/vibe-kanban",
            "containers/attempt-context",
        )
        .await
        .expect("MCP cwd (repo subdir) must resolve");
        assert_eq!(info.workspace_id, workspace_id);
    }
}
