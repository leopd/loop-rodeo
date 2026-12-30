use std::path::PathBuf;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, SqlitePool};
use ts_rs::TS;
use uuid::Uuid;

use super::repo::Repo;

#[derive(Debug, Clone, FromRow, Serialize, Deserialize, TS)]
pub struct WorkspaceRepo {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub repo_id: Uuid,
    pub target_branch: String,
    #[ts(type = "Date")]
    pub created_at: DateTime<Utc>,
    #[ts(type = "Date")]
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize, TS)]
pub struct CreateWorkspaceRepo {
    pub repo_id: Uuid,
    pub target_branch: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct RepoWithTargetBranch {
    #[serde(flatten)]
    pub repo: Repo,
    pub target_branch: String,
}

/// Repo info with copy_files configuration.
#[derive(Debug, Clone)]
pub struct RepoWithCopyFiles {
    pub id: Uuid,
    pub path: PathBuf,
    pub name: String,
    pub copy_files: Option<String>,
}

/// Queries that list an attempt's repos return them in the order of its
/// project's repo list (`project_repos.position`). Repos since removed from
/// the project go last, by display name.
impl WorkspaceRepo {
    pub async fn create_many(
        pool: &SqlitePool,
        workspace_id: Uuid,
        repos: &[CreateWorkspaceRepo],
    ) -> Result<Vec<Self>, sqlx::Error> {
        if repos.is_empty() {
            return Ok(Vec::new());
        }

        // Build bulk insert query with VALUES for each repo
        // SQLite doesn't have great support for bulk inserts with RETURNING,
        // so we'll use a transaction to batch the inserts efficiently
        let mut tx = pool.begin().await?;
        let mut results = Vec::with_capacity(repos.len());

        for repo in repos {
            let id = Uuid::new_v4();
            let workspace_repo = sqlx::query_as!(
                WorkspaceRepo,
                r#"INSERT INTO workspace_repos (id, workspace_id, repo_id, target_branch)
                   VALUES ($1, $2, $3, $4)
                   RETURNING id as "id!: Uuid",
                             workspace_id as "workspace_id!: Uuid",
                             repo_id as "repo_id!: Uuid",
                             target_branch,
                             created_at as "created_at!: DateTime<Utc>",
                             updated_at as "updated_at!: DateTime<Utc>""#,
                id,
                workspace_id,
                repo.repo_id,
                repo.target_branch
            )
            .fetch_one(&mut *tx)
            .await?;
            results.push(workspace_repo);
        }

        tx.commit().await?;
        Ok(results)
    }

    pub async fn find_by_workspace_id(
        pool: &SqlitePool,
        workspace_id: Uuid,
    ) -> Result<Vec<Self>, sqlx::Error> {
        sqlx::query_as!(
            WorkspaceRepo,
            r#"SELECT wr.id as "id!: Uuid",
                      wr.workspace_id as "workspace_id!: Uuid",
                      wr.repo_id as "repo_id!: Uuid",
                      wr.target_branch,
                      wr.created_at as "created_at!: DateTime<Utc>",
                      wr.updated_at as "updated_at!: DateTime<Utc>"
               FROM workspace_repos wr
               JOIN repos r ON r.id = wr.repo_id
               JOIN workspaces w ON w.id = wr.workspace_id
               JOIN tasks t ON t.id = w.task_id
               LEFT JOIN project_repos pr
                   ON pr.project_id = t.project_id AND pr.repo_id = wr.repo_id
               WHERE wr.workspace_id = $1
               ORDER BY pr.position IS NULL, pr.position ASC, r.display_name ASC"#,
            workspace_id
        )
        .fetch_all(pool)
        .await
    }

    pub async fn find_repos_for_workspace(
        pool: &SqlitePool,
        workspace_id: Uuid,
    ) -> Result<Vec<Repo>, sqlx::Error> {
        sqlx::query_as!(
            Repo,
            r#"SELECT r.id as "id!: Uuid",
                      r.path,
                      r.name,
                      r.display_name,
                      r.setup_script,
                      r.cleanup_script,
                      r.archive_script,
                      r.copy_files,
                      r.parallel_setup_script as "parallel_setup_script!: bool",
                      r.dev_server_script,
                      r.default_target_branch,
                      r.default_working_dir,
                      r.created_at as "created_at!: DateTime<Utc>",
                      r.updated_at as "updated_at!: DateTime<Utc>"
               FROM repos r
               JOIN workspace_repos wr ON r.id = wr.repo_id
               JOIN workspaces w ON w.id = wr.workspace_id
               JOIN tasks t ON t.id = w.task_id
               LEFT JOIN project_repos pr
                   ON pr.project_id = t.project_id AND pr.repo_id = r.id
               WHERE wr.workspace_id = $1
               ORDER BY pr.position IS NULL, pr.position ASC, r.display_name ASC"#,
            workspace_id
        )
        .fetch_all(pool)
        .await
    }

