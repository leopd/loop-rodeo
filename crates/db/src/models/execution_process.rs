use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Utc};
use executors::{
    actions::{ExecutorAction, ExecutorActionType},
    profile::ExecutorProfileId,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::{FromRow, SqlitePool, Type};
use thiserror::Error;
use ts_rs::TS;
use uuid::Uuid;

use super::{
    execution_process_repo_state::{CreateExecutionProcessRepoState, ExecutionProcessRepoState},
    project::Project,
    repo::Repo,
    session::Session,
    task::Task,
    workspace::Workspace,
    workspace_repo::WorkspaceRepo,
};

#[derive(Debug, Error)]
pub enum ExecutionProcessError {
    #[error(transparent)]
    Database(#[from] sqlx::Error),
    #[error("Execution process not found")]
    ExecutionProcessNotFound,
    #[error("Failed to create execution process: {0}")]
    CreateFailed(String),
    #[error("Failed to update execution process: {0}")]
    UpdateFailed(String),
    #[error("Invalid executor action format")]
    InvalidExecutorAction,
    #[error("Validation error: {0}")]
    ValidationError(String),
}

#[derive(Debug, Clone, Type, Serialize, Deserialize, PartialEq, TS)]
#[sqlx(type_name = "execution_process_status", rename_all = "lowercase")]
#[serde(rename_all = "lowercase")]
#[ts(use_ts_enum)]
pub enum ExecutionProcessStatus {
    Running,
    Completed,
    Failed,
    Killed,
}

#[derive(Debug, Clone, Type, Serialize, Deserialize, PartialEq, TS)]
#[sqlx(type_name = "execution_process_run_reason", rename_all = "lowercase")]
#[serde(rename_all = "lowercase")]
pub enum ExecutionProcessRunReason {
    SetupScript,
    CleanupScript,
    ArchiveScript,
    CodingAgent,
    DevServer,
}

#[derive(Debug, Clone, FromRow, Serialize, Deserialize, TS)]
pub struct ExecutionProcess {
    pub id: Uuid,
    pub session_id: Uuid,
    pub run_reason: ExecutionProcessRunReason,
    #[ts(type = "ExecutorAction")]
    pub executor_action: sqlx::types::Json<ExecutorActionField>,
    pub status: ExecutionProcessStatus,
    pub exit_code: Option<i64>,
    /// dropped: true if this process is excluded from the current
    /// history view (due to restore/trimming). Hidden from logs/timeline;
    /// still listed in the Processes tab.
    pub dropped: bool,
    pub started_at: DateTime<Utc>,
    pub completed_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Deserialize, TS)]
pub struct CreateExecutionProcess {
    pub session_id: Uuid,
    pub executor_action: ExecutorAction,
    pub run_reason: ExecutionProcessRunReason,
}

#[derive(Debug, Deserialize, TS)]
#[allow(dead_code)]
pub struct UpdateExecutionProcess {
    pub status: Option<ExecutionProcessStatus>,
    pub exit_code: Option<i64>,
    pub completed_at: Option<DateTime<Utc>>,
}

#[derive(Debug)]
pub struct ExecutionContext {
    pub execution_process: ExecutionProcess,
    pub session: Session,
    pub workspace: Workspace,
    pub task: Task,
    pub project: Project,
    pub repos: Vec<Repo>,
}

/// Summary info about the latest execution process for a workspace
#[derive(Debug, Clone, FromRow)]
pub struct LatestProcessInfo {
    pub workspace_id: Uuid,
    pub execution_process_id: Uuid,
    pub session_id: Uuid,
    pub status: ExecutionProcessStatus,
    pub completed_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ExecutorActionField {
    ExecutorAction(ExecutorAction),
    Other(Value),
}

#[derive(Debug, Clone)]
pub struct MissingBeforeContext {
    pub id: Uuid,
    pub session_id: Uuid,
    pub workspace_id: Uuid,
    pub repo_id: Uuid,
    pub prev_after_head_commit: Option<String>,
    pub target_branch: String,
    pub repo_path: Option<String>,
}

impl ExecutionProcess {
    /// Find execution process by ID
    pub async fn find_by_id(pool: &SqlitePool, id: Uuid) -> Result<Option<Self>, sqlx::Error> {
        sqlx::query_as!(
            ExecutionProcess,
            r#"SELECT
                    ep.id as "id!: Uuid",
                    ep.session_id as "session_id!: Uuid",
                    ep.run_reason as "run_reason!: ExecutionProcessRunReason",
                    ep.executor_action as "executor_action!: sqlx::types::Json<ExecutorActionField>",
                    ep.status as "status!: ExecutionProcessStatus",
                    ep.exit_code,
                    ep.dropped as "dropped!: bool",
                    ep.started_at as "started_at!: DateTime<Utc>",
                    ep.completed_at as "completed_at?: DateTime<Utc>",
                    ep.created_at as "created_at!: DateTime<Utc>",
                    ep.updated_at as "updated_at!: DateTime<Utc>"
               FROM execution_processes ep WHERE ep.id = ?"#,
            id
        )
        .fetch_optional(pool)
        .await
    }

    /// Context for backfilling before_head_commit for legacy rows
    /// List processes that have after_head_commit set but missing before_head_commit, with join context
    pub async fn list_missing_before_context(
        pool: &SqlitePool,
    ) -> Result<Vec<MissingBeforeContext>, sqlx::Error> {
        let rows = sqlx::query!(
            r#"SELECT
                ep.id                         as "id!: Uuid",
                ep.session_id                 as "session_id!: Uuid",
                s.workspace_id                as "workspace_id!: Uuid",
                eprs.repo_id                  as "repo_id!: Uuid",
                eprs.after_head_commit        as after_head_commit,
                prev.after_head_commit        as prev_after_head_commit,
                wr.target_branch              as "target_branch!",
                r.path                        as repo_path
            FROM execution_processes ep
            JOIN sessions s ON s.id = ep.session_id
            JOIN execution_process_repo_states eprs ON eprs.execution_process_id = ep.id
            JOIN repos r ON r.id = eprs.repo_id
            JOIN workspaces w ON w.id = s.workspace_id
            JOIN workspace_repos wr ON wr.workspace_id = w.id AND wr.repo_id = eprs.repo_id
            LEFT JOIN execution_process_repo_states prev
              ON prev.execution_process_id = (
                   SELECT id FROM execution_processes
                     WHERE session_id = ep.session_id
                       AND created_at < ep.created_at
                     ORDER BY created_at DESC
                     LIMIT 1
               )
              AND prev.repo_id = eprs.repo_id
            WHERE eprs.before_head_commit IS NULL
              AND eprs.after_head_commit IS NOT NULL"#
        )
        .fetch_all(pool)
        .await?;

        let result = rows
            .into_iter()
            .map(|r| MissingBeforeContext {
                id: r.id,
                session_id: r.session_id,
                workspace_id: r.workspace_id,
                repo_id: r.repo_id,
                prev_after_head_commit: r.prev_after_head_commit,
                target_branch: r.target_branch,
                repo_path: Some(r.repo_path),
            })
            .collect();
        Ok(result)
    }

    /// Find execution process by rowid
    pub async fn find_by_rowid(pool: &SqlitePool, rowid: i64) -> Result<Option<Self>, sqlx::Error> {
        sqlx::query_as!(
            ExecutionProcess,
            r#"SELECT
                    ep.id as "id!: Uuid",
                    ep.session_id as "session_id!: Uuid",
                    ep.run_reason as "run_reason!: ExecutionProcessRunReason",
                    ep.executor_action as "executor_action!: sqlx::types::Json<ExecutorActionField>",
                    ep.status as "status!: ExecutionProcessStatus",
                    ep.exit_code,
                    ep.dropped as "dropped!: bool",
                    ep.started_at as "started_at!: DateTime<Utc>",
                    ep.completed_at as "completed_at?: DateTime<Utc>",
                    ep.created_at as "created_at!: DateTime<Utc>",
                    ep.updated_at as "updated_at!: DateTime<Utc>"
               FROM execution_processes ep WHERE ep.rowid = ?"#,
            rowid
        )
        .fetch_optional(pool)
        .await
    }

    /// Find all execution processes for a session (optionally include soft-deleted)
    pub async fn find_by_session_id(
        pool: &SqlitePool,
        session_id: Uuid,
        show_soft_deleted: bool,
    ) -> Result<Vec<Self>, sqlx::Error> {
        sqlx::query_as!(
            ExecutionProcess,
            r#"SELECT
                      ep.id              as "id!: Uuid",
                      ep.session_id      as "session_id!: Uuid",
                      ep.run_reason      as "run_reason!: ExecutionProcessRunReason",
                      ep.executor_action as "executor_action!: sqlx::types::Json<ExecutorActionField>",
                      ep.status          as "status!: ExecutionProcessStatus",
                      ep.exit_code,
                      ep.dropped as "dropped!: bool",
                      ep.started_at      as "started_at!: DateTime<Utc>",
                      ep.completed_at    as "completed_at?: DateTime<Utc>",
                      ep.created_at      as "created_at!: DateTime<Utc>",
                      ep.updated_at      as "updated_at!: DateTime<Utc>"
               FROM execution_processes ep
               WHERE ep.session_id = ?
                 AND (? OR ep.dropped = FALSE)
               ORDER BY ep.created_at ASC"#,
            session_id,
            show_soft_deleted
        )
        .fetch_all(pool)
        .await
    }

    /// Find running execution processes
    pub async fn find_running(pool: &SqlitePool) -> Result<Vec<Self>, sqlx::Error> {
        sqlx::query_as!(
            ExecutionProcess,
            r#"SELECT
                    ep.id as "id!: Uuid",
                    ep.session_id as "session_id!: Uuid",
                    ep.run_reason as "run_reason!: ExecutionProcessRunReason",
                    ep.executor_action as "executor_action!: sqlx::types::Json<ExecutorActionField>",
                    ep.status as "status!: ExecutionProcessStatus",
                    ep.exit_code,
                    ep.dropped as "dropped!: bool",
                    ep.started_at as "started_at!: DateTime<Utc>",
                    ep.completed_at as "completed_at?: DateTime<Utc>",
                    ep.created_at as "created_at!: DateTime<Utc>",
                    ep.updated_at as "updated_at!: DateTime<Utc>"
               FROM execution_processes ep WHERE ep.status = 'running' ORDER BY ep.created_at ASC"#,
        )
        .fetch_all(pool)
        .await
    }

    /// Find running dev servers for a specific project
    pub async fn find_running_dev_servers_by_project(
        pool: &SqlitePool,
        project_id: Uuid,
    ) -> Result<Vec<Self>, sqlx::Error> {
        sqlx::query_as!(
            ExecutionProcess,
            r#"SELECT ep.id as "id!: Uuid", ep.session_id as "session_id!: Uuid", ep.run_reason as "run_reason!: ExecutionProcessRunReason", ep.executor_action as "executor_action!: sqlx::types::Json<ExecutorActionField>",
                      ep.status as "status!: ExecutionProcessStatus", ep.exit_code,
                      ep.dropped as "dropped!: bool", ep.started_at as "started_at!: DateTime<Utc>", ep.completed_at as "completed_at?: DateTime<Utc>", ep.created_at as "created_at!: DateTime<Utc>", ep.updated_at as "updated_at!: DateTime<Utc>"
               FROM execution_processes ep
               JOIN sessions s ON ep.session_id = s.id
               JOIN workspaces w ON s.workspace_id = w.id
               JOIN tasks t ON w.task_id = t.id
               WHERE ep.status = 'running' AND ep.run_reason = 'devserver' AND t.project_id = ?
               ORDER BY ep.created_at ASC"#,
            project_id
        )
        .fetch_all(pool)
        .await
    }

    /// Check if there are running processes (excluding dev servers) for a workspace (across all sessions)
    pub async fn has_running_non_dev_server_processes_for_workspace(
        pool: &SqlitePool,
        workspace_id: Uuid,
    ) -> Result<bool, sqlx::Error> {
        let count: i64 = sqlx::query_scalar!(
            r#"SELECT COUNT(*) as "count!: i64"
               FROM execution_processes ep
               JOIN sessions s ON ep.session_id = s.id
               WHERE s.workspace_id = $1
                 AND ep.status = 'running'
                 AND ep.run_reason != 'devserver'"#,
            workspace_id
        )
        .fetch_one(pool)
        .await?;
        Ok(count > 0)
    }

    /// Find the running coding-agent process for a workspace: the main agent's
    /// if it is running, otherwise the newest looptag agent's.
    ///
    /// Used to attach an out-of-band request (e.g. a question arriving over MCP
    /// from a separate process) to the conversation it belongs to. Dev servers
    /// and scripts are excluded: only a coding agent can be waiting on an answer.
    ///
    /// Composed from `find_running` plus a session lookup rather than its own
    /// query, so it needs no addition to the SQLx offline cache. There are only
    /// ever a handful of running processes, so the extra lookups are immaterial.
    pub async fn find_running_coding_agent_for_workspace(
        pool: &SqlitePool,
        workspace_id: Uuid,
    ) -> Result<Option<Self>, sqlx::Error> {
        let running = Self::find_running(pool).await?;
        // (is a looptag agent, process): a main agent wins over a looptag
        // agent, then the newest wins.
        let mut best: Option<(bool, Self)> = None;

        for process in running {
            if process.run_reason != ExecutionProcessRunReason::CodingAgent {
                continue;
            }
            let Some(session) =
                crate::models::session::Session::find_by_id(pool, process.session_id).await?
            else {
                continue;
            };
            if session.workspace_id != workspace_id {
                continue;
            }
            let looptag = session.is_looptag();
            let better = match &best {
                None => true,
                Some((best_looptag, current)) => {
                    (!looptag && *best_looptag)
                        || (looptag == *best_looptag && process.created_at > current.created_at)
                }
            };
            if better {
                best = Some((looptag, process));
            }
        }

        Ok(best.map(|(_, process)| process))
    }

    /// The running coding-agent process of one session, if any.
    pub async fn find_running_coding_agent_for_session(
        pool: &SqlitePool,
        session_id: Uuid,
    ) -> Result<Option<Self>, sqlx::Error> {
        Ok(Self::find_running(pool).await?.into_iter().find(|p| {
            p.session_id == session_id && p.run_reason == ExecutionProcessRunReason::CodingAgent
        }))
    }

    /// Find running dev servers for a specific workspace (across all sessions)
    pub async fn find_running_dev_servers_by_workspace(
        pool: &SqlitePool,
        workspace_id: Uuid,
    ) -> Result<Vec<Self>, sqlx::Error> {
        sqlx::query_as!(
            ExecutionProcess,
            r#"
        SELECT
            ep.id as "id!: Uuid",
            ep.session_id as "session_id!: Uuid",
            ep.run_reason as "run_reason!: ExecutionProcessRunReason",
            ep.executor_action as "executor_action!: sqlx::types::Json<ExecutorActionField>",
            ep.status as "status!: ExecutionProcessStatus",
            ep.exit_code,
            ep.dropped as "dropped!: bool",
            ep.started_at as "started_at!: DateTime<Utc>",
            ep.completed_at as "completed_at?: DateTime<Utc>",
            ep.created_at as "created_at!: DateTime<Utc>",
            ep.updated_at as "updated_at!: DateTime<Utc>"
        FROM execution_processes ep
        JOIN sessions s ON ep.session_id = s.id
        WHERE s.workspace_id = ?
          AND ep.status = 'running'
          AND ep.run_reason = 'devserver'
        ORDER BY ep.created_at DESC
        "#,
            workspace_id
        )
        .fetch_all(pool)
        .await
    }

    /// Find latest execution process by session and run reason
    pub async fn find_latest_by_session_and_run_reason(
        pool: &SqlitePool,
        session_id: Uuid,
        run_reason: &ExecutionProcessRunReason,
    ) -> Result<Option<Self>, sqlx::Error> {
        sqlx::query_as!(
            ExecutionProcess,
            r#"SELECT
                    ep.id as "id!: Uuid",
                    ep.session_id as "session_id!: Uuid",
                    ep.run_reason as "run_reason!: ExecutionProcessRunReason",
                    ep.executor_action as "executor_action!: sqlx::types::Json<ExecutorActionField>",
                    ep.status as "status!: ExecutionProcessStatus",
                    ep.exit_code,
                    ep.dropped as "dropped!: bool",
                    ep.started_at as "started_at!: DateTime<Utc>",
                    ep.completed_at as "completed_at?: DateTime<Utc>",
                    ep.created_at as "created_at!: DateTime<Utc>",
                    ep.updated_at as "updated_at!: DateTime<Utc>"
               FROM execution_processes ep
               WHERE ep.session_id = ? AND ep.run_reason = ? AND ep.dropped = FALSE
               ORDER BY ep.created_at DESC LIMIT 1"#,
            session_id,
            run_reason
        )
        .fetch_optional(pool)
        .await
    }

    /// Find latest execution process by workspace and run reason (across all sessions)
    pub async fn find_latest_by_workspace_and_run_reason(
        pool: &SqlitePool,
        workspace_id: Uuid,
        run_reason: &ExecutionProcessRunReason,
    ) -> Result<Option<Self>, sqlx::Error> {
        sqlx::query_as!(
            ExecutionProcess,
            r#"SELECT
                    ep.id as "id!: Uuid",
                    ep.session_id as "session_id!: Uuid",
                    ep.run_reason as "run_reason!: ExecutionProcessRunReason",
                    ep.executor_action as "executor_action!: sqlx::types::Json<ExecutorActionField>",
                    ep.status as "status!: ExecutionProcessStatus",
                    ep.exit_code,
                    ep.dropped as "dropped!: bool",
                    ep.started_at as "started_at!: DateTime<Utc>",
                    ep.completed_at as "completed_at?: DateTime<Utc>",
                    ep.created_at as "created_at!: DateTime<Utc>",
                    ep.updated_at as "updated_at!: DateTime<Utc>"
               FROM execution_processes ep
               JOIN sessions s ON ep.session_id = s.id
               WHERE s.workspace_id = ? AND ep.run_reason = ? AND ep.dropped = FALSE
               ORDER BY ep.created_at DESC LIMIT 1"#,
            workspace_id,
            run_reason
        )
        .fetch_optional(pool)
        .await
    }

    /// Create a new execution process
    ///
    /// Note: We intentionally avoid using a transaction here. SQLite update
    /// hooks fire during transactions (before commit), and the hook spawns an
    /// async task that queries `find_by_rowid` on a different connection.
    /// If we used a transaction, that query would not see the uncommitted row,
    /// causing the WebSocket event to be lost.
    pub async fn create(
        pool: &SqlitePool,
        data: &CreateExecutionProcess,
        process_id: Uuid,
        repo_states: &[CreateExecutionProcessRepoState],
    ) -> Result<Self, sqlx::Error> {
        let now = Utc::now();
        let executor_action_json = sqlx::types::Json(&data.executor_action);

        sqlx::query!(
            r#"INSERT INTO execution_processes (
                    id, session_id, run_reason, executor_action,
                    status, exit_code, started_at, completed_at, created_at, updated_at
                ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"#,
            process_id,
            data.session_id,
            data.run_reason,
            executor_action_json,
            ExecutionProcessStatus::Running,
            None::<i64>,
            now,
            None::<DateTime<Utc>>,
            now,
            now
        )
        .execute(pool)
        .await?;

        ExecutionProcessRepoState::create_many(pool, process_id, repo_states).await?;

        Self::find_by_id(pool, process_id)
            .await?
            .ok_or(sqlx::Error::RowNotFound)
    }

    pub async fn was_stopped(pool: &SqlitePool, id: Uuid) -> bool {
        if let Ok(exp_process) = Self::find_by_id(pool, id).await
            && exp_process.is_some_and(|ep| {
                ep.status == ExecutionProcessStatus::Killed
                    || ep.status == ExecutionProcessStatus::Completed
            })
        {
            return true;
        }
        false
    }

    /// Update execution process status and completion info
    pub async fn update_completion(
        pool: &SqlitePool,
        id: Uuid,
        status: ExecutionProcessStatus,
        exit_code: Option<i64>,
    ) -> Result<(), sqlx::Error> {
        let completed_at = if matches!(status, ExecutionProcessStatus::Running) {
            None
        } else {
            Some(Utc::now())
        };

        sqlx::query!(
            r#"UPDATE execution_processes
               SET status = $1, exit_code = $2, completed_at = $3
               WHERE id = $4"#,
            status,
            exit_code,
            completed_at,
            id
        )
        .execute(pool)
        .await?;

        Ok(())
    }

    pub fn executor_action(&self) -> Result<&ExecutorAction, anyhow::Error> {
        match &self.executor_action.0 {
            ExecutorActionField::ExecutorAction(action) => Ok(action),
            ExecutorActionField::Other(_) => Err(anyhow::anyhow!(
                "Executor action is not a valid ExecutorAction JSON object"
            )),
        }
    }

    /// Soft-drop processes at and after the specified boundary (inclusive)
    pub async fn drop_at_and_after(
        pool: &SqlitePool,
        session_id: Uuid,
        boundary_process_id: Uuid,
    ) -> Result<i64, sqlx::Error> {
        let result = sqlx::query!(
            r#"UPDATE execution_processes
               SET dropped = TRUE
             WHERE session_id = $1
               AND created_at >= (SELECT created_at FROM execution_processes WHERE id = $2)
               AND dropped = FALSE"#,
            session_id,
            boundary_process_id
        )
        .execute(pool)
        .await?;
        Ok(result.rows_affected() as i64)
    }

    /// Find the previous process's after_head_commit before the given boundary process
    /// for a specific repository
    pub async fn find_prev_after_head_commit(
        pool: &SqlitePool,
        session_id: Uuid,
        boundary_process_id: Uuid,
        repo_id: Uuid,
    ) -> Result<Option<String>, sqlx::Error> {
        let result = sqlx::query_scalar!(
            r#"SELECT eprs.after_head_commit
               FROM execution_process_repo_states eprs
               JOIN execution_processes ep ON ep.id = eprs.execution_process_id
              WHERE ep.session_id = $1
                AND eprs.repo_id = $2
                AND ep.created_at < (SELECT created_at FROM execution_processes WHERE id = $3)
              ORDER BY ep.created_at DESC
              LIMIT 1"#,
            session_id,
            repo_id,
            boundary_process_id
        )
        .fetch_optional(pool)
        .await?;
        Ok(result.flatten())
    }

    /// Get the parent Session for this execution process
    pub async fn parent_session(&self, pool: &SqlitePool) -> Result<Option<Session>, sqlx::Error> {
        Session::find_by_id(pool, self.session_id).await
    }

    /// Get both the parent Workspace and Session for this execution process
    pub async fn parent_workspace_and_session(
        &self,
        pool: &SqlitePool,
    ) -> Result<Option<(Workspace, Session)>, sqlx::Error> {
        let session = match Session::find_by_id(pool, self.session_id).await? {
            Some(s) => s,
            None => return Ok(None),
        };
        let workspace = match Workspace::find_by_id(pool, session.workspace_id).await? {
            Some(w) => w,
            None => return Ok(None),
        };
        Ok(Some((workspace, session)))
    }

    /// Load execution context with related session, workspace, task, project, and repos
    pub async fn load_context(
        pool: &SqlitePool,
        exec_id: Uuid,
    ) -> Result<ExecutionContext, sqlx::Error> {
        let execution_process = Self::find_by_id(pool, exec_id)
            .await?
            .ok_or(sqlx::Error::RowNotFound)?;

        let session = Session::find_by_id(pool, execution_process.session_id)
            .await?
            .ok_or(sqlx::Error::RowNotFound)?;

        let workspace = Workspace::find_by_id(pool, session.workspace_id)
            .await?
            .ok_or(sqlx::Error::RowNotFound)?;

        let task = Task::find_by_id(pool, workspace.task_id)
            .await?
            .ok_or(sqlx::Error::RowNotFound)?;

        let project = Project::find_by_id(pool, task.project_id)
            .await?
            .ok_or(sqlx::Error::RowNotFound)?;

        let repos = WorkspaceRepo::find_repos_for_workspace(pool, workspace.id).await?;

        Ok(ExecutionContext {
            execution_process,
            session,
            workspace,
            task,
            project,
            repos,
        })
    }

    /// Fetch the latest CodingAgent executor profile for a session.
    /// Returns None if no CodingAgent execution process exists for this session.
    pub async fn latest_executor_profile_for_session(
        pool: &SqlitePool,
        session_id: Uuid,
    ) -> Result<Option<ExecutorProfileId>, ExecutionProcessError> {
        // Find the latest CodingAgent execution process for this session
        let latest_execution_process = sqlx::query_as!(
            ExecutionProcess,
            r#"SELECT
                    ep.id as "id!: Uuid",
                    ep.session_id as "session_id!: Uuid",
                    ep.run_reason as "run_reason!: ExecutionProcessRunReason",
                    ep.executor_action as "executor_action!: sqlx::types::Json<ExecutorActionField>",
                    ep.status as "status!: ExecutionProcessStatus",
                    ep.exit_code,
                    ep.dropped as "dropped!: bool",
                    ep.started_at as "started_at!: DateTime<Utc>",
                    ep.completed_at as "completed_at?: DateTime<Utc>",
                    ep.created_at as "created_at!: DateTime<Utc>",
                    ep.updated_at as "updated_at!: DateTime<Utc>"
               FROM execution_processes ep
               WHERE ep.session_id = ? AND ep.run_reason = ? AND ep.dropped = FALSE
               ORDER BY ep.created_at DESC LIMIT 1"#,
            session_id,
            ExecutionProcessRunReason::CodingAgent
        )
        .fetch_optional(pool)
        .await?;

        let Some(latest_execution_process) = latest_execution_process else {
            return Ok(None);
        };

        let action = latest_execution_process
            .executor_action()
            .map_err(|e| ExecutionProcessError::ValidationError(e.to_string()))?;

        match &action.typ {
            ExecutorActionType::CodingAgentInitialRequest(request) => {
                Ok(Some(request.executor_profile_id.clone()))
            }
            ExecutorActionType::CodingAgentFollowUpRequest(request) => {
                Ok(Some(request.executor_profile_id.clone()))
            }
            ExecutorActionType::ReviewRequest(request) => {
                Ok(Some(request.executor_profile_id.clone()))
            }
            _ => Err(ExecutionProcessError::ValidationError(
                "Couldn't find profile from initial request".to_string(),
            )),
        }
    }

    /// Fetch latest execution process info for all workspaces with the given archived status.
    /// Returns a map of workspace_id -> LatestProcessInfo for the most recent
    /// non-dropped execution process (excluding dev servers).
    pub async fn find_latest_for_workspaces(
        pool: &SqlitePool,
        archived: bool,
    ) -> Result<HashMap<Uuid, LatestProcessInfo>, sqlx::Error> {
        let rows: Vec<LatestProcessInfo> = sqlx::query_as!(
            LatestProcessInfo,
            r#"
            SELECT
                s.workspace_id as "workspace_id!: Uuid",
                ep.id as "execution_process_id!: Uuid",
                ep.session_id as "session_id!: Uuid",
                ep.status as "status!: ExecutionProcessStatus",
                ep.completed_at as "completed_at?: DateTime<Utc>"
            FROM execution_processes ep
            JOIN sessions s ON ep.session_id = s.id
            JOIN workspaces w ON s.workspace_id = w.id
            WHERE w.archived = $1
              AND ep.run_reason IN ('codingagent', 'setupscript', 'cleanupscript')
              AND ep.dropped = FALSE
              AND ep.created_at = (
                  SELECT MAX(ep2.created_at)
                  FROM execution_processes ep2
                  JOIN sessions s2 ON ep2.session_id = s2.id
                  WHERE s2.workspace_id = s.workspace_id
                    AND ep2.run_reason IN ('codingagent', 'setupscript', 'cleanupscript')
                    AND ep2.dropped = FALSE
              )
            "#,
            archived
        )
        .fetch_all(pool)
        .await?;

        let result = rows
            .into_iter()
            .map(|info| (info.workspace_id, info))
            .collect();

        Ok(result)
    }

    /// Find all workspaces with running dev servers, filtered by archived status.
    /// Returns a set of workspace IDs that have at least one running dev server.
    pub async fn find_workspaces_with_running_dev_servers(
        pool: &SqlitePool,
        archived: bool,
    ) -> Result<HashSet<Uuid>, sqlx::Error> {
        let rows: Vec<Uuid> = sqlx::query_scalar!(
            r#"
            SELECT DISTINCT s.workspace_id as "workspace_id!: Uuid"
            FROM execution_processes ep
            JOIN sessions s ON ep.session_id = s.id
            JOIN workspaces w ON s.workspace_id = w.id
            WHERE w.archived = $1
              AND ep.status = 'running'
              AND ep.run_reason = 'devserver'
            "#,
            archived
        )
        .fetch_all(pool)
        .await?;

        Ok(rows.into_iter().collect())
    }
}

#[cfg(test)]
mod tests {
    use ExecutionProcessRunReason as R;
    use ExecutionProcessStatus as S;
    use chrono::Duration;
    use executors::{
        actions::{
            ExecutorAction, ExecutorActionType,
            coding_agent_follow_up::CodingAgentFollowUpRequest,
            coding_agent_initial::CodingAgentInitialRequest,
            script::{ScriptContext, ScriptRequest, ScriptRequestLanguage},
        },
        executors::BaseCodingAgent,
        profile::ExecutorProfileId,
    };
    use sqlx::SqlitePool;
    use uuid::Uuid;

    use super::*;
    use crate::{
        models::{
            execution_process_repo_state::CreateExecutionProcessRepoState,
            project::{CreateProject, Project},
            repo::Repo,
            session::{CreateSession, Session},
            task::{CreateTask, Task},
            workspace::{CreateWorkspace, Workspace},
            workspace_repo::{CreateWorkspaceRepo, WorkspaceRepo},
        },
        test_support::migrated_pool,
    };

    struct Seeded {
        project_id: Uuid,
        workspace_id: Uuid,
        session_id: Uuid,
    }

    async fn seed_project(pool: &SqlitePool) -> Uuid {
        let project_id = Uuid::new_v4();
        Project::create(
            pool,
            &CreateProject {
                name: format!("project-{project_id}"),
                repositories: vec![],
            },
            project_id,
        )
        .await
        .expect("project");
        project_id
    }

    async fn seed_workspace_in(pool: &SqlitePool, project_id: Uuid) -> Seeded {
        let task_id = Uuid::new_v4();
        Task::create(
            pool,
            &CreateTask::from_title_description(project_id, "task".to_string(), None),
            task_id,
        )
        .await
        .expect("task");
        let workspace_id = Uuid::new_v4();
        Workspace::create(
            pool,
            &CreateWorkspace {
                branch: "lr/branch".to_string(),
                agent_working_dir: None,
            },
            workspace_id,
            task_id,
        )
        .await
        .expect("workspace");
        let session_id = add_session(pool, workspace_id).await;
        Seeded {
            project_id,
            workspace_id,
            session_id,
        }
    }

    async fn seed(pool: &SqlitePool) -> Seeded {
        let project_id = seed_project(pool).await;
        seed_workspace_in(pool, project_id).await
    }

    async fn add_session(pool: &SqlitePool, workspace_id: Uuid) -> Uuid {
        let id = Uuid::new_v4();
        Session::create(pool, &CreateSession { executor: None }, id, workspace_id)
            .await
            .expect("session");
        id
    }

    fn profile(executor: BaseCodingAgent) -> ExecutorProfileId {
        ExecutorProfileId::new(executor)
    }

    fn action_for(reason: &ExecutionProcessRunReason) -> ExecutorAction {
        let script = |context| {
            ExecutorActionType::ScriptRequest(ScriptRequest {
                script: "echo hi".to_string(),
                language: ScriptRequestLanguage::Bash,
                context,
                working_dir: None,
            })
        };
        let typ = match reason {
            R::CodingAgent => {
                ExecutorActionType::CodingAgentInitialRequest(CodingAgentInitialRequest {
                    prompt: "do it".to_string(),
                    executor_profile_id: profile(BaseCodingAgent::ClaudeCode),
                    working_dir: None,
                })
            }
            R::SetupScript => script(ScriptContext::SetupScript),
            R::CleanupScript => script(ScriptContext::CleanupScript),
            R::ArchiveScript => script(ScriptContext::ArchiveScript),
            R::DevServer => script(ScriptContext::DevServer),
        };
        ExecutorAction::new(typ, None)
    }

    /// Base timestamp; `t(n)` is `n` seconds after it. Processes get explicit
    /// `created_at` values so ordering never depends on clock resolution.
    fn t(n: i64) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2026-01-01T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc)
            + Duration::seconds(n)
    }

    async fn create_with_action(
        pool: &SqlitePool,
        session_id: Uuid,
        reason: ExecutionProcessRunReason,
        action: ExecutorAction,
        created_at: DateTime<Utc>,
    ) -> Uuid {
        let id = Uuid::new_v4();
        ExecutionProcess::create(
            pool,
            &CreateExecutionProcess {
                session_id,
                executor_action: action,
                run_reason: reason,
            },
            id,
            &[],
        )
        .await
        .expect("create process");
        sqlx::query("UPDATE execution_processes SET created_at = ? WHERE id = ?")
            .bind(created_at)
            .bind(id)
            .execute(pool)
            .await
            .unwrap();
        id
    }

    async fn create(
        pool: &SqlitePool,
        session_id: Uuid,
        reason: ExecutionProcessRunReason,
        created_at: DateTime<Utc>,
    ) -> Uuid {
        let action = action_for(&reason);
        create_with_action(pool, session_id, reason, action, created_at).await
    }

    async fn finish(pool: &SqlitePool, id: Uuid, status: ExecutionProcessStatus) {
        ExecutionProcess::update_completion(pool, id, status, Some(0))
            .await
            .unwrap();
    }

    async fn get(pool: &SqlitePool, id: Uuid) -> ExecutionProcess {
        ExecutionProcess::find_by_id(pool, id)
            .await
            .unwrap()
            .expect("process exists")
    }

    fn ids(processes: &[ExecutionProcess]) -> Vec<Uuid> {
        processes.iter().map(|p| p.id).collect()
    }

    // --- create / state transitions -------------------------------------

    #[tokio::test]
    async fn create_starts_running_with_no_completion_and_round_trips_the_action() {
        let pool = migrated_pool().await;
        let s = seed(&pool).await;
        let id = create(&pool, s.session_id, R::CodingAgent, t(0)).await;

        let p = get(&pool, id).await;
        assert_eq!(p.status, S::Running);
        assert_eq!(p.session_id, s.session_id);
        assert_eq!(p.run_reason, R::CodingAgent);
        assert_eq!(p.exit_code, None);
        assert_eq!(p.completed_at, None);
        assert!(!p.dropped);
        assert_eq!(
            p.executor_action().unwrap().typ,
            action_for(&R::CodingAgent).typ
        );
    }

    #[tokio::test]
    async fn create_for_missing_session_fails_on_the_foreign_key() {
        let pool = migrated_pool().await;
        let err = ExecutionProcess::create(
            &pool,
            &CreateExecutionProcess {
                session_id: Uuid::new_v4(),
                executor_action: action_for(&R::SetupScript),
                run_reason: R::SetupScript,
            },
            Uuid::new_v4(),
            &[],
        )
        .await;
        assert!(err.is_err(), "orphan process must be rejected");
    }

    #[tokio::test]
    async fn update_completion_records_terminal_state_and_reopening_clears_it() {
        let pool = migrated_pool().await;
        let s = seed(&pool).await;

        for (status, code) in [
            (S::Completed, Some(0)),
            (S::Failed, Some(1)),
            (S::Killed, None),
        ] {
            let id = create(&pool, s.session_id, R::CodingAgent, t(0)).await;
            ExecutionProcess::update_completion(&pool, id, status.clone(), code)
                .await
                .unwrap();
            let p = get(&pool, id).await;
            assert_eq!(p.status, status);
            assert_eq!(p.exit_code, code);
            assert!(p.completed_at.is_some(), "{status:?} must set completed_at");

            ExecutionProcess::update_completion(&pool, id, S::Running, None)
                .await
                .unwrap();
            let p = get(&pool, id).await;
            assert_eq!(p.status, S::Running);
            assert_eq!(
                p.completed_at, None,
                "running again must clear completed_at"
            );
        }
    }

    #[tokio::test]
    async fn was_stopped_is_true_only_for_completed_or_killed() {
        let pool = migrated_pool().await;
        let s = seed(&pool).await;

        let running = create(&pool, s.session_id, R::CodingAgent, t(0)).await;
        assert!(!ExecutionProcess::was_stopped(&pool, running).await);

        let mut expect = vec![];
        for (status, stopped) in [(S::Completed, true), (S::Killed, true), (S::Failed, false)] {
            let id = create(&pool, s.session_id, R::CodingAgent, t(0)).await;
            finish(&pool, id, status.clone()).await;
            expect.push((
                status,
                ExecutionProcess::was_stopped(&pool, id).await,
                stopped,
            ));
        }
        for (status, got, want) in expect {
            assert_eq!(got, want, "was_stopped for {status:?}");
        }

        assert!(
            !ExecutionProcess::was_stopped(&pool, Uuid::new_v4()).await,
            "an unknown id is not stopped"
        );
    }

    #[tokio::test]
    async fn executor_action_rejects_json_that_is_not_an_executor_action() {
        let pool = migrated_pool().await;
        let s = seed(&pool).await;
        let id = create(&pool, s.session_id, R::CodingAgent, t(0)).await;
        sqlx::query("UPDATE execution_processes SET executor_action = ? WHERE id = ?")
            .bind(r#"{"legacy": true}"#)
            .bind(id)
            .execute(&pool)
            .await
            .unwrap();

        let p = get(&pool, id).await;
        assert!(matches!(p.executor_action.0, ExecutorActionField::Other(_)));
        assert!(p.executor_action().is_err());
    }

    // --- running finders ------------------------------------------------

    #[tokio::test]
    async fn project_active_counts_count_busy_tasks_once_and_skip_idle_projects() {
        let pool = migrated_pool().await;
        let busy = seed(&pool).await;
        // A second task in the same project, busy with two runs at once.
        let other = seed_workspace_in(&pool, busy.project_id).await;
        create(&pool, busy.session_id, R::CodingAgent, t(0)).await;
        create(&pool, other.session_id, R::SetupScript, t(1)).await;
        create(&pool, other.session_id, R::CodingAgent, t(2)).await;
        // Finished runs and dev servers don't make a task busy.
        let idle = seed(&pool).await;
        let done = create(&pool, idle.session_id, R::CodingAgent, t(3)).await;
        finish(&pool, done, S::Completed).await;
        create(&pool, idle.session_id, R::DevServer, t(4)).await;

        let counts = Project::active_counts(&pool).await.unwrap();

        assert_eq!(
            counts,
            vec![crate::models::project::ProjectActiveCount {
                project_id: busy.project_id,
                active_tasks: 2,
            }]
        );
    }

    #[tokio::test]
    async fn find_running_lists_only_running_processes_oldest_first() {
        let pool = migrated_pool().await;
        let s = seed(&pool).await;
        let later = create(&pool, s.session_id, R::CodingAgent, t(2)).await;
        let earlier = create(&pool, s.session_id, R::DevServer, t(1)).await;
        let done = create(&pool, s.session_id, R::SetupScript, t(0)).await;
        finish(&pool, done, S::Completed).await;

        let running = ExecutionProcess::find_running(&pool).await.unwrap();
        assert_eq!(ids(&running), vec![earlier, later]);
    }

    #[tokio::test]
    async fn dev_server_finders_scope_to_workspace_and_project_and_ignore_finished() {
        let pool = migrated_pool().await;
        let a = seed(&pool).await;
        // Second workspace in the same project, and one in another project.
        let a2 = seed_workspace_in(&pool, a.project_id).await;
        let b = seed(&pool).await;

        let a_dev_old = create(&pool, a.session_id, R::DevServer, t(1)).await;
        let a_dev_new = create(
            &pool,
            add_session(&pool, a.workspace_id).await,
            R::DevServer,
            t(3),
        )
        .await;
        let a2_dev = create(&pool, a2.session_id, R::DevServer, t(2)).await;
        let _b_dev = create(&pool, b.session_id, R::DevServer, t(0)).await;
        let a_dev_done = create(&pool, a.session_id, R::DevServer, t(4)).await;
        finish(&pool, a_dev_done, S::Killed).await;
        let _a_agent = create(&pool, a.session_id, R::CodingAgent, t(5)).await;

        // By workspace: across sessions, newest first, running dev servers only.
        let by_ws = ExecutionProcess::find_running_dev_servers_by_workspace(&pool, a.workspace_id)
            .await
            .unwrap();
        assert_eq!(ids(&by_ws), vec![a_dev_new, a_dev_old]);

        // By project: every workspace of the project, oldest first.
        let by_project = ExecutionProcess::find_running_dev_servers_by_project(&pool, a.project_id)
            .await
            .unwrap();
        assert_eq!(ids(&by_project), vec![a_dev_old, a2_dev, a_dev_new]);
    }

    #[tokio::test]
    async fn has_running_non_dev_server_processes_ignores_dev_servers_and_finished() {
        let pool = migrated_pool().await;
        let s = seed(&pool).await;
        let other = seed(&pool).await;

        create(&pool, s.session_id, R::DevServer, t(0)).await;
        let agent = create(&pool, s.session_id, R::CodingAgent, t(1)).await;
        finish(&pool, agent, S::Completed).await;
        create(&pool, other.session_id, R::CodingAgent, t(2)).await;
        assert!(
            !ExecutionProcess::has_running_non_dev_server_processes_for_workspace(
                &pool,
                s.workspace_id
            )
            .await
            .unwrap()
        );

        // A running setup script in a second session of the same workspace counts.
        let second = add_session(&pool, s.workspace_id).await;
        create(&pool, second, R::SetupScript, t(3)).await;
        assert!(
            ExecutionProcess::has_running_non_dev_server_processes_for_workspace(
                &pool,
                s.workspace_id
            )
            .await
            .unwrap()
        );
    }

    #[tokio::test]
    async fn find_running_coding_agent_for_workspace_picks_newest_running_agent() {
        let pool = migrated_pool().await;
        let s = seed(&pool).await;
        let other = seed(&pool).await;

        assert!(
            ExecutionProcess::find_running_coding_agent_for_workspace(&pool, s.workspace_id)
                .await
                .unwrap()
                .is_none()
        );

        let old_agent = create(&pool, s.session_id, R::CodingAgent, t(1)).await;
        let second = add_session(&pool, s.workspace_id).await;
        let new_agent = create(&pool, second, R::CodingAgent, t(2)).await;
        // Newer, but not candidates: finished agent, dev server, other workspace.
        let finished = create(&pool, s.session_id, R::CodingAgent, t(3)).await;
        finish(&pool, finished, S::Completed).await;
        create(&pool, s.session_id, R::DevServer, t(4)).await;
        create(&pool, other.session_id, R::CodingAgent, t(5)).await;

        let found =
            ExecutionProcess::find_running_coding_agent_for_workspace(&pool, s.workspace_id)
                .await
                .unwrap()
                .expect("running agent");
        assert_eq!(found.id, new_agent);

        finish(&pool, new_agent, S::Failed).await;
        let found =
            ExecutionProcess::find_running_coding_agent_for_workspace(&pool, s.workspace_id)
                .await
                .unwrap()
                .expect("older running agent");
        assert_eq!(found.id, old_agent);
    }

    // --- per-session history and soft delete ----------------------------

    #[tokio::test]
    async fn find_by_session_id_orders_by_creation_and_hides_dropped_unless_asked() {
        let pool = migrated_pool().await;
        let s = seed(&pool).await;
        let other_session = add_session(&pool, s.workspace_id).await;

        let p2 = create(&pool, s.session_id, R::CodingAgent, t(2)).await;
        let p0 = create(&pool, s.session_id, R::SetupScript, t(0)).await;
        let p1 = create(&pool, s.session_id, R::CodingAgent, t(1)).await;
        create(&pool, other_session, R::CodingAgent, t(1)).await;

        let all = ExecutionProcess::find_by_session_id(&pool, s.session_id, false)
            .await
            .unwrap();
        assert_eq!(ids(&all), vec![p0, p1, p2]);

        let dropped = ExecutionProcess::drop_at_and_after(&pool, s.session_id, p1)
            .await
            .unwrap();
        assert_eq!(dropped, 2);

        let visible = ExecutionProcess::find_by_session_id(&pool, s.session_id, false)
            .await
            .unwrap();
        assert_eq!(ids(&visible), vec![p0]);

        let with_deleted = ExecutionProcess::find_by_session_id(&pool, s.session_id, true)
            .await
            .unwrap();
        assert_eq!(ids(&with_deleted), vec![p0, p1, p2]);
        assert_eq!(
            with_deleted.iter().map(|p| p.dropped).collect::<Vec<_>>(),
            vec![false, true, true]
        );
    }

    #[tokio::test]
    async fn drop_at_and_after_is_inclusive_scoped_to_session_and_idempotent() {
        let pool = migrated_pool().await;
        let s = seed(&pool).await;
        let other_session = add_session(&pool, s.workspace_id).await;

        let before = create(&pool, s.session_id, R::CodingAgent, t(0)).await;
        let boundary = create(&pool, s.session_id, R::CodingAgent, t(1)).await;
        let after = create(&pool, s.session_id, R::CodingAgent, t(2)).await;
        // Same time window, different session: must survive.
        let elsewhere = create(&pool, other_session, R::CodingAgent, t(5)).await;

        assert_eq!(
            ExecutionProcess::drop_at_and_after(&pool, s.session_id, boundary)
                .await
                .unwrap(),
            2
        );
        assert!(!get(&pool, before).await.dropped);
        assert!(get(&pool, boundary).await.dropped);
        assert!(get(&pool, after).await.dropped);
        assert!(!get(&pool, elsewhere).await.dropped);

        // Already-dropped rows are not counted again.
        assert_eq!(
            ExecutionProcess::drop_at_and_after(&pool, s.session_id, boundary)
                .await
                .unwrap(),
            0
        );
        // An unknown boundary drops nothing.
        assert_eq!(
            ExecutionProcess::drop_at_and_after(&pool, s.session_id, Uuid::new_v4())
                .await
                .unwrap(),
            0
        );
        assert!(!get(&pool, before).await.dropped);
    }

    #[tokio::test]
    async fn latest_by_session_and_run_reason_skips_other_reasons_and_dropped() {
        let pool = migrated_pool().await;
        let s = seed(&pool).await;
        let other_session = add_session(&pool, s.workspace_id).await;

        assert!(
            ExecutionProcess::find_latest_by_session_and_run_reason(
                &pool,
                s.session_id,
                &R::CodingAgent
            )
            .await
            .unwrap()
            .is_none()
        );

        let a0 = create(&pool, s.session_id, R::CodingAgent, t(0)).await;
        let a1 = create(&pool, s.session_id, R::CodingAgent, t(1)).await;
        create(&pool, s.session_id, R::CleanupScript, t(2)).await;
        create(&pool, other_session, R::CodingAgent, t(3)).await;

        let latest = |reason: R| {
            let pool = pool.clone();
            let session_id = s.session_id;
            async move {
                ExecutionProcess::find_latest_by_session_and_run_reason(&pool, session_id, &reason)
                    .await
                    .unwrap()
                    .map(|p| p.id)
            }
        };
        assert_eq!(latest(R::CodingAgent).await, Some(a1));

        ExecutionProcess::drop_at_and_after(&pool, s.session_id, a1)
            .await
            .unwrap();
        assert_eq!(latest(R::CodingAgent).await, Some(a0));
        // The cleanup script was dropped along with a1.
        assert_eq!(latest(R::CleanupScript).await, None);
    }

    #[tokio::test]
    async fn latest_by_workspace_and_run_reason_spans_sessions_but_not_workspaces() {
        let pool = migrated_pool().await;
        let s = seed(&pool).await;
        let other = seed(&pool).await;
        let second = add_session(&pool, s.workspace_id).await;

        create(&pool, s.session_id, R::SetupScript, t(0)).await;
        let newest = create(&pool, second, R::SetupScript, t(1)).await;
        create(&pool, other.session_id, R::SetupScript, t(9)).await;
        create(&pool, s.session_id, R::CodingAgent, t(5)).await;

        let found = ExecutionProcess::find_latest_by_workspace_and_run_reason(
            &pool,
            s.workspace_id,
            &R::SetupScript,
        )
        .await
        .unwrap()
        .expect("setup script");
        assert_eq!(found.id, newest);

        ExecutionProcess::drop_at_and_after(&pool, second, newest)
            .await
            .unwrap();
        let found = ExecutionProcess::find_latest_by_workspace_and_run_reason(
            &pool,
            s.workspace_id,
            &R::SetupScript,
        )
        .await
        .unwrap()
        .expect("older setup script");
        assert_ne!(found.id, newest);
        assert_eq!(found.session_id, s.session_id);
    }

    #[tokio::test]
    async fn latest_executor_profile_comes_from_newest_visible_coding_agent() {
        let pool = migrated_pool().await;
        let s = seed(&pool).await;

        assert_eq!(
            ExecutionProcess::latest_executor_profile_for_session(&pool, s.session_id)
                .await
                .unwrap(),
            None
        );

        create(&pool, s.session_id, R::CodingAgent, t(0)).await; // ClaudeCode
        let follow_up = ExecutorAction::new(
            ExecutorActionType::CodingAgentFollowUpRequest(CodingAgentFollowUpRequest {
                prompt: "more".to_string(),
                session_id: "agent-session".to_string(),
                reset_to_message_id: None,
                executor_profile_id: profile(BaseCodingAgent::Codex),
                working_dir: None,
            }),
            None,
        );
        let follow_up_id =
            create_with_action(&pool, s.session_id, R::CodingAgent, follow_up, t(1)).await;
        // A newer non-agent process must not be considered.
        create(&pool, s.session_id, R::CleanupScript, t(2)).await;

        assert_eq!(
            ExecutionProcess::latest_executor_profile_for_session(&pool, s.session_id)
                .await
                .unwrap(),
            Some(profile(BaseCodingAgent::Codex))
        );

        ExecutionProcess::drop_at_and_after(&pool, s.session_id, follow_up_id)
            .await
            .unwrap();
        assert_eq!(
            ExecutionProcess::latest_executor_profile_for_session(&pool, s.session_id)
                .await
                .unwrap(),
            Some(profile(BaseCodingAgent::ClaudeCode))
        );
    }

    #[tokio::test]
    async fn latest_executor_profile_errors_on_unusable_action() {
        let pool = migrated_pool().await;
        let s = seed(&pool).await;
        // A coding-agent row whose action is a script has no profile.
        create_with_action(
            &pool,
            s.session_id,
            R::CodingAgent,
            action_for(&R::SetupScript),
            t(0),
        )
        .await;
        assert!(matches!(
            ExecutionProcess::latest_executor_profile_for_session(&pool, s.session_id).await,
            Err(ExecutionProcessError::ValidationError(_))
        ));

        // Unparseable JSON is a validation error too, not a panic.
        let id = create(&pool, s.session_id, R::CodingAgent, t(1)).await;
        sqlx::query("UPDATE execution_processes SET executor_action = '[1,2]' WHERE id = ?")
            .bind(id)
            .execute(&pool)
            .await
            .unwrap();
        assert!(matches!(
            ExecutionProcess::latest_executor_profile_for_session(&pool, s.session_id).await,
            Err(ExecutionProcessError::ValidationError(_))
        ));
    }

    // --- workspace summaries (sidebar) ----------------------------------

    #[tokio::test]
    async fn find_latest_for_workspaces_one_entry_per_workspace_excluding_dev_servers_and_dropped()
    {
        let pool = migrated_pool().await;
        let a = seed(&pool).await;
        let b = seed(&pool).await;
        let archived = seed(&pool).await;
        let idle = seed(&pool).await; // no processes at all
        Workspace::set_archived(&pool, archived.workspace_id, true)
            .await
            .unwrap();

        // a: agent (completed), then newer dev server and archive script — those don't count.
        let a_second = add_session(&pool, a.workspace_id).await;
        let a_agent = create(&pool, a_second, R::CodingAgent, t(1)).await;
        finish(&pool, a_agent, S::Completed).await;
        create(&pool, a.session_id, R::SetupScript, t(0)).await;
        create(&pool, a.session_id, R::DevServer, t(5)).await;
        create(&pool, a.session_id, R::ArchiveScript, t(6)).await;

        // b: latest is dropped, so the one before it wins.
        let b_setup = create(&pool, b.session_id, R::SetupScript, t(0)).await;
        let b_agent = create(&pool, b.session_id, R::CodingAgent, t(1)).await;
        ExecutionProcess::drop_at_and_after(&pool, b.session_id, b_agent)
            .await
            .unwrap();

        let arch_agent = create(&pool, archived.session_id, R::CodingAgent, t(0)).await;

        let active = ExecutionProcess::find_latest_for_workspaces(&pool, false)
            .await
            .unwrap();
        assert_eq!(active.len(), 2, "{active:?}");
        let a_info = &active[&a.workspace_id];
        assert_eq!(a_info.execution_process_id, a_agent);
        assert_eq!(a_info.session_id, a_second);
        assert_eq!(a_info.status, S::Completed);
        assert!(a_info.completed_at.is_some());
        assert_eq!(active[&b.workspace_id].execution_process_id, b_setup);
        assert!(!active.contains_key(&idle.workspace_id));

        let archived_map = ExecutionProcess::find_latest_for_workspaces(&pool, true)
            .await
            .unwrap();
        assert_eq!(archived_map.len(), 1);
        assert_eq!(
            archived_map[&archived.workspace_id].execution_process_id,
            arch_agent
        );
    }

    #[tokio::test]
    async fn find_workspaces_with_running_dev_servers_filters_by_archived_and_status() {
        let pool = migrated_pool().await;
        let a = seed(&pool).await;
        let stopped = seed(&pool).await;
        let archived = seed(&pool).await;
        let agent_only = seed(&pool).await;
        Workspace::set_archived(&pool, archived.workspace_id, true)
            .await
            .unwrap();

        create(&pool, a.session_id, R::DevServer, t(0)).await;
        create(
            &pool,
            add_session(&pool, a.workspace_id).await,
            R::DevServer,
            t(1),
        )
        .await;
        let s = create(&pool, stopped.session_id, R::DevServer, t(0)).await;
        finish(&pool, s, S::Killed).await;
        create(&pool, archived.session_id, R::DevServer, t(0)).await;
        create(&pool, agent_only.session_id, R::CodingAgent, t(0)).await;

        let active = ExecutionProcess::find_workspaces_with_running_dev_servers(&pool, false)
            .await
            .unwrap();
        assert_eq!(active, HashSet::from([a.workspace_id]));
        let archived_set = ExecutionProcess::find_workspaces_with_running_dev_servers(&pool, true)
            .await
            .unwrap();
        assert_eq!(archived_set, HashSet::from([archived.workspace_id]));
    }

    // --- repo-state lookups and context loading -------------------------

    async fn add_repo(pool: &SqlitePool, workspace_id: Uuid, name: &str) -> Uuid {
        let repo = Repo::find_or_create(pool, std::path::Path::new(&format!("/tmp/{name}")), name)
            .await
            .unwrap();
        WorkspaceRepo::create_many(
            pool,
            workspace_id,
            &[CreateWorkspaceRepo {
                repo_id: repo.id,
                target_branch: "main".to_string(),
            }],
        )
        .await
        .unwrap();
        repo.id
    }

    async fn create_with_state(
        pool: &SqlitePool,
        session_id: Uuid,
        created_at: DateTime<Utc>,
        repo_id: Uuid,
        before: Option<&str>,
        after: Option<&str>,
    ) -> Uuid {
        let id = Uuid::new_v4();
        ExecutionProcess::create(
            pool,
            &CreateExecutionProcess {
                session_id,
                executor_action: action_for(&R::CodingAgent),
                run_reason: R::CodingAgent,
            },
            id,
            &[CreateExecutionProcessRepoState {
                repo_id,
                before_head_commit: before.map(str::to_string),
                after_head_commit: after.map(str::to_string),
                merge_commit: None,
            }],
        )
        .await
        .unwrap();
        sqlx::query("UPDATE execution_processes SET created_at = ? WHERE id = ?")
            .bind(created_at)
            .bind(id)
            .execute(pool)
            .await
            .unwrap();
        id
    }

    #[tokio::test]
    async fn find_prev_after_head_commit_uses_the_closest_earlier_process_for_that_repo() {
        let pool = migrated_pool().await;
        let s = seed(&pool).await;
        let repo_a = add_repo(&pool, s.workspace_id, "repo-a").await;
        let repo_b = add_repo(&pool, s.workspace_id, "repo-b").await;
        let other_session = add_session(&pool, s.workspace_id).await;

        let first = create_with_state(&pool, s.session_id, t(0), repo_a, None, Some("a0")).await;
        create_with_state(&pool, s.session_id, t(1), repo_a, Some("a0"), Some("a1")).await;
        create_with_state(&pool, s.session_id, t(2), repo_b, None, Some("b2")).await;
        create_with_state(&pool, other_session, t(3), repo_a, None, Some("other")).await;
        let boundary = create_with_state(&pool, s.session_id, t(4), repo_a, None, Some("a4")).await;

        let prev = |boundary, repo| {
            let pool = pool.clone();
            let session_id = s.session_id;
            async move {
                ExecutionProcess::find_prev_after_head_commit(&pool, session_id, boundary, repo)
                    .await
                    .unwrap()
            }
        };
        assert_eq!(prev(boundary, repo_a).await.as_deref(), Some("a1"));
        assert_eq!(prev(boundary, repo_b).await.as_deref(), Some("b2"));
        assert_eq!(prev(first, repo_a).await, None, "nothing before the first");
    }

    #[tokio::test]
    async fn list_missing_before_context_finds_rows_with_after_but_no_before() {
        let pool = migrated_pool().await;
        let s = seed(&pool).await;
        let repo = add_repo(&pool, s.workspace_id, "repo-missing").await;

        let first = create_with_state(&pool, s.session_id, t(0), repo, None, Some("c0")).await;
        // Complete row: has both commits, not listed.
        create_with_state(&pool, s.session_id, t(1), repo, Some("c0"), Some("c1")).await;
        let missing = create_with_state(&pool, s.session_id, t(2), repo, None, Some("c2")).await;
        // Never finished: no after commit, not listed.
        create_with_state(&pool, s.session_id, t(3), repo, None, None).await;

        let mut rows = ExecutionProcess::list_missing_before_context(&pool)
            .await
            .unwrap();
        rows.sort_by_key(|r| r.id == missing);
        assert_eq!(rows.len(), 2, "{rows:?}");
        assert_eq!(rows[0].id, first);
        assert_eq!(rows[0].prev_after_head_commit, None);
        assert_eq!(rows[1].id, missing);
        assert_eq!(rows[1].prev_after_head_commit.as_deref(), Some("c1"));
        assert_eq!(rows[1].workspace_id, s.workspace_id);
        assert_eq!(rows[1].repo_id, repo);
        assert_eq!(rows[1].target_branch, "main");
        assert_eq!(rows[1].repo_path.as_deref(), Some("/tmp/repo-missing"));
    }

    #[tokio::test]
    async fn load_context_joins_the_whole_chain_and_reports_missing_rows() {
        let pool = migrated_pool().await;
        let s = seed(&pool).await;
        let repo = add_repo(&pool, s.workspace_id, "repo-ctx").await;
        let id = create(&pool, s.session_id, R::CodingAgent, t(0)).await;

        let ctx = ExecutionProcess::load_context(&pool, id).await.unwrap();
        assert_eq!(ctx.execution_process.id, id);
        assert_eq!(ctx.session.id, s.session_id);
        assert_eq!(ctx.workspace.id, s.workspace_id);
        assert_eq!(ctx.task.id, ctx.workspace.task_id);
        assert_eq!(ctx.project.id, s.project_id);
        assert_eq!(ids_of_repos(&ctx.repos), vec![repo]);

        let (ws, session) = get(&pool, id)
            .await
            .parent_workspace_and_session(&pool)
            .await
            .unwrap()
            .expect("parents");
        assert_eq!((ws.id, session.id), (s.workspace_id, s.session_id));

        assert!(matches!(
            ExecutionProcess::load_context(&pool, Uuid::new_v4()).await,
            Err(sqlx::Error::RowNotFound)
        ));
    }

    fn ids_of_repos(repos: &[Repo]) -> Vec<Uuid> {
        repos.iter().map(|r| r.id).collect()
    }

    #[tokio::test]
    async fn find_by_rowid_finds_the_row_the_update_hook_reports() {
        let pool = migrated_pool().await;
        let s = seed(&pool).await;
        let id = create(&pool, s.session_id, R::CodingAgent, t(0)).await;
        let rowid: i64 = sqlx::query_scalar("SELECT rowid FROM execution_processes WHERE id = ?")
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap();

        let found = ExecutionProcess::find_by_rowid(&pool, rowid)
            .await
            .unwrap()
            .expect("row");
        assert_eq!(found.id, id);
        assert!(
            ExecutionProcess::find_by_rowid(&pool, rowid + 1000)
                .await
                .unwrap()
                .is_none()
        );
    }
}
