use std::collections::HashSet;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{Executor, FromRow, Sqlite, SqlitePool};
use thiserror::Error;
use ts_rs::TS;
use uuid::Uuid;

use super::project_repo::CreateProjectRepo;

#[derive(Debug, Error)]
pub enum ProjectError {
    #[error(transparent)]
    Database(#[from] sqlx::Error),
    #[error("Project not found")]
    ProjectNotFound,
    #[error("Failed to create project: {0}")]
    CreateFailed(String),
    #[error("Invalid project order: {0}")]
    InvalidOrder(String),
}

#[derive(Debug, Clone, FromRow, Serialize, Deserialize, TS)]
pub struct Project {
    pub id: Uuid,
    pub name: String,
    pub default_agent_working_dir: Option<String>,
    /// Standing instructions for agents on this project's tasks. See
    /// `services::agent_prompt`.
    pub agent_prompt: Option<String>,
    pub remote_project_id: Option<Uuid>,
    #[ts(type = "Date")]
    pub created_at: DateTime<Utc>,
    #[ts(type = "Date")]
    pub updated_at: DateTime<Utc>,
    /// Position in the user's project list; lower sorts first.
    #[ts(type = "number")]
    pub sort_order: i64,
}

#[derive(Debug, Clone, Deserialize, TS)]
pub struct CreateProject {
    pub name: String,
    pub repositories: Vec<CreateProjectRepo>,
}

#[derive(Debug, Deserialize, TS)]
pub struct UpdateProject {
    pub name: Option<String>,
    /// Omitted keeps the current prompt; blank clears it.
    pub agent_prompt: Option<String>,
}

#[derive(Debug, Deserialize, TS)]
pub struct ReorderProjects {
    /// Project ids in the desired display order, first to last.
    pub project_ids: Vec<Uuid>,
}

/// How many of a project's tasks have an agent busy on them right now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct ProjectActiveCount {
    pub project_id: Uuid,
    /// Tasks with a running coding agent, setup or cleanup script: the same
    /// test as the board's in-progress spinner (`has_in_progress_attempt`).
    #[ts(type = "number")]
    pub active_tasks: i64,
}

#[derive(Debug, Serialize, TS)]
pub struct SearchResult {
    pub path: String,
    pub is_file: bool,
    pub match_type: SearchMatchType,
    /// Ranking score based on git history (higher = more recently/frequently edited)
    #[serde(default)]
    pub score: i64,
}

#[derive(Debug, Clone, Serialize, TS)]
pub enum SearchMatchType {
    FileName,
    DirectoryName,
    FullPath,
}