    pub async fn find_repos_with_target_branch_for_workspace(
        pool: &SqlitePool,
        workspace_id: Uuid,
    ) -> Result<Vec<RepoWithTargetBranch>, sqlx::Error> {
        let rows = sqlx::query!(
            r#"SELECT r.id as "id!: Uuid",
                      r.path,
                      r.name,
                      r.display_name,
                      r.setup_script,
                      r.cleanup_script,
                      r.archive_script,
                      r.copy_files,
                      r.parallel_setup_script as "parallel_setup_script!: bool",
                      r.dev_server_script,
                      r.default_target_branch,
                      r.default_working_dir,
                      r.created_at as "created_at!: DateTime<Utc>",
                      r.updated_at as "updated_at!: DateTime<Utc>",
                      wr.target_branch
               FROM repos r
               JOIN workspace_repos wr ON r.id = wr.repo_id
               JOIN workspaces w ON w.id = wr.workspace_id
               JOIN tasks t ON t.id = w.task_id
               LEFT JOIN project_repos pr
                   ON pr.project_id = t.project_id AND pr.repo_id = r.id
               WHERE wr.workspace_id = $1
               ORDER BY pr.position IS NULL, pr.position ASC, r.display_name ASC"#,
            workspace_id
        )
        .fetch_all(pool)
        .await?;

        Ok(rows
            .into_iter()
            .map(|row| RepoWithTargetBranch {
                repo: Repo {
                    id: row.id,
                    path: PathBuf::from(row.path),
                    name: row.name,
                    display_name: row.display_name,
                    setup_script: row.setup_script,
                    cleanup_script: row.cleanup_script,
                    archive_script: row.archive_script,
                    copy_files: row.copy_files,
                    parallel_setup_script: row.parallel_setup_script,
                    dev_server_script: row.dev_server_script,
                    default_target_branch: row.default_target_branch,
                    default_working_dir: row.default_working_dir,
                    created_at: row.created_at,
                    updated_at: row.updated_at,
                },
                target_branch: row.target_branch,
            })
            .collect())
    }

    pub async fn find_by_workspace_and_repo_id(
        pool: &SqlitePool,
        workspace_id: Uuid,
        repo_id: Uuid,
    ) -> Result<Option<Self>, sqlx::Error> {
        sqlx::query_as!(
            WorkspaceRepo,
            r#"SELECT id as "id!: Uuid",
                      workspace_id as "workspace_id!: Uuid",
                      repo_id as "repo_id!: Uuid",
                      target_branch,
                      created_at as "created_at!: DateTime<Utc>",
                      updated_at as "updated_at!: DateTime<Utc>"
               FROM workspace_repos
               WHERE workspace_id = $1 AND repo_id = $2"#,
            workspace_id,
            repo_id
        )
        .fetch_optional(pool)
        .await
    }

    pub async fn update_target_branch(
        pool: &SqlitePool,
        workspace_id: Uuid,
        repo_id: Uuid,
        new_target_branch: &str,
    ) -> Result<(), sqlx::Error> {
        sqlx::query!(
            "UPDATE workspace_repos SET target_branch = $1, updated_at = datetime('now') WHERE workspace_id = $2 AND repo_id = $3",
            new_target_branch,
            workspace_id,
            repo_id
        )
        .execute(pool)
        .await?;
        Ok(())
    }

    pub async fn update_target_branch_for_children_of_workspace(
        pool: &SqlitePool,
        parent_workspace_id: Uuid,
        old_branch: &str,
        new_branch: &str,
    ) -> Result<u64, sqlx::Error> {
        let result = sqlx::query!(
            r#"UPDATE workspace_repos
               SET target_branch = $1, updated_at = datetime('now')
               WHERE target_branch = $2
                 AND workspace_id IN (
                     SELECT w.id FROM workspaces w
                     JOIN tasks t ON w.task_id = t.id
                     WHERE t.parent_workspace_id = $3
                 )"#,
            new_branch,
            old_branch,
            parent_workspace_id
        )
        .execute(pool)
        .await?;
        Ok(result.rows_affected())
    }

