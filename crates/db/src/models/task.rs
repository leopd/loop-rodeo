use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{Executor, FromRow, Sqlite, SqlitePool, Type};
use strum_macros::{Display, EnumString};
use ts_rs::TS;
use uuid::Uuid;

use super::{project::Project, workspace::Workspace};

#[derive(
    Debug, Clone, Type, Serialize, Deserialize, PartialEq, TS, EnumString, Display, Default,
)]
#[sqlx(type_name = "task_status", rename_all = "lowercase")]
#[serde(rename_all = "lowercase")]
#[strum(serialize_all = "lowercase")]
pub enum TaskStatus {
    #[default]
    Todo,
    InProgress,
    InReview,
    Done,
    Cancelled,
}

#[derive(Debug, Clone, FromRow, Serialize, Deserialize, TS)]
pub struct Task {
    pub id: Uuid,
    pub project_id: Uuid, // Foreign key to Project
    pub title: String,
    pub description: Option<String>,
    pub status: TaskStatus,
    pub parent_workspace_id: Option<Uuid>, // Foreign key to parent Workspace
    /// Order within the task's kanban column, lowest at the top. Only
    /// comparable between tasks with the same project and status.
    pub position: f64,
    /// Markdown note the coding agent keeps current about where the task
    /// stands, shown on the kanban card. Agents set it through the MCP
    /// `set_status_summary` tool. Null means the card shows the prompt
    /// instead: before an agent sets one, and again from each new attempt.
    pub status_summary: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct TaskWithAttemptStatus {
    #[serde(flatten)]
    #[ts(flatten)]
    pub task: Task,
    pub has_in_progress_attempt: bool,
    pub last_attempt_failed: bool,
    /// A follow-up message is scheduled to be sent to one of the task's sessions.
    pub has_scheduled_follow_up: bool,
    pub executor: String,
    /// When the task's most recent coding agent run finished, or started if
    /// it is still going. None if no agent has ever run.
    pub last_activity_at: Option<DateTime<Utc>>,
}

impl std::ops::Deref for TaskWithAttemptStatus {
    type Target = Task;
    fn deref(&self) -> &Self::Target {
        &self.task
    }
}

impl std::ops::DerefMut for TaskWithAttemptStatus {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.task
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct TaskRelationships {
    pub parent_task: Option<Task>, // The task that owns the parent workspace
    pub current_workspace: Workspace, // The workspace we're viewing
    pub children: Vec<Task>,       // Tasks created from this workspace
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct CreateTask {
    pub project_id: Uuid,
    pub title: String,
    pub description: Option<String>,
    pub status: Option<TaskStatus>,
    pub parent_workspace_id: Option<Uuid>,
    pub image_ids: Option<Vec<Uuid>>,
}

impl CreateTask {
    pub fn from_title_description(
        project_id: Uuid,
        title: String,
        description: Option<String>,
    ) -> Self {
        Self {
            project_id,
            title,
            description,
            status: Some(TaskStatus::Todo),
            parent_workspace_id: None,
            image_ids: None,
        }
    }
}

#[derive(Debug, Serialize, Deserialize, TS)]
pub struct UpdateTask {
    pub title: Option<String>,
    pub description: Option<String>,
    pub status: Option<TaskStatus>,
    pub parent_workspace_id: Option<Uuid>,
    pub image_ids: Option<Vec<Uuid>>,
}

/// Body of `PUT /api/tasks/{id}/status-summary`. Blank text clears the note.
#[derive(Debug, Serialize, Deserialize, TS)]
pub struct SetTaskStatusSummary {
    pub status_summary: String,
}

/// A request to put a task at a particular spot on the board, as left by a
/// drag and drop. The neighbours are the cards the user saw either side of
/// the drop; either may be absent at the ends of a column or both in an empty
/// one.
#[derive(Debug, Serialize, Deserialize, TS)]
pub struct ReorderTask {
    pub status: TaskStatus,
    pub above_task_id: Option<Uuid>,
    pub below_task_id: Option<Uuid>,
}

/// How to write a task's new position.
#[derive(Debug, PartialEq)]
pub enum Placement {
    /// Only the moved task needs a new position.
    At(f64),
    /// There was no room between the neighbours, so every task in the column,
    /// the moved one included, gets a fresh evenly spaced position.
    Renumber(Vec<(Uuid, f64)>),
}

/// Decide where `moved` goes in a column, given the column's tasks in board
/// order. The column may or may not already contain `moved`.
///
/// The neighbours are what the user saw, which isn't always the whole column
/// (a search filter hides cards), so the task goes directly below `above` if
/// that's in the column, else directly above `below`, else at the top.
pub fn plan_placement(
    column: &[(Uuid, f64)],
    moved: Uuid,
    above: Option<Uuid>,
    below: Option<Uuid>,
) -> Placement {
    let column: Vec<(Uuid, f64)> = column
        .iter()
        .copied()
        .filter(|(id, _)| *id != moved)
        .collect();
    let index_of = |target: Option<Uuid>| {
        target.and_then(|target| column.iter().position(|(id, _)| *id == target))
    };
    let index = index_of(above)
        .map(|i| i + 1)
        .or_else(|| index_of(below))
        .unwrap_or(0);

    let prev = index.checked_sub(1).map(|i| column[i].1);
    let next = column.get(index).map(|(_, p)| *p);
    let position = match (prev, next) {
        (None, None) => Some(0.0),
        (None, Some(next)) => Some(next - 1.0),
        (Some(prev), None) => Some(prev + 1.0),
        (Some(prev), Some(next)) => {
            let mid = prev + (next - prev) / 2.0;
            // Fails both when repeated halving has used up the gap and when the
            // neighbours share a position.
            (prev < mid && mid < next).then_some(mid)
        }
    };

    match position {
        Some(position) => Placement::At(position),
        None => {
            let mut order: Vec<Uuid> = column.iter().map(|(id, _)| *id).collect();
            order.insert(index, moved);
            Placement::Renumber(
                order
                    .into_iter()
                    .enumerate()
                    .map(|(i, id)| (id, i as f64))
                    .collect(),
            )
        }
    }
}

/// Longest status note accepted, in characters. Generous on purpose: the card
/// only shows the first few lines, but the note is markdown and a couple of PR
/// links alone can run to a few hundred characters.
pub const STATUS_SUMMARY_MAX_CHARS: usize = 4000;

/// Trim a status note for storage. `Ok(None)` means clear it. Too-long notes
/// are refused rather than cut, so a link at the end is never broken.
pub fn normalize_status_summary(text: &str) -> Result<Option<&str>, String> {
    let text = text.trim();
    let len = text.chars().count();
    if len > STATUS_SUMMARY_MAX_CHARS {
        return Err(format!(
            "Status summary is {len} characters; the limit is {STATUS_SUMMARY_MAX_CHARS}"
        ));
    }
    Ok((!text.is_empty()).then_some(text))
}

impl Task {
    pub fn to_prompt(&self) -> String {
        if let Some(description) = self.description.as_ref().filter(|d| !d.trim().is_empty()) {
            format!("{}\n\n{}", &self.title, description)
        } else {
            self.title.clone()
        }
    }

    pub async fn parent_project(&self, pool: &SqlitePool) -> Result<Option<Project>, sqlx::Error> {
        Project::find_by_id(pool, self.project_id).await
    }

    pub async fn find_by_project_id_with_attempt_status(
        pool: &SqlitePool,
        project_id: Uuid,
    ) -> Result<Vec<TaskWithAttemptStatus>, sqlx::Error> {
        let records = sqlx::query!(
            r#"SELECT
  t.id                            AS "id!: Uuid",
  t.project_id                    AS "project_id!: Uuid",
  t.title,
  t.description,
  t.status                        AS "status!: TaskStatus",
  t.parent_workspace_id           AS "parent_workspace_id: Uuid",
  t.position                      AS "position!: f64",
  t.status_summary,
  t.created_at                    AS "created_at!: DateTime<Utc>",
  t.updated_at                    AS "updated_at!: DateTime<Utc>",

  CASE WHEN EXISTS (
    SELECT 1
      FROM workspaces w
      JOIN sessions s ON s.workspace_id = w.id
      JOIN execution_processes ep ON ep.session_id = s.id
     WHERE w.task_id       = t.id
       AND ep.status        = 'running'
       AND ep.run_reason IN ('setupscript','cleanupscript','codingagent')
     LIMIT 1
  ) THEN 1 ELSE 0 END            AS "has_in_progress_attempt!: i64",

  CASE WHEN (
    SELECT ep.status
      FROM workspaces w
      JOIN sessions s ON s.workspace_id = w.id
      JOIN execution_processes ep ON ep.session_id = s.id
     WHERE w.task_id       = t.id
     AND ep.run_reason IN ('setupscript','cleanupscript','codingagent')
     -- Latest by insertion, not by clock: see last_activity_at.
     ORDER BY ep.rowid DESC
     LIMIT 1
  ) IN ('failed','killed') THEN 1 ELSE 0 END
                                 AS "last_attempt_failed!: i64",

  CASE WHEN EXISTS (
    SELECT 1
      FROM workspaces w
      JOIN sessions s ON s.workspace_id = w.id
      JOIN scheduled_follow_ups sf ON sf.session_id = s.id
     WHERE w.task_id = t.id
  ) THEN 1 ELSE 0 END            AS "has_scheduled_follow_up!: i64",

  ( SELECT s.executor
      FROM workspaces w
      JOIN sessions s ON s.workspace_id = w.id
      WHERE w.task_id = t.id
     ORDER BY s.created_at DESC
      LIMIT 1
    )                               AS "executor!: String",

  -- The latest run is the last one inserted, not the one with the latest
  -- timestamp: after the server's clock jumps forward and is then corrected,
  -- runs stamped during the jump stay "latest" by time for hours.
  ( SELECT COALESCE(ep.completed_at, ep.started_at)
      FROM workspaces w
      JOIN sessions s ON s.workspace_id = w.id
      JOIN execution_processes ep ON ep.session_id = s.id
     WHERE w.task_id      = t.id
       AND ep.run_reason  = 'codingagent'
     ORDER BY ep.rowid DESC
     LIMIT 1
  )                               AS "last_activity_at: DateTime<Utc>"

FROM tasks t
WHERE t.project_id = $1
ORDER BY t.created_at DESC"#,
            project_id
        )
        .fetch_all(pool)
        .await?;

        let tasks = records
            .into_iter()
            .map(|rec| TaskWithAttemptStatus {
                task: Task {
                    id: rec.id,
                    project_id: rec.project_id,
                    title: rec.title,
                    description: rec.description,
                    status: rec.status,
                    parent_workspace_id: rec.parent_workspace_id,
                    position: rec.position,
                    status_summary: rec.status_summary,
                    created_at: rec.created_at,
                    updated_at: rec.updated_at,
                },
                has_in_progress_attempt: rec.has_in_progress_attempt != 0,
                last_attempt_failed: rec.last_attempt_failed != 0,
                has_scheduled_follow_up: rec.has_scheduled_follow_up != 0,
                executor: rec.executor,
                last_activity_at: rec.last_activity_at,
            })
            .collect();

        Ok(tasks)
    }

    pub async fn find_all(pool: &SqlitePool) -> Result<Vec<Self>, sqlx::Error> {
        sqlx::query_as!(
            Task,
            r#"SELECT id as "id!: Uuid", project_id as "project_id!: Uuid", title, description, status as "status!: TaskStatus", parent_workspace_id as "parent_workspace_id: Uuid", position as "position!: f64", status_summary, created_at as "created_at!: DateTime<Utc>", updated_at as "updated_at!: DateTime<Utc>"
               FROM tasks
               ORDER BY created_at ASC"#
        )
        .fetch_all(pool)
        .await
    }

    pub async fn find_by_id(pool: &SqlitePool, id: Uuid) -> Result<Option<Self>, sqlx::Error> {
        sqlx::query_as!(
            Task,
            r#"SELECT id as "id!: Uuid", project_id as "project_id!: Uuid", title, description, status as "status!: TaskStatus", parent_workspace_id as "parent_workspace_id: Uuid", position as "position!: f64", status_summary, created_at as "created_at!: DateTime<Utc>", updated_at as "updated_at!: DateTime<Utc>"
               FROM tasks
               WHERE id = $1"#,
            id
        )
        .fetch_optional(pool)
        .await
    }

    pub async fn find_by_rowid(pool: &SqlitePool, rowid: i64) -> Result<Option<Self>, sqlx::Error> {
        sqlx::query_as!(
            Task,
            r#"SELECT id as "id!: Uuid", project_id as "project_id!: Uuid", title, description, status as "status!: TaskStatus", parent_workspace_id as "parent_workspace_id: Uuid", position as "position!: f64", status_summary, created_at as "created_at!: DateTime<Utc>", updated_at as "updated_at!: DateTime<Utc>"
               FROM tasks
               WHERE rowid = $1"#,
            rowid
        )
        .fetch_optional(pool)
        .await
    }

    /// New tasks go to the top of their column.
    pub async fn create(
        pool: &SqlitePool,
        data: &CreateTask,
        task_id: Uuid,
    ) -> Result<Self, sqlx::Error> {
        let status = data.status.clone().unwrap_or_default();
        sqlx::query_as!(
            Task,
            r#"INSERT INTO tasks (id, project_id, title, description, status, parent_workspace_id, position)
               VALUES ($1, $2, $3, $4, $5, $6,
                       (SELECT COALESCE(MIN(position) - 1, 0) FROM tasks WHERE project_id = $2 AND status = $5))
               RETURNING id as "id!: Uuid", project_id as "project_id!: Uuid", title, description, status as "status!: TaskStatus", parent_workspace_id as "parent_workspace_id: Uuid", position as "position!: f64", status_summary, created_at as "created_at!: DateTime<Utc>", updated_at as "updated_at!: DateTime<Utc>""#,
            task_id,
            data.project_id,
            data.title,
            data.description,
            status,
            data.parent_workspace_id
        )
        .fetch_one(pool)
        .await
    }

    /// A task whose status changes goes to the top of its new column; otherwise
    /// it keeps its place. Use [`Task::reorder`] to put it somewhere specific.
    pub async fn update(
        pool: &SqlitePool,
        id: Uuid,
        project_id: Uuid,
        title: String,
        description: Option<String>,
        status: TaskStatus,
        parent_workspace_id: Option<Uuid>,
    ) -> Result<Self, sqlx::Error> {
        sqlx::query_as!(
            Task,
            r#"UPDATE tasks
               SET title = $3, description = $4, status = $5, parent_workspace_id = $6,
                   position = CASE WHEN status = $5 THEN position ELSE
                       (SELECT COALESCE(MIN(t.position) - 1, 0) FROM tasks t
                        WHERE t.project_id = tasks.project_id AND t.status = $5) END
               WHERE id = $1 AND project_id = $2
               RETURNING id as "id!: Uuid", project_id as "project_id!: Uuid", title, description, status as "status!: TaskStatus", parent_workspace_id as "parent_workspace_id: Uuid", position as "position!: f64", status_summary, created_at as "created_at!: DateTime<Utc>", updated_at as "updated_at!: DateTime<Utc>""#,
            id,
            project_id,
            title,
            description,
            status,
            parent_workspace_id
        )
        .fetch_one(pool)
        .await
    }

    /// Used for status changes the app makes on its own (an attempt starting or
    /// finishing, a PR merging...). A task that changes column goes to the top
    /// of its new one.
    pub async fn update_status(
        pool: &SqlitePool,
        id: Uuid,
        status: TaskStatus,
    ) -> Result<(), sqlx::Error> {
        sqlx::query!(
            r#"UPDATE tasks
               SET status = $2, updated_at = CURRENT_TIMESTAMP,
                   position = CASE WHEN status = $2 THEN position ELSE
                       (SELECT COALESCE(MIN(t.position) - 1, 0) FROM tasks t
                        WHERE t.project_id = tasks.project_id AND t.status = $2) END
               WHERE id = $1"#,
            id,
            status
        )
        .execute(pool)
        .await?;
        Ok(())
    }

    /// Move a task to the given column, between the given neighbours. See
    /// [`plan_placement`] for how the neighbours are interpreted.
    pub async fn reorder(
        pool: &SqlitePool,
        id: Uuid,
        request: &ReorderTask,
    ) -> Result<Self, sqlx::Error> {
        // Take the write lock up front: the column is read and then written,
        // and a deferred transaction could find it changed underneath it.
        let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;

        let task = sqlx::query!(
            r#"SELECT project_id as "project_id!: Uuid", status as "status!: TaskStatus"
               FROM tasks WHERE id = $1"#,
            id
        )
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(sqlx::Error::RowNotFound)?;

        let column: Vec<(Uuid, f64)> = sqlx::query!(
            r#"SELECT id as "id!: Uuid", position as "position!: f64"
               FROM tasks
               WHERE project_id = $1 AND status = $2
               ORDER BY position ASC, created_at DESC, id ASC"#,
            task.project_id,
            request.status
        )
        .fetch_all(&mut *tx)
        .await?
        .into_iter()
        .map(|row| (row.id, row.position))
        .collect();

        let position =
            match plan_placement(&column, id, request.above_task_id, request.below_task_id) {
                Placement::At(position) => position,
                Placement::Renumber(positions) => {
                    for (other, position) in &positions {
                        if *other != id {
                            sqlx::query!(
                                "UPDATE tasks SET position = $2 WHERE id = $1",
                                other,
                                position
                            )
                            .execute(&mut *tx)
                            .await?;
                        }
                    }
                    positions
                        .iter()
                        .find(|(other, _)| *other == id)
                        .map(|(_, position)| *position)
                        .expect("renumbering includes the moved task")
                }
            };

        let changes_column = task.status != request.status;
        sqlx::query!(
            r#"UPDATE tasks
               SET status = $2, position = $3,
                   updated_at = CASE WHEN $4 THEN CURRENT_TIMESTAMP ELSE updated_at END
               WHERE id = $1"#,
            id,
            request.status,
            position,
            changes_column
        )
        .execute(&mut *tx)
        .await?;

        tx.commit().await?;
        Self::find_by_id(pool, id)
            .await?
            .ok_or(sqlx::Error::RowNotFound)
    }

    /// Update the parent_workspace_id field for a task
    pub async fn update_parent_workspace_id(
        pool: &SqlitePool,
        task_id: Uuid,
        parent_workspace_id: Option<Uuid>,
    ) -> Result<(), sqlx::Error> {
        sqlx::query!(
            "UPDATE tasks SET parent_workspace_id = $2, updated_at = CURRENT_TIMESTAMP WHERE id = $1",
            task_id,
            parent_workspace_id
        )
        .execute(pool)
        .await?;
        Ok(())
    }

    /// Replace the agent-written status note. Blank text clears it. Callers
    /// should check the length with [`normalize_status_summary`] first.
    pub async fn set_status_summary(
        pool: &SqlitePool,
        id: Uuid,
        status_summary: Option<&str>,
    ) -> Result<Self, sqlx::Error> {
        sqlx::query_as!(
            Task,
            r#"UPDATE tasks
               SET status_summary = $2, updated_at = CURRENT_TIMESTAMP
               WHERE id = $1
               RETURNING id as "id!: Uuid", project_id as "project_id!: Uuid", title, description, status as "status!: TaskStatus", parent_workspace_id as "parent_workspace_id: Uuid", position as "position!: f64", status_summary, created_at as "created_at!: DateTime<Utc>", updated_at as "updated_at!: DateTime<Utc>""#,
            id,
            status_summary
        )
        .fetch_optional(pool)
        .await?
        .ok_or(sqlx::Error::RowNotFound)
    }

    /// Nullify parent_workspace_id for all tasks that reference the given workspace ID
    /// This breaks parent-child relationships before deleting a parent task
    pub async fn nullify_children_by_workspace_id<'e, E>(
        executor: E,
        workspace_id: Uuid,
    ) -> Result<u64, sqlx::Error>
    where
        E: Executor<'e, Database = Sqlite>,
    {
        let result = sqlx::query!(
            "UPDATE tasks SET parent_workspace_id = NULL WHERE parent_workspace_id = $1",
            workspace_id
        )
        .execute(executor)
        .await?;
        Ok(result.rows_affected())
    }

    pub async fn delete<'e, E>(executor: E, id: Uuid) -> Result<u64, sqlx::Error>
    where
        E: Executor<'e, Database = Sqlite>,
    {
        let result = sqlx::query!("DELETE FROM tasks WHERE id = $1", id)
            .execute(executor)
            .await?;
        Ok(result.rows_affected())
    }

    pub async fn find_children_by_workspace_id(
        pool: &SqlitePool,
        workspace_id: Uuid,
    ) -> Result<Vec<Self>, sqlx::Error> {
        // Find only child tasks that have this workspace as their parent
        sqlx::query_as!(
            Task,
            r#"SELECT id as "id!: Uuid", project_id as "project_id!: Uuid", title, description, status as "status!: TaskStatus", parent_workspace_id as "parent_workspace_id: Uuid", position as "position!: f64", status_summary, created_at as "created_at!: DateTime<Utc>", updated_at as "updated_at!: DateTime<Utc>"
               FROM tasks
               WHERE parent_workspace_id = $1
               ORDER BY created_at DESC"#,
            workspace_id,
        )
        .fetch_all(pool)
        .await
    }

    pub async fn find_relationships_for_workspace(
        pool: &SqlitePool,
        workspace: &Workspace,
    ) -> Result<TaskRelationships, sqlx::Error> {
        // 1. Get the current task (task that owns this workspace)
        let current_task = Self::find_by_id(pool, workspace.task_id)
            .await?
            .ok_or(sqlx::Error::RowNotFound)?;

        // 2. Get parent task (if current task was created by another workspace)
        let parent_task = if let Some(parent_workspace_id) = current_task.parent_workspace_id {
            // Find the workspace that created the current task
            if let Ok(Some(parent_workspace)) =
                Workspace::find_by_id(pool, parent_workspace_id).await
            {
                // Find the task that owns that parent workspace - THAT's the real parent
                Self::find_by_id(pool, parent_workspace.task_id).await?
            } else {
                None
            }
        } else {
            None
        };

        // 3. Get children tasks (created from this workspace)
        let children = Self::find_children_by_workspace_id(pool, workspace.id).await?;

        Ok(TaskRelationships {
            parent_task,
            current_workspace: workspace.clone(),
            children,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use sqlx::{
        SqlitePool,
        migrate::Migrator,
        sqlite::{SqliteConnectOptions, SqlitePoolOptions},
    };
    use uuid::Uuid;

    use super::*;
    use crate::models::project::{CreateProject, Project};

    fn ids(n: usize) -> Vec<Uuid> {
        (0..n).map(|_| Uuid::new_v4()).collect()
    }

    fn column(ids: &[Uuid], positions: &[f64]) -> Vec<(Uuid, f64)> {
        ids.iter().copied().zip(positions.iter().copied()).collect()
    }

    mod plan_placement {
        use super::*;

        #[test]
        fn empty_column_starts_at_zero() {
            let [moved] = ids(1)[..] else { unreachable!() };
            assert_eq!(plan_placement(&[], moved, None, None), Placement::At(0.0));
        }

        #[test]
        fn above_the_first_card() {
            let [a, b, moved] = ids(3)[..] else {
                unreachable!()
            };
            let col = column(&[a, b], &[3.0, 4.0]);
            assert_eq!(
                plan_placement(&col, moved, None, Some(a)),
                Placement::At(2.0)
            );
        }

        #[test]
        fn below_the_last_card() {
            let [a, b, moved] = ids(3)[..] else {
                unreachable!()
            };
            let col = column(&[a, b], &[3.0, 4.0]);
            assert_eq!(
                plan_placement(&col, moved, Some(b), None),
                Placement::At(5.0)
            );
        }

        #[test]
        fn between_two_cards() {
            let [a, b, moved] = ids(3)[..] else {
                unreachable!()
            };
            let col = column(&[a, b], &[3.0, 4.0]);
            assert_eq!(
                plan_placement(&col, moved, Some(a), Some(b)),
                Placement::At(3.5)
            );
        }

        #[test]
        fn goes_directly_below_a_neighbour_hidden_cards_sit_under() {
            // With a search filter on, the user saw a and c adjacent; b was
            // hidden between them. The card goes right under a.
            let [a, b, c, moved] = ids(4)[..] else {
                unreachable!()
            };
            let col = column(&[a, b, c], &[0.0, 1.0, 2.0]);
            assert_eq!(
                plan_placement(&col, moved, Some(a), Some(c)),
                Placement::At(0.5)
            );
        }

        #[test]
        fn falls_back_to_the_lower_neighbour_when_the_upper_is_gone() {
            let [a, b, gone, moved] = ids(4)[..] else {
                unreachable!()
            };
            let col = column(&[a, b], &[0.0, 1.0]);
            assert_eq!(
                plan_placement(&col, moved, Some(gone), Some(b)),
                Placement::At(0.5)
            );
        }

        #[test]
        fn goes_to_the_top_when_no_neighbour_is_in_the_column() {
            let [a, gone, moved] = ids(3)[..] else {
                unreachable!()
            };
            let col = column(&[a], &[5.0]);
            assert_eq!(
                plan_placement(&col, moved, Some(gone), Some(gone)),
                Placement::At(4.0)
            );
        }

        #[test]
        fn goes_to_the_top_when_dropped_into_a_column_that_looked_empty() {
            // Every card in it was hidden by a search filter.
            let [a, moved] = ids(2)[..] else {
                unreachable!()
            };
            let col = column(&[a], &[5.0]);
            assert_eq!(plan_placement(&col, moved, None, None), Placement::At(4.0));
        }

        #[test]
        fn ignores_its_own_current_place_when_moving_within_a_column() {
            let [a, moved, b] = ids(3)[..] else {
                unreachable!()
            };
            let col = column(&[a, moved, b], &[0.0, 1.0, 2.0]);
            assert_eq!(
                plan_placement(&col, moved, Some(b), None),
                Placement::At(3.0)
            );
            assert_eq!(
                plan_placement(&col, moved, None, Some(a)),
                Placement::At(-1.0)
            );
        }

        #[test]
        fn renumbers_when_neighbours_share_a_position() {
            let [a, b, moved] = ids(3)[..] else {
                unreachable!()
            };
            let col = column(&[a, b], &[0.0, 0.0]);
            assert_eq!(
                plan_placement(&col, moved, Some(a), Some(b)),
                Placement::Renumber(vec![(a, 0.0), (moved, 1.0), (b, 2.0)])
            );
        }

        #[test]
        fn renumbering_keeps_the_rest_of_the_column_in_order() {
            let [a, b, c, d, moved] = ids(5)[..] else {
                unreachable!()
            };
            let col = column(&[a, b, c, d], &[-7.0, 2.0, 2.0, 9.5]);
            assert_eq!(
                plan_placement(&col, moved, Some(b), Some(c)),
                Placement::Renumber(vec![(a, 0.0), (b, 1.0), (moved, 2.0), (c, 3.0), (d, 4.0)])
            );
        }

        #[test]
        fn renumbers_once_repeated_drops_exhaust_the_gap() {
            // Keep dropping a new card directly under `a`, as a user might.
            // Floats are dense near zero, so start where a long-lived board's
            // positions would be; around 0.0 it takes ~1000 drops instead.
            let [a, b] = ids(2)[..] else { unreachable!() };
            let mut col = column(&[a, b], &[1000.0, 1001.0]);
            for drop in 1.. {
                let moved = Uuid::new_v4();
                let below = col[1].0;
                match plan_placement(&col, moved, Some(a), Some(below)) {
                    Placement::At(position) => col.insert(1, (moved, position)),
                    Placement::Renumber(positions) => {
                        assert!(drop > 30, "renumbered too early, after {drop} drops");
                        assert_eq!(positions[1].0, moved);
                        let values: Vec<f64> = positions.iter().map(|(_, p)| *p).collect();
                        let expected: Vec<f64> = (0..values.len()).map(|i| i as f64).collect();
                        assert_eq!(values, expected);
                        return;
                    }
                }
                assert!(drop < 1000, "never renumbered");
            }
        }
    }

    async fn test_pool() -> SqlitePool {
        let options = SqliteConnectOptions::new()
            .filename(":memory:")
            .create_if_missing(true);
        // Single connection so all queries share the same in-memory DB.
        SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await
            .expect("in-memory sqlite")
    }

    async fn migrated_pool() -> SqlitePool {
        let pool = test_pool().await;
        sqlx::migrate!("./migrations")
            .run(&pool)
            .await
            .expect("migrations");
        pool
    }

    async fn seed_project(pool: &SqlitePool) -> Uuid {
        let project_id = Uuid::new_v4();
        Project::create(
            pool,
            &CreateProject {
                name: "p".to_string(),
                repositories: vec![],
            },
            project_id,
        )
        .await
        .unwrap();
        project_id
    }

    async fn create(pool: &SqlitePool, project_id: Uuid, status: TaskStatus) -> Uuid {
        let id = Uuid::new_v4();
        let mut data = CreateTask::from_title_description(project_id, "t".to_string(), None);
        data.status = Some(status);
        Task::create(pool, &data, id).await.unwrap();
        id
    }

    /// Task ids in a column, top to bottom, as the board shows them.
    async fn board_column(pool: &SqlitePool, project_id: Uuid, status: TaskStatus) -> Vec<Uuid> {
        let mut tasks: Vec<Task> = Task::find_by_project_id_with_attempt_status(pool, project_id)
            .await
            .unwrap()
            .into_iter()
            .map(|t| t.task)
            .filter(|t| t.status == status)
            .collect();
        tasks.sort_by(|a, b| {
            a.position
                .total_cmp(&b.position)
                .then(b.created_at.cmp(&a.created_at))
                .then(a.id.cmp(&b.id))
        });
        tasks.into_iter().map(|t| t.id).collect()
    }

    async fn position(pool: &SqlitePool, id: Uuid) -> f64 {
        Task::find_by_id(pool, id).await.unwrap().unwrap().position
    }

    fn reorder_to(status: TaskStatus, above: Option<Uuid>, below: Option<Uuid>) -> ReorderTask {
        ReorderTask {
            status,
            above_task_id: above,
            below_task_id: below,
        }
    }

    #[tokio::test]
    async fn migration_keeps_existing_boards_newest_first() {
        // Apply every migration before the one that adds positions, insert
        // tasks the old way, then let the real migrator finish the job.
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations");
        let earlier = std::env::temp_dir().join(format!("vk-migrations-{}", Uuid::new_v4()));
        std::fs::create_dir(&earlier).unwrap();
        for entry in std::fs::read_dir(&source).unwrap() {
            let entry = entry.unwrap();
            if !entry
                .file_name()
                .to_string_lossy()
                .contains("add_position_to_tasks")
            {
                std::fs::copy(entry.path(), earlier.join(entry.file_name())).unwrap();
            }
        }
        let pool = test_pool().await;
        Migrator::new(earlier.as_path())
            .await
            .unwrap()
            .run(&pool)
            .await
            .unwrap();
        std::fs::remove_dir_all(&earlier).unwrap();

        let project_id = seed_project(&pool).await;
        let other_project = seed_project(&pool).await;
        let [old, mid, new, done, other, tie_a, tie_b] = ids(7)[..] else {
            unreachable!()
        };
        let rows = [
            (old, project_id, "todo", "2026-01-01 00:00:00.000"),
            (new, project_id, "todo", "2026-03-01 00:00:00.000"),
            (mid, project_id, "todo", "2026-02-01 00:00:00.000"),
            (done, project_id, "done", "2026-01-15 00:00:00.000"),
            (other, other_project, "todo", "2026-04-01 00:00:00.000"),
            (tie_a, project_id, "inreview", "2026-05-01 00:00:00.000"),
            (tie_b, project_id, "inreview", "2026-05-01 00:00:00.000"),
        ];
        for (id, project, status, created_at) in rows {
            sqlx::query(
                "INSERT INTO tasks (id, project_id, title, status, created_at) VALUES ($1, $2, 't', $3, $4)",
            )
            .bind(id)
            .bind(project)
            .bind(status)
            .bind(created_at)
            .execute(&pool)
            .await
            .unwrap();
        }

        sqlx::migrate!("./migrations").run(&pool).await.unwrap();

        assert_eq!(
            board_column(&pool, project_id, TaskStatus::Todo).await,
            vec![new, mid, old]
        );
        assert_eq!(position(&pool, new).await, 0.0);
        assert_eq!(position(&pool, mid).await, 1.0);
        assert_eq!(position(&pool, old).await, 2.0);
        // Each column and each project is numbered on its own.
        assert_eq!(position(&pool, done).await, 0.0);
        assert_eq!(position(&pool, other).await, 0.0);
        // Same created_at still yields distinct positions.
        let mut ties = vec![position(&pool, tie_a).await, position(&pool, tie_b).await];
        ties.sort_by(f64::total_cmp);
        assert_eq!(ties, vec![0.0, 1.0]);
    }

    #[tokio::test]
    async fn new_tasks_go_to_the_top_of_their_column() {
        let pool = migrated_pool().await;
        let project_id = seed_project(&pool).await;

        let first = create(&pool, project_id, TaskStatus::Todo).await;
        let second = create(&pool, project_id, TaskStatus::Todo).await;
        let elsewhere = create(&pool, project_id, TaskStatus::Done).await;
        let third = create(&pool, project_id, TaskStatus::Todo).await;

        assert_eq!(
            board_column(&pool, project_id, TaskStatus::Todo).await,
            vec![third, second, first]
        );
        // Unaffected by the other column's positions.
        assert_eq!(position(&pool, elsewhere).await, 0.0);
    }

    #[tokio::test]
    async fn new_tasks_go_above_cards_that_were_dragged_to_the_top() {
        let pool = migrated_pool().await;
        let project_id = seed_project(&pool).await;
        let a = create(&pool, project_id, TaskStatus::Todo).await;
        let b = create(&pool, project_id, TaskStatus::Todo).await;
        Task::reorder(&pool, a, &reorder_to(TaskStatus::Todo, None, Some(b)))
            .await
            .unwrap();

        let c = create(&pool, project_id, TaskStatus::Todo).await;

        assert_eq!(
            board_column(&pool, project_id, TaskStatus::Todo).await,
            vec![c, a, b]
        );
    }

    #[tokio::test]
    async fn automatic_status_changes_go_to_the_top_of_the_new_column() {
        let pool = migrated_pool().await;
        let project_id = seed_project(&pool).await;
        let moving = create(&pool, project_id, TaskStatus::Todo).await;
        let r1 = create(&pool, project_id, TaskStatus::InReview).await;
        let r2 = create(&pool, project_id, TaskStatus::InReview).await;

        Task::update_status(&pool, moving, TaskStatus::InReview)
            .await
            .unwrap();

        assert_eq!(
            board_column(&pool, project_id, TaskStatus::InReview).await,
            vec![moving, r2, r1]
        );
    }

    #[tokio::test]
    async fn automatic_status_change_into_an_empty_column() {
        let pool = migrated_pool().await;
        let project_id = seed_project(&pool).await;
        let moving = create(&pool, project_id, TaskStatus::Todo).await;

        Task::update_status(&pool, moving, TaskStatus::Done)
            .await
            .unwrap();

        assert_eq!(position(&pool, moving).await, 0.0);
    }

    #[tokio::test]
    async fn setting_the_same_status_keeps_a_task_in_place() {
        // Several automatic paths set InReview on a task that may already be
        // there; that mustn't yank it back to the top.
        let pool = migrated_pool().await;
        let project_id = seed_project(&pool).await;
        let bottom = create(&pool, project_id, TaskStatus::InReview).await;
        let top = create(&pool, project_id, TaskStatus::InReview).await;

        Task::update_status(&pool, bottom, TaskStatus::InReview)
            .await
            .unwrap();

        assert_eq!(
            board_column(&pool, project_id, TaskStatus::InReview).await,
            vec![top, bottom]
        );
    }

    #[tokio::test]
    async fn editing_a_task_moves_it_only_if_its_status_changes() {
        let pool = migrated_pool().await;
        let project_id = seed_project(&pool).await;
        let a = create(&pool, project_id, TaskStatus::Todo).await;
        let b = create(&pool, project_id, TaskStatus::Todo).await;
        let d = create(&pool, project_id, TaskStatus::Done).await;
        let edit = |status: TaskStatus| {
            let pool = pool.clone();
            async move {
                Task::update(
                    &pool,
                    a,
                    project_id,
                    "renamed".to_string(),
                    None,
                    status,
                    None,
                )
                .await
                .unwrap()
            }
        };

        edit(TaskStatus::Todo).await;
        assert_eq!(
            board_column(&pool, project_id, TaskStatus::Todo).await,
            vec![b, a]
        );

        let updated = edit(TaskStatus::Done).await;
        assert_eq!(
            board_column(&pool, project_id, TaskStatus::Done).await,
            vec![a, d]
        );
        assert_eq!(updated.position, position(&pool, a).await);
    }

    #[tokio::test]
    async fn reorder_within_a_column() {
        let pool = migrated_pool().await;
        let project_id = seed_project(&pool).await;
        let c = create(&pool, project_id, TaskStatus::Todo).await;
        let b = create(&pool, project_id, TaskStatus::Todo).await;
        let a = create(&pool, project_id, TaskStatus::Todo).await;
        assert_eq!(
            board_column(&pool, project_id, TaskStatus::Todo).await,
            vec![a, b, c]
        );

        let moved = Task::reorder(&pool, a, &reorder_to(TaskStatus::Todo, Some(b), Some(c)))
            .await
            .unwrap();

        assert_eq!(
            board_column(&pool, project_id, TaskStatus::Todo).await,
            vec![b, a, c]
        );
        assert_eq!(moved.status, TaskStatus::Todo);
    }

    #[tokio::test]
    async fn reorder_into_another_column() {
        let pool = migrated_pool().await;
        let project_id = seed_project(&pool).await;
        let moving = create(&pool, project_id, TaskStatus::Todo).await;
        let y = create(&pool, project_id, TaskStatus::InProgress).await;
        let x = create(&pool, project_id, TaskStatus::InProgress).await;

        let moved = Task::reorder(
            &pool,
            moving,
            &reorder_to(TaskStatus::InProgress, Some(x), Some(y)),
        )
        .await
        .unwrap();

        assert_eq!(moved.status, TaskStatus::InProgress);
        assert_eq!(
            board_column(&pool, project_id, TaskStatus::InProgress).await,
            vec![x, moving, y]
        );
        assert!(
            board_column(&pool, project_id, TaskStatus::Todo)
                .await
                .is_empty()
        );
    }

    #[tokio::test]
    async fn reorder_renumbers_a_crowded_column() {
        let pool = migrated_pool().await;
        let project_id = seed_project(&pool).await;
        let b = create(&pool, project_id, TaskStatus::Todo).await;
        let a = create(&pool, project_id, TaskStatus::Todo).await;
        // Simulate two cards that ended up sharing a position. Creation time
        // then decides which shows first; pin it, since two tasks created in
        // the same millisecond would fall through to comparing ids.
        for (id, created_at) in [
            (a, "2026-02-01 00:00:00.000"),
            (b, "2026-01-01 00:00:00.000"),
        ] {
            sqlx::query("UPDATE tasks SET position = 0, created_at = $2 WHERE id = $1")
                .bind(id)
                .bind(created_at)
                .execute(&pool)
                .await
                .unwrap();
        }
        let moving = create(&pool, project_id, TaskStatus::Done).await;

        Task::reorder(
            &pool,
            moving,
            &reorder_to(TaskStatus::Todo, Some(a), Some(b)),
        )
        .await
        .unwrap();

        assert_eq!(
            board_column(&pool, project_id, TaskStatus::Todo).await,
            vec![a, moving, b]
        );
        assert_eq!(position(&pool, a).await, 0.0);
        assert_eq!(position(&pool, moving).await, 1.0);
        assert_eq!(position(&pool, b).await, 2.0);
    }

    #[tokio::test]
    async fn reorder_only_touches_updated_at_when_changing_column() {
        let pool = migrated_pool().await;
        let project_id = seed_project(&pool).await;
        let a = create(&pool, project_id, TaskStatus::Todo).await;
        let b = create(&pool, project_id, TaskStatus::Todo).await;
        sqlx::query("UPDATE tasks SET updated_at = '2000-01-01 00:00:00.000'")
            .execute(&pool)
            .await
            .unwrap();
        let stamp = |id| {
            let pool = pool.clone();
            async move {
                Task::find_by_id(&pool, id)
                    .await
                    .unwrap()
                    .unwrap()
                    .updated_at
            }
        };
        let original = stamp(a).await;

        Task::reorder(&pool, a, &reorder_to(TaskStatus::Todo, None, Some(b)))
            .await
            .unwrap();
        assert_eq!(stamp(a).await, original);

        Task::reorder(&pool, a, &reorder_to(TaskStatus::Done, None, None))
            .await
            .unwrap();
        assert!(stamp(a).await > original);
    }

    #[tokio::test]
    async fn last_activity_is_the_latest_coding_agent_run_whatever_its_clock_said() {
        use chrono::TimeZone;

        let pool = migrated_pool().await;
        let project_id = seed_project(&pool).await;
        let idle = create(&pool, project_id, TaskStatus::Todo).await;
        let active = create(&pool, project_id, TaskStatus::InProgress).await;

        let session_id = Uuid::new_v4();
        let workspace_id = Uuid::new_v4();
        sqlx::query("INSERT INTO workspaces (id, task_id, branch) VALUES ($1, $2, 'b')")
            .bind(workspace_id)
            .bind(active)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO sessions (id, workspace_id) VALUES ($1, $2)")
            .bind(session_id)
            .bind(workspace_id)
            .execute(&pool)
            .await
            .unwrap();
        let process = |run_reason: &'static str, started_at: &'static str| {
            let pool = pool.clone();
            async move {
                let id = Uuid::new_v4();
                sqlx::query(
                    "INSERT INTO execution_processes (id, session_id, run_reason, started_at)
                     VALUES ($1, $2, $3, $4)",
                )
                .bind(id)
                .bind(session_id)
                .bind(run_reason)
                .bind(started_at)
                .execute(&pool)
                .await
                .unwrap();
                id
            }
        };

        let complete = |id: Uuid, at: DateTime<Utc>| {
            let pool = pool.clone();
            async move {
                // Bound from Rust, as ExecutionProcess::update_completion does.
                sqlx::query("UPDATE execution_processes SET completed_at = $2 WHERE id = $1")
                    .bind(id)
                    .bind(at)
                    .execute(&pool)
                    .await
                    .unwrap();
            }
        };
        let last_activity = || {
            let pool = pool.clone();
            async move {
                let tasks = Task::find_by_project_id_with_attempt_status(&pool, project_id)
                    .await
                    .unwrap();
                let of = |id| tasks.iter().find(|t| t.id == id).unwrap().last_activity_at;
                (of(idle), of(active))
            }
        };
        let at = |h, m| Utc.with_ymd_and_hms(2026, 6, 1, h, m, 0).unwrap();

        // A run stamped while the server's clock was seven hours fast.
        let skewed = process("codingagent", "2026-06-01 16:00:00.000").await;
        complete(skewed, at(16, 30)).await;
        assert_eq!(last_activity().await, (None, Some(at(16, 30))));

        // The clock is put right. A newer run is the latest activity even
        // though its timestamps are earlier.
        let corrected = process("codingagent", "2026-06-01 10:00:00.000").await;
        assert_eq!(last_activity().await, (None, Some(at(10, 0))));
        complete(corrected, at(10, 5)).await;
        assert_eq!(last_activity().await, (None, Some(at(10, 5))));

        // Not agent activity.
        process("devserver", "2026-06-01 11:00:00.000").await;
        assert_eq!(last_activity().await, (None, Some(at(10, 5))));
    }

    #[tokio::test]
    async fn last_attempt_failed_follows_the_latest_run_whatever_its_clock_said() {
        let pool = migrated_pool().await;
        let project_id = seed_project(&pool).await;
        let task_id = create(&pool, project_id, TaskStatus::InReview).await;
        let workspace_id = Uuid::new_v4();
        let session_id = Uuid::new_v4();
        sqlx::query("INSERT INTO workspaces (id, task_id, branch) VALUES ($1, $2, 'b')")
            .bind(workspace_id)
            .bind(task_id)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO sessions (id, workspace_id) VALUES ($1, $2)")
            .bind(session_id)
            .bind(workspace_id)
            .execute(&pool)
            .await
            .unwrap();
        let run = |status: &'static str, created_at: &'static str| {
            let pool = pool.clone();
            async move {
                sqlx::query(
                    "INSERT INTO execution_processes (id, session_id, run_reason, status, created_at)
                     VALUES ($1, $2, 'codingagent', $3, $4)",
                )
                .bind(Uuid::new_v4())
                .bind(session_id)
                .bind(status)
                .bind(created_at)
                .execute(&pool)
                .await
                .unwrap();
            }
        };
        let failed = || {
            let pool = pool.clone();
            async move {
                Task::find_by_project_id_with_attempt_status(&pool, project_id)
                    .await
                    .unwrap()[0]
                    .last_attempt_failed
            }
        };

        // Failed while the clock was seven hours fast...
        run("failed", "2026-06-01 16:00:00.000").await;
        assert!(failed().await);
        // ...then retried successfully once it was put right.
        run("completed", "2026-06-01 10:00:00.000").await;
        assert!(!failed().await);
    }

    #[tokio::test]
    async fn reorder_of_an_unknown_task_is_not_found() {
        let pool = migrated_pool().await;

        let result = Task::reorder(
            &pool,
            Uuid::new_v4(),
            &reorder_to(TaskStatus::Todo, None, None),
        )
        .await;

        assert!(matches!(result, Err(sqlx::Error::RowNotFound)));
    }

    #[test]
    fn normalize_status_summary_trims_clears_and_limits() {
        assert_eq!(
            normalize_status_summary("  PR open  \n"),
            Ok(Some("PR open"))
        );
        assert_eq!(normalize_status_summary(" \n\t"), Ok(None));

        // The limit is in characters, not bytes.
        let at_limit = "é".repeat(STATUS_SUMMARY_MAX_CHARS);
        assert_eq!(
            normalize_status_summary(&at_limit),
            Ok(Some(at_limit.as_str()))
        );
        let over = "x".repeat(STATUS_SUMMARY_MAX_CHARS + 1);
        assert!(normalize_status_summary(&over).is_err());
    }

    #[tokio::test]
    async fn status_summary_is_set_cleared_and_shown_on_the_board() {
        let pool = migrated_pool().await;
        let project_id = seed_project(&pool).await;
        let a = create(&pool, project_id, TaskStatus::InProgress).await;
        let board_summary = || {
            let pool = pool.clone();
            async move {
                Task::find_by_project_id_with_attempt_status(&pool, project_id)
                    .await
                    .unwrap()
                    .into_iter()
                    .find(|t| t.task.id == a)
                    .unwrap()
                    .task
                    .status_summary
            }
        };
        assert_eq!(board_summary().await, None);

        let note = "PR open: [#12](https://github.com/o/r/pull/12)";
        let updated = Task::set_status_summary(&pool, a, Some(note))
            .await
            .unwrap();
        assert_eq!(updated.status_summary.as_deref(), Some(note));
        assert_eq!(board_summary().await.as_deref(), Some(note));

        Task::set_status_summary(&pool, a, None).await.unwrap();
        assert_eq!(board_summary().await, None);
    }

    #[tokio::test]
    async fn editing_a_task_keeps_its_status_summary() {
        let pool = migrated_pool().await;
        let project_id = seed_project(&pool).await;
        let a = create(&pool, project_id, TaskStatus::InProgress).await;
        Task::set_status_summary(&pool, a, Some("halfway"))
            .await
            .unwrap();

        let edited = Task::update(
            &pool,
            a,
            project_id,
            "renamed".to_string(),
            Some("new prompt".to_string()),
            TaskStatus::InReview,
            None,
        )
        .await
        .unwrap();
        Task::update_status(&pool, a, TaskStatus::Done)
            .await
            .unwrap();

        assert_eq!(edited.status_summary.as_deref(), Some("halfway"));
        let reloaded = Task::find_by_id(&pool, a).await.unwrap().unwrap();
        assert_eq!(reloaded.status_summary.as_deref(), Some("halfway"));
    }

    #[tokio::test]
    async fn status_summary_of_an_unknown_task_is_not_found() {
        let pool = migrated_pool().await;
        let result = Task::set_status_summary(&pool, Uuid::new_v4(), Some("x")).await;
        assert!(matches!(result, Err(sqlx::Error::RowNotFound)));
    }
}