impl Project {
    pub async fn count(pool: &SqlitePool) -> Result<i64, sqlx::Error> {
        sqlx::query_scalar!(r#"SELECT COUNT(*) as "count!: i64" FROM projects"#)
            .fetch_one(pool)
            .await
    }

    /// Busy-task counts for every project with at least one busy task.
    /// Projects with none are left out.
    pub async fn active_counts(pool: &SqlitePool) -> Result<Vec<ProjectActiveCount>, sqlx::Error> {
        sqlx::query_as!(
            ProjectActiveCount,
            r#"SELECT t.project_id               AS "project_id!: Uuid",
                      COUNT(DISTINCT t.id)       AS "active_tasks!: i64"
                 FROM tasks t
                 JOIN workspaces w           ON w.task_id = t.id
                 JOIN sessions s             ON s.workspace_id = w.id
                 JOIN execution_processes ep ON ep.session_id = s.id
                WHERE ep.status = 'running'
                  AND ep.run_reason IN ('setupscript','cleanupscript','codingagent')
                GROUP BY t.project_id"#
        )
        .fetch_all(pool)
        .await
    }

    pub async fn find_all(pool: &SqlitePool) -> Result<Vec<Self>, sqlx::Error> {
        sqlx::query_as!(
            Project,
            r#"SELECT id as "id!: Uuid",
                      name,
                      default_agent_working_dir,
                      agent_prompt,
                      remote_project_id as "remote_project_id?: Uuid",
                      created_at as "created_at!: DateTime<Utc>",
                      updated_at as "updated_at!: DateTime<Utc>",
                      sort_order
               FROM projects
               ORDER BY sort_order ASC, created_at DESC"#
        )
        .fetch_all(pool)
        .await
    }

    /// Find the most actively used projects based on recent task activity
    pub async fn find_most_active(pool: &SqlitePool, limit: i32) -> Result<Vec<Self>, sqlx::Error> {
        sqlx::query_as!(
            Project,
            r#"
            SELECT p.id as "id!: Uuid", p.name,
                   p.default_agent_working_dir,
                   p.agent_prompt,
                   p.remote_project_id as "remote_project_id?: Uuid",
                   p.created_at as "created_at!: DateTime<Utc>", p.updated_at as "updated_at!: DateTime<Utc>",
                   p.sort_order
            FROM projects p
            WHERE p.id IN (
                SELECT DISTINCT t.project_id
                FROM tasks t
                INNER JOIN workspaces w ON w.task_id = t.id
                ORDER BY w.updated_at DESC
            )
            LIMIT $1
            "#,
            limit
        )
        .fetch_all(pool)
        .await
    }

    pub async fn find_by_id(pool: &SqlitePool, id: Uuid) -> Result<Option<Self>, sqlx::Error> {
        sqlx::query_as!(
            Project,
            r#"SELECT id as "id!: Uuid",
                      name,
                      default_agent_working_dir,
                      agent_prompt,
                      remote_project_id as "remote_project_id?: Uuid",
                      created_at as "created_at!: DateTime<Utc>",
                      updated_at as "updated_at!: DateTime<Utc>",
                      sort_order
               FROM projects
               WHERE id = $1"#,
            id
        )
        .fetch_optional(pool)
        .await
    }

    pub async fn find_by_rowid(pool: &SqlitePool, rowid: i64) -> Result<Option<Self>, sqlx::Error> {
        sqlx::query_as!(
            Project,
            r#"SELECT id as "id!: Uuid",
                      name,
                      default_agent_working_dir,
                      agent_prompt,
                      remote_project_id as "remote_project_id?: Uuid",
                      created_at as "created_at!: DateTime<Utc>",
                      updated_at as "updated_at!: DateTime<Utc>",
                      sort_order
               FROM projects
               WHERE rowid = $1"#,
            rowid
        )
        .fetch_optional(pool)
        .await
    }

    pub async fn find_by_remote_project_id(
        pool: &SqlitePool,
        remote_project_id: Uuid,
    ) -> Result<Option<Self>, sqlx::Error> {
        sqlx::query_as!(
            Project,
            r#"SELECT id as "id!: Uuid",
                      name,
                      default_agent_working_dir,
                      agent_prompt,
                      remote_project_id as "remote_project_id?: Uuid",
                      created_at as "created_at!: DateTime<Utc>",
                      updated_at as "updated_at!: DateTime<Utc>",
                      sort_order
               FROM projects
               WHERE remote_project_id = $1
               LIMIT 1"#,
            remote_project_id
        )
        .fetch_optional(pool)
        .await
    }

    pub async fn create(
        executor: impl Executor<'_, Database = Sqlite>,
        data: &CreateProject,
        project_id: Uuid,
    ) -> Result<Self, sqlx::Error> {
        sqlx::query_as!(
            Project,
            r#"INSERT INTO projects (
                    id,
                    name,
                    sort_order
                ) VALUES (
                    $1, $2,
                    -- New projects go to the top of the list.
                    (SELECT COALESCE(MIN(sort_order) - 1, 0) FROM projects)
                )
                RETURNING id as "id!: Uuid",
                          name,
                          default_agent_working_dir,
                          agent_prompt,
                          remote_project_id as "remote_project_id?: Uuid",
                          created_at as "created_at!: DateTime<Utc>",
                          updated_at as "updated_at!: DateTime<Utc>",
                          sort_order"#,
            project_id,
            data.name,
        )
        .fetch_one(executor)
        .await
    }