    pub async fn find_unique_repos_for_task(
        pool: &SqlitePool,
        task_id: Uuid,
    ) -> Result<Vec<Repo>, sqlx::Error> {
        sqlx::query_as!(
            Repo,
            r#"SELECT r.id as "id!: Uuid",
                      r.path,
                      r.name,
                      r.display_name,
                      r.setup_script,
                      r.cleanup_script,
                      r.archive_script,
                      r.copy_files,
                      r.parallel_setup_script as "parallel_setup_script!: bool",
                      r.dev_server_script,
                      r.default_target_branch,
                      r.default_working_dir,
                      r.created_at as "created_at!: DateTime<Utc>",
                      r.updated_at as "updated_at!: DateTime<Utc>"
               FROM repos r
               JOIN tasks t ON t.id = $1
               LEFT JOIN project_repos pr
                   ON pr.project_id = t.project_id AND pr.repo_id = r.id
               WHERE r.id IN (
                   SELECT wr.repo_id
                   FROM workspace_repos wr
                   JOIN workspaces w ON wr.workspace_id = w.id
                   WHERE w.task_id = $1
               )
               ORDER BY pr.position IS NULL, pr.position ASC, r.display_name ASC"#,
            task_id
        )
        .fetch_all(pool)
        .await
    }

    /// Find repos for a workspace with their copy_files configuration.
    pub async fn find_repos_with_copy_files(
        pool: &SqlitePool,
        workspace_id: Uuid,
    ) -> Result<Vec<RepoWithCopyFiles>, sqlx::Error> {
        let rows = sqlx::query!(
            r#"SELECT r.id as "id!: Uuid", r.path, r.name, r.copy_files
               FROM repos r
               JOIN workspace_repos wr ON r.id = wr.repo_id
               JOIN workspaces w ON w.id = wr.workspace_id
               JOIN tasks t ON t.id = w.task_id
               LEFT JOIN project_repos pr
                   ON pr.project_id = t.project_id AND pr.repo_id = r.id
               WHERE wr.workspace_id = $1
               ORDER BY pr.position IS NULL, pr.position ASC, r.display_name ASC"#,
            workspace_id
        )
        .fetch_all(pool)
        .await?;

        Ok(rows
            .into_iter()
            .map(|row| RepoWithCopyFiles {
                id: row.id,
                path: PathBuf::from(row.path),
                name: row.name,
                copy_files: row.copy_files,
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        models::{
            project::{CreateProject, Project},
            project_repo::ProjectRepo,
            task::{CreateTask, Task},
            workspace::{CreateWorkspace, Workspace},
        },
        test_support::migrated_pool,
    };

    struct Seeded {
        project_id: Uuid,
        task_id: Uuid,
        workspace_id: Uuid,
        /// By name: "a", "b", "c", added to the project in that order.
        repos: Vec<Uuid>,
    }

    /// A project with repos "a", "b", "c" (in that order) and one attempt
    /// on all of them, linked to the attempt in the order `link`.
    async fn seed(pool: &SqlitePool, link: [usize; 3]) -> Seeded {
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
        let mut repos = Vec::new();
        for name in ["a", "b", "c"] {
            let repo =
                ProjectRepo::add_repo_to_project(pool, project_id, &format!("/tmp/{name}"), name)
                    .await
                    .unwrap();
            repos.push(repo.id);
        }
        let task_id = Uuid::new_v4();
        Task::create(
            pool,
            &CreateTask::from_title_description(project_id, "t".to_string(), None),
            task_id,
        )
        .await
        .unwrap();
        let workspace_id = add_workspace(pool, task_id, link.map(|i| repos[i])).await;
        Seeded {
            project_id,
            task_id,
            workspace_id,
            repos,
        }
    }

    async fn add_workspace(
        pool: &SqlitePool,
        task_id: Uuid,
        repos: impl IntoIterator<Item = Uuid>,
    ) -> Uuid {
        let workspace_id = Uuid::new_v4();
        Workspace::create(
            pool,
            &CreateWorkspace {
                branch: "lr/x".to_string(),
                agent_working_dir: None,
            },
            workspace_id,
            task_id,
        )
        .await
        .unwrap();
        let repos: Vec<_> = repos
            .into_iter()
            .map(|repo_id| CreateWorkspaceRepo {
                repo_id,
                target_branch: "main".to_string(),
            })
            .collect();
        WorkspaceRepo::create_many(pool, workspace_id, &repos)
            .await
            .unwrap();
        workspace_id
    }

    /// Every query that lists an attempt's repos, as repo ids.
    async fn all_listings(pool: &SqlitePool, s: &Seeded) -> Vec<(&'static str, Vec<Uuid>)> {
        let w = s.workspace_id;
        vec![
            (
                "find_by_workspace_id",
                WorkspaceRepo::find_by_workspace_id(pool, w)
                    .await
                    .unwrap()
                    .iter()
                    .map(|r| r.repo_id)
                    .collect(),
            ),
            (
                "find_repos_for_workspace",
                WorkspaceRepo::find_repos_for_workspace(pool, w)
                    .await
                    .unwrap()
                    .iter()
                    .map(|r| r.id)
                    .collect(),
            ),
            (
                "find_repos_with_target_branch_for_workspace",
                WorkspaceRepo::find_repos_with_target_branch_for_workspace(pool, w)
                    .await
                    .unwrap()
                    .iter()
                    .map(|r| r.repo.id)
                    .collect(),
            ),
            (
                "find_repos_with_copy_files",
                WorkspaceRepo::find_repos_with_copy_files(pool, w)
                    .await
                    .unwrap()
                    .iter()
                    .map(|r| r.id)
                    .collect(),
            ),
            (
                "find_unique_repos_for_task",
                WorkspaceRepo::find_unique_repos_for_task(pool, s.task_id)
                    .await
                    .unwrap()
                    .iter()
                    .map(|r| r.id)
                    .collect(),
            ),
        ]
    }

    async fn assert_all_listed_as(pool: &SqlitePool, s: &Seeded, expected: &[Uuid]) {
        for (query, ids) in all_listings(pool, s).await {
            assert_eq!(ids, expected, "{query}");
        }
    }

    #[tokio::test]
    async fn attempt_repos_follow_the_project_order_not_the_link_order() {
        let pool = migrated_pool().await;
        let s = seed(&pool, [2, 0, 1]).await;
        let [a, b, c] = s.repos[..].try_into().unwrap();

        assert_all_listed_as(&pool, &s, &[a, b, c]).await;
    }

    #[tokio::test]
    async fn attempt_repos_follow_a_reorder_of_the_project() {
        let pool = migrated_pool().await;
        let s = seed(&pool, [0, 1, 2]).await;
        let [a, b, c] = s.repos[..].try_into().unwrap();

        ProjectRepo::reorder(&pool, s.project_id, &[c, a, b])
            .await
            .unwrap();

        assert_all_listed_as(&pool, &s, &[c, a, b]).await;
    }

    #[tokio::test]
    async fn repos_removed_from_the_project_go_last_by_name() {
        let pool = migrated_pool().await;
        let s = seed(&pool, [0, 1, 2]).await;
        let [a, b, c] = s.repos[..].try_into().unwrap();
        ProjectRepo::reorder(&pool, s.project_id, &[c, b, a])
            .await
            .unwrap();

        ProjectRepo::remove_repo_from_project(&pool, s.project_id, a)
            .await
            .unwrap();

        assert_all_listed_as(&pool, &s, &[c, b, a]).await;
        ProjectRepo::remove_repo_from_project(&pool, s.project_id, c)
            .await
            .unwrap();
        // Both gone: they sort after b, by name.
        assert_all_listed_as(&pool, &s, &[b, a, c]).await;
    }

    #[tokio::test]
    async fn task_repos_are_listed_once_across_attempts() {
        let pool = migrated_pool().await;
        let s = seed(&pool, [1, 2, 0]).await;
        let [a, b, c] = s.repos[..].try_into().unwrap();
        add_workspace(&pool, s.task_id, [c, a]).await;

        let repos: Vec<_> = WorkspaceRepo::find_unique_repos_for_task(&pool, s.task_id)
            .await
            .unwrap()
            .iter()
            .map(|r| r.id)
            .collect();

        assert_eq!(repos, [a, b, c]);
    }
}