    pub async fn update(
        pool: &SqlitePool,
        id: Uuid,
        payload: &UpdateProject,
    ) -> Result<Self, sqlx::Error> {
        let existing = Self::find_by_id(pool, id)
            .await?
            .ok_or(sqlx::Error::RowNotFound)?;

        let name = payload.name.clone().unwrap_or(existing.name);
        let agent_prompt = match &payload.agent_prompt {
            Some(prompt) => Some(prompt.trim())
                .filter(|p| !p.is_empty())
                .map(str::to_string),
            None => existing.agent_prompt,
        };

        sqlx::query_as!(
            Project,
            r#"UPDATE projects
               SET name = $2, agent_prompt = $3
               WHERE id = $1
               RETURNING id as "id!: Uuid",
                         name,
                         default_agent_working_dir,
                         agent_prompt,
                         remote_project_id as "remote_project_id?: Uuid",
                         created_at as "created_at!: DateTime<Utc>",
                         updated_at as "updated_at!: DateTime<Utc>",
                         sort_order"#,
            id,
            name,
            agent_prompt,
        )
        .fetch_one(pool)
        .await
    }

    pub async fn set_remote_project_id(
        pool: &SqlitePool,
        id: Uuid,
        remote_project_id: Option<Uuid>,
    ) -> Result<(), sqlx::Error> {
        sqlx::query!(
            r#"UPDATE projects
               SET remote_project_id = $2
               WHERE id = $1"#,
            id,
            remote_project_id
        )
        .execute(pool)
        .await?;

        Ok(())
    }

    /// Transaction-compatible version of set_remote_project_id
    pub async fn set_remote_project_id_tx<'e, E>(
        executor: E,
        id: Uuid,
        remote_project_id: Option<Uuid>,
    ) -> Result<(), sqlx::Error>
    where
        E: Executor<'e, Database = Sqlite>,
    {
        sqlx::query!(
            r#"UPDATE projects
               SET remote_project_id = $2
               WHERE id = $1"#,
            id,
            remote_project_id
        )
        .execute(executor)
        .await?;

        Ok(())
    }

    /// Rewrite the display order so projects appear as listed in `project_ids`.
    ///
    /// Ids of projects that no longer exist are ignored. Existing projects the
    /// caller didn't mention (e.g. ones created since it last loaded the list)
    /// keep their relative order and go before the listed ones, so new projects
    /// stay at the top. Returns every project in the new order.
    pub async fn reorder(
        pool: &SqlitePool,
        project_ids: &[Uuid],
    ) -> Result<Vec<Self>, ProjectError> {
        // Each UPDATE fires the update hook, which re-reads the row on another
        // connection to stream it to clients. A plain BEGIN lets those reads
        // see the old order until we commit, streaming stale positions.
        // EXCLUSIVE makes them wait for the commit instead (this relies on
        // the rollback journal; under WAL readers aren't blocked).
        let mut tx = pool.begin_with("BEGIN EXCLUSIVE").await?;

        let current: Vec<Uuid> = sqlx::query_scalar!(
            r#"SELECT id as "id!: Uuid"
               FROM projects
               ORDER BY sort_order ASC, created_at DESC"#
        )
        .fetch_all(&mut *tx)
        .await?;

        for (position, id) in merge_order(&current, project_ids)?.iter().enumerate() {
            let position = position as i64;
            // Skipping unchanged rows keeps the update hook (and so the
            // projects stream) quiet for projects that didn't move.
            sqlx::query!(
                r#"UPDATE projects
                   SET sort_order = $2
                   WHERE id = $1 AND sort_order != $2"#,
                id,
                position
            )
            .execute(&mut *tx)
            .await?;
        }

        tx.commit().await?;
        Ok(Self::find_all(pool).await?)
    }

    pub async fn delete(pool: &SqlitePool, id: Uuid) -> Result<u64, sqlx::Error> {
        let result = sqlx::query!("DELETE FROM projects WHERE id = $1", id)
            .execute(pool)
            .await?;
        Ok(result.rows_affected())
    }
}

/// Combine the stored order (`current`) with a requested one; see
/// [`Project::reorder`] for the rules.
fn merge_order(current: &[Uuid], requested: &[Uuid]) -> Result<Vec<Uuid>, ProjectError> {
    let mut seen = HashSet::new();
    if let Some(dup) = requested.iter().find(|id| !seen.insert(**id)) {
        return Err(ProjectError::InvalidOrder(format!(
            "project {dup} listed more than once"
        )));
    }

    let existing: HashSet<&Uuid> = current.iter().collect();
    let unmentioned = current.iter().filter(|id| !seen.contains(*id));
    let requested = requested.iter().filter(|id| existing.contains(id));
    Ok(unmentioned.chain(requested).copied().collect())
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;

    use sqlx::{
        SqlitePool,
        migrate::Migrator,
        sqlite::{SqliteConnectOptions, SqlitePoolOptions},
    };

    use super::*;
    use crate::test_support::{empty_pool, migrated_pool};

    /// Version of `20261114000000_add_sort_order_to_projects.sql`.
    const SORT_ORDER_MIGRATION: i64 = 20261114000000;

    async fn create(pool: &SqlitePool, name: &str) -> Project {
        Project::create(
            pool,
            &CreateProject {
                name: name.to_string(),
                repositories: vec![],
            },
            Uuid::new_v4(),
        )
        .await
        .expect("create project")
    }

    async fn names(pool: &SqlitePool) -> Vec<String> {
        Project::find_all(pool)
            .await
            .unwrap()
            .into_iter()
            .map(|p| p.name)
            .collect()
    }

    /// Creates projects "a", "b", "c", ... in that order and returns their
    /// ids in the same order. Newest-first means they're listed reversed.
    async fn seed(pool: &SqlitePool, names: &[&str]) -> Vec<Uuid> {
        let mut ids = Vec::new();
        for name in names {
            ids.push(create(pool, name).await.id);
        }
        ids
    }

    fn ids(n: usize) -> Vec<Uuid> {
        (0..n).map(|_| Uuid::new_v4()).collect()
    }

    #[test]
    fn merge_order_uses_the_requested_order() {
        let [a, b, c] = ids(3).try_into().unwrap();

        assert_eq!(merge_order(&[a, b, c], &[c, a, b]).unwrap(), vec![c, a, b]);
    }

    #[test]
    fn merge_order_puts_unmentioned_projects_first_in_their_current_order() {
        let [a, b, c, d] = ids(4).try_into().unwrap();

        assert_eq!(
            merge_order(&[a, b, c, d], &[d, b]).unwrap(),
            vec![a, c, d, b]
        );
    }

    #[test]
    fn merge_order_drops_unknown_ids() {
        let [a, b, gone] = ids(3).try_into().unwrap();

        assert_eq!(merge_order(&[a, b], &[gone, b, a]).unwrap(), vec![b, a]);
    }

    #[test]
    fn merge_order_rejects_duplicates() {
        let [a, b] = ids(2).try_into().unwrap();

        assert!(matches!(
            merge_order(&[a, b], &[a, b, a]),
            Err(ProjectError::InvalidOrder(_))
        ));
    }

    #[test]
    fn merge_order_with_nothing_requested_keeps_the_current_order() {
        let [a, b] = ids(2).try_into().unwrap();

        assert_eq!(merge_order(&[a, b], &[]).unwrap(), vec![a, b]);
    }

    #[tokio::test]
    async fn new_projects_go_to_the_top() {
        let pool = migrated_pool().await;
        seed(&pool, &["a", "b", "c"]).await;

        assert_eq!(names(&pool).await, ["c", "b", "a"]);
    }

    #[tokio::test]
    async fn the_first_project_gets_sort_order_zero() {
        let pool = migrated_pool().await;

        assert_eq!(create(&pool, "a").await.sort_order, 0);
    }

    #[tokio::test]
    async fn a_new_project_goes_above_a_reordered_list() {
        let pool = migrated_pool().await;
        let [a, b, c] = seed(&pool, &["a", "b", "c"]).await.try_into().unwrap();
        Project::reorder(&pool, &[a, b, c]).await.unwrap();

        create(&pool, "d").await;

        assert_eq!(names(&pool).await, ["d", "a", "b", "c"]);
    }

    #[tokio::test]
    async fn reorder_persists_and_returns_the_new_order() {
        let pool = migrated_pool().await;
        let [a, b, c] = seed(&pool, &["a", "b", "c"]).await.try_into().unwrap();

        let returned = Project::reorder(&pool, &[b, a, c]).await.unwrap();

        let returned: Vec<_> = returned.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(returned, ["b", "a", "c"]);
        assert_eq!(names(&pool).await, ["b", "a", "c"]);
    }

    #[tokio::test]
    async fn reorder_renumbers_from_zero() {
        let pool = migrated_pool().await;
        let [a, b, c] = seed(&pool, &["a", "b", "c"]).await.try_into().unwrap();

        let projects = Project::reorder(&pool, &[c, a, b]).await.unwrap();

        let orders: Vec<_> = projects.iter().map(|p| p.sort_order).collect();
        assert_eq!(orders, [0, 1, 2]);
    }

    #[tokio::test]
    async fn reorder_puts_projects_the_caller_has_not_seen_first() {
        let pool = migrated_pool().await;
        let [a, b] = seed(&pool, &["a", "b"]).await.try_into().unwrap();
        // Created after the caller loaded [b, a].
        create(&pool, "new").await;

        Project::reorder(&pool, &[a, b]).await.unwrap();

        assert_eq!(names(&pool).await, ["new", "a", "b"]);
    }

    #[tokio::test]
    async fn reorder_ignores_deleted_projects() {
        let pool = migrated_pool().await;
        let [a, b, c] = seed(&pool, &["a", "b", "c"]).await.try_into().unwrap();
        Project::delete(&pool, b).await.unwrap();

        Project::reorder(&pool, &[a, b, c]).await.unwrap();

        assert_eq!(names(&pool).await, ["a", "c"]);
    }

    #[tokio::test]
    async fn rejected_reorder_changes_nothing() {
        let pool = migrated_pool().await;
        let [a, b] = seed(&pool, &["a", "b"]).await.try_into().unwrap();

        let result = Project::reorder(&pool, &[a, a, b]).await;

        assert!(matches!(result, Err(ProjectError::InvalidOrder(_))));
        assert_eq!(names(&pool).await, ["b", "a"]);
    }

    #[tokio::test]
    async fn reorder_of_an_empty_table_is_a_no_op() {
        let pool = migrated_pool().await;

        assert!(Project::reorder(&pool, &[]).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn sort_order_is_returned_by_every_lookup() {
        let pool = migrated_pool().await;
        let [a, b] = seed(&pool, &["a", "b"]).await.try_into().unwrap();
        Project::reorder(&pool, &[a, b]).await.unwrap();

        let found = Project::find_by_id(&pool, b).await.unwrap().unwrap();
        assert_eq!(found.sort_order, 1);

        let updated = Project::update(
            &pool,
            a,
            &UpdateProject {
                name: Some("renamed".to_string()),
                agent_prompt: None,
            },
        )
        .await
        .unwrap();
        assert_eq!(updated.sort_order, 0);
    }

    /// The events service streams each changed project by re-reading its row
    /// from an update hook, on another pooled connection, while the writer's
    /// transaction may still be open. Mirror that here and check that every
    /// re-read during a reorder sees the committed order, not the old one.
    #[tokio::test]
    async fn rows_re_read_from_the_update_hook_see_the_committed_order() {
        use std::sync::{Arc, Mutex};

        let path = std::env::temp_dir().join(format!("lr-reorder-{}.sqlite", Uuid::new_v4()));
        let options = SqliteConnectOptions::new()
            .filename(&path)
            .create_if_missing(true)
            .journal_mode(sqlx::sqlite::SqliteJournalMode::Delete);

        let seen: Arc<Mutex<Vec<(Uuid, i64)>>> = Arc::default();
        let pool_slot: Arc<Mutex<Option<SqlitePool>>> = Arc::default();
        let pool = SqlitePoolOptions::new()
            .max_connections(4)
            .after_connect({
                let seen = seen.clone();
                let pool_slot = pool_slot.clone();
                move |conn, _| {
                    let seen = seen.clone();
                    let pool_slot = pool_slot.clone();
                    Box::pin(async move {
                        let runtime = tokio::runtime::Handle::current();
                        conn.lock_handle().await?.set_update_hook(move |hook| {
                            if hook.table != "projects" {
                                return;
                            }
                            let Some(pool) = pool_slot.lock().unwrap().clone() else {
                                return;
                            };
                            let seen = seen.clone();
                            let rowid = hook.rowid;
                            runtime.spawn(async move {
                                if let Ok(Some(p)) = Project::find_by_rowid(&pool, rowid).await {
                                    seen.lock().unwrap().push((p.id, p.sort_order));
                                }
                            });
                        });
                        Ok(())
                    })
                }
            })
            .connect_with(options)
            .await
            .expect("file sqlite");
        sqlx::migrate!("./migrations").run(&pool).await.unwrap();

        let ids = seed(&pool, &["a", "b", "c", "d", "e", "f"]).await;
        *pool_slot.lock().unwrap() = Some(pool.clone());

        // Seeded projects hold sort_order 0, -1, ..., -5 (each new one goes on
        // top). Renumbering b, c, ..., f, a to 0..=5 changes every row.
        let mut order = ids.clone();
        order.rotate_left(1);
        let projects = Project::reorder(&pool, &order).await.unwrap();
        let committed: std::collections::HashMap<Uuid, i64> =
            projects.iter().map(|p| (p.id, p.sort_order)).collect();

        // Let the spawned re-reads finish.
        for _ in 0..100 {
            if seen.lock().unwrap().len() >= ids.len() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        pool.close().await;
        let _ = std::fs::remove_file(&path);

        let seen = seen.lock().unwrap().clone();
        assert_eq!(seen.len(), ids.len(), "every moved row was re-read");
        for (id, sort_order) in seen {
            assert_eq!(sort_order, committed[&id], "stale read of {id}");
        }
    }

    /// Runs every migration before the sort_order one, inserts projects the
    /// way they existed then, and checks the migration backfills the order
    /// they were already displayed in (newest first).
    #[tokio::test]
    async fn migration_backfills_newest_first() {
        let pool = empty_pool().await;
        let all = sqlx::migrate!("./migrations");
        let split = all
            .migrations
            .iter()
            .position(|m| m.version == SORT_ORDER_MIGRATION)
            .expect("sort_order migration exists");
        let before = Migrator {
            migrations: Cow::Owned(all.migrations[..split].to_vec()),
            ..sqlx::migrate!("./migrations")
        };
        before.run(&pool).await.expect("earlier migrations");

        // (name, created_at) — inserted out of chronological order, with a
        // tie that rowid (insertion order) has to break.
        let rows = [
            ("middle", "2025-02-01 00:00:00.000"),
            ("oldest", "2025-01-01 00:00:00.000"),
            ("newest", "2025-03-01 00:00:00.000"),
            ("tie-first", "2025-02-15 00:00:00.000"),
            ("tie-second", "2025-02-15 00:00:00.000"),
        ];
        for (name, created_at) in rows {
            sqlx::query("INSERT INTO projects (id, name, created_at) VALUES ($1, $2, $3)")
                .bind(Uuid::new_v4())
                .bind(name)
                .bind(created_at)
                .execute(&pool)
                .await
                .unwrap();
        }

        all.run(&pool).await.expect("remaining migrations");

        assert_eq!(
            names(&pool).await,
            ["newest", "tie-second", "tie-first", "middle", "oldest"]
        );
        let orders: Vec<_> = Project::find_all(&pool)
            .await
            .unwrap()
            .iter()
            .map(|p| p.sort_order)
            .collect();
        assert_eq!(orders, [0, 1, 2, 3, 4]);
    }

    #[tokio::test]
    async fn update_sets_keeps_and_clears_the_agent_prompt() {
        let pool = migrated_pool().await;
        let project = create(&pool, "p").await;
        assert_eq!(project.agent_prompt, None);
        let update = |name: Option<&str>, agent_prompt: Option<&str>| UpdateProject {
            name: name.map(str::to_string),
            agent_prompt: agent_prompt.map(str::to_string),
        };

        let set = Project::update(&pool, project.id, &update(None, Some(" Use pnpm \n")))
            .await
            .unwrap();
        assert_eq!(set.agent_prompt.as_deref(), Some("Use pnpm"));

        let renamed = Project::update(&pool, project.id, &update(Some("q"), None))
            .await
            .unwrap();
        assert_eq!(renamed.name, "q");
        assert_eq!(renamed.agent_prompt.as_deref(), Some("Use pnpm"));

        let cleared = Project::update(&pool, project.id, &update(None, Some("  ")))
            .await
            .unwrap();
        assert_eq!(cleared.agent_prompt, None);
        assert_eq!(cleared.name, "q");
    }
}
