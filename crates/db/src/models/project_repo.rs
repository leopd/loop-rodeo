use std::{collections::HashSet, path::Path};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, SqlitePool};
use thiserror::Error;
use ts_rs::TS;
use uuid::Uuid;

use super::repo::Repo;

#[derive(Debug, Error)]
pub enum ProjectRepoError {
    #[error(transparent)]
    Database(#[from] sqlx::Error),
    #[error("Repository not found")]
    NotFound,
    #[error("Repository already exists in this project")]
    AlreadyExists,
    #[error("Invalid repository order: {0}")]
    InvalidOrder(String),
}

#[derive(Debug, Clone, FromRow, Serialize, Deserialize, TS)]
pub struct ProjectRepo {
    pub id: Uuid,
    pub project_id: Uuid,
    pub repo_id: Uuid,
    /// Place in the project's repo list; lower comes first. Only comparable
    /// between repos of the same project.
    #[ts(type = "number")]
    pub position: i64,
}

#[derive(Debug, Deserialize, TS)]
pub struct ReorderProjectRepos {
    /// Repo ids in the desired order, first to last.
    pub repo_ids: Vec<Uuid>,
}

#[derive(Debug, Clone, Deserialize, TS)]
pub struct CreateProjectRepo {
    pub display_name: String,
    pub git_repo_path: String,
}

impl ProjectRepo {
    pub async fn find_by_project_id(
        pool: &SqlitePool,
        project_id: Uuid,
    ) -> Result<Vec<Self>, sqlx::Error> {
        sqlx::query_as!(
            ProjectRepo,
            r#"SELECT id as "id!: Uuid",
                      project_id as "project_id!: Uuid",
                      repo_id as "repo_id!: Uuid",
                      position
               FROM project_repos
               WHERE project_id = $1
               ORDER BY position ASC"#,
            project_id
        )
        .fetch_all(pool)
        .await
    }

    pub async fn find_by_repo_id(
        pool: &SqlitePool,
        repo_id: Uuid,
    ) -> Result<Vec<Self>, sqlx::Error> {
        sqlx::query_as!(
            ProjectRepo,
            r#"SELECT id as "id!: Uuid",
                      project_id as "project_id!: Uuid",
                      repo_id as "repo_id!: Uuid",
                      position
               FROM project_repos
               WHERE repo_id = $1"#,
            repo_id
        )
        .fetch_all(pool)
        .await
    }

    /// The project's repos in project order (see [`ProjectRepo::reorder`]).
    pub async fn find_repos_for_project(
        pool: &SqlitePool,
        project_id: Uuid,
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
               JOIN project_repos pr ON r.id = pr.repo_id
               WHERE pr.project_id = $1
               ORDER BY pr.position ASC, r.display_name ASC"#,
            project_id
        )
        .fetch_all(pool)
        .await
    }

    pub async fn find_by_project_and_repo(
        pool: &SqlitePool,
        project_id: Uuid,
        repo_id: Uuid,
    ) -> Result<Option<Self>, sqlx::Error> {
        sqlx::query_as!(
            ProjectRepo,
            r#"SELECT id as "id!: Uuid",
                      project_id as "project_id!: Uuid",
                      repo_id as "repo_id!: Uuid",
                      position
               FROM project_repos
               WHERE project_id = $1 AND repo_id = $2"#,
            project_id,
            repo_id
        )
        .fetch_optional(pool)
        .await
    }

    pub async fn add_repo_to_project(
        pool: &SqlitePool,
        project_id: Uuid,
        repo_path: &str,
        repo_name: &str,
    ) -> Result<Repo, ProjectRepoError> {
        let repo = Repo::find_or_create(pool, Path::new(repo_path), repo_name).await?;

        if Self::find_by_project_and_repo(pool, project_id, repo.id)
            .await?
            .is_some()
        {
            return Err(ProjectRepoError::AlreadyExists);
        }

        Self::create(pool, project_id, repo.id).await?;

        Ok(repo)
    }

    pub async fn remove_repo_from_project(
        pool: &SqlitePool,
        project_id: Uuid,
        repo_id: Uuid,
    ) -> Result<(), ProjectRepoError> {
        let result = sqlx::query!(
            "DELETE FROM project_repos WHERE project_id = $1 AND repo_id = $2",
            project_id,
            repo_id
        )
        .execute(pool)
        .await?;

        if result.rows_affected() == 0 {
            return Err(ProjectRepoError::NotFound);
        }

        Ok(())
    }

    /// Adds `repo_id` to the end of the project's repo list.
    pub async fn create(
        executor: impl sqlx::Executor<'_, Database = sqlx::Sqlite>,
        project_id: Uuid,
        repo_id: Uuid,
    ) -> Result<Self, sqlx::Error> {
        let id = Uuid::new_v4();
        sqlx::query_as!(
            ProjectRepo,
            r#"INSERT INTO project_repos (id, project_id, repo_id, position)
               VALUES (
                   $1, $2, $3,
                   (SELECT COALESCE(MAX(position) + 1, 0)
                    FROM project_repos WHERE project_id = $2)
               )
               RETURNING id as "id!: Uuid",
                         project_id as "project_id!: Uuid",
                         repo_id as "repo_id!: Uuid",
                         position"#,
            id,
            project_id,
            repo_id
        )
        .fetch_one(executor)
        .await
    }

    /// Rewrite the project's repo order so repos appear as listed in
    /// `repo_ids`.
    ///
    /// Ids of repos that aren't (or are no longer) in the project are
    /// ignored. Repos of the project the caller didn't mention (e.g. ones
    /// added since it last loaded the list) keep their relative order and go
    /// after the listed ones, so new repos stay at the end. Returns the
    /// project's repos in the new order.
    pub async fn reorder(
        pool: &SqlitePool,
        project_id: Uuid,
        repo_ids: &[Uuid],
    ) -> Result<Vec<Repo>, ProjectRepoError> {
        let mut tx = pool.begin().await?;

        let current: Vec<Uuid> = sqlx::query_scalar!(
            r#"SELECT pr.repo_id as "repo_id!: Uuid"
               FROM project_repos pr
               JOIN repos r ON r.id = pr.repo_id
               WHERE pr.project_id = $1
               ORDER BY pr.position ASC, r.display_name ASC"#,
            project_id
        )
        .fetch_all(&mut *tx)
        .await?;

        for (position, repo_id) in merge_order(&current, repo_ids)?.iter().enumerate() {
            let position = position as i64;
            sqlx::query!(
                r#"UPDATE project_repos
                   SET position = $3
                   WHERE project_id = $1 AND repo_id = $2 AND position != $3"#,
                project_id,
                repo_id,
                position
            )
            .execute(&mut *tx)
            .await?;
        }

        tx.commit().await?;
        Ok(Self::find_repos_for_project(pool, project_id).await?)
    }
}

/// Combine the stored order (`current`) with a requested one; see
/// [`ProjectRepo::reorder`] for the rules.
fn merge_order(current: &[Uuid], requested: &[Uuid]) -> Result<Vec<Uuid>, ProjectRepoError> {
    let mut seen = HashSet::new();
    if let Some(dup) = requested.iter().find(|id| !seen.insert(**id)) {
        return Err(ProjectRepoError::InvalidOrder(format!(
            "repository {dup} listed more than once"
        )));
    }

    let existing: HashSet<&Uuid> = current.iter().collect();
    let requested = requested.iter().filter(|id| existing.contains(id));
    let unmentioned = current.iter().filter(|id| !seen.contains(*id));
    Ok(requested.chain(unmentioned).copied().collect())
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;

    use sqlx::migrate::Migrator;

    use super::*;
    use crate::{
        models::project::{CreateProject, Project},
        test_support::{empty_pool, migrated_pool},
    };

    /// Version of `20261229000000_add_position_to_project_repos.sql`.
    const POSITION_MIGRATION: i64 = 20261229000000;

    async fn project(pool: &SqlitePool) -> Uuid {
        let id = Uuid::new_v4();
        Project::create(
            pool,
            &CreateProject {
                name: format!("project-{id}"),
                repositories: vec![],
            },
            id,
        )
        .await
        .expect("create project");
        id
    }

    /// Adds a repo named `name` (at `/tmp/<name>`) to the end of the project.
    async fn add(pool: &SqlitePool, project_id: Uuid, name: &str) -> Uuid {
        ProjectRepo::add_repo_to_project(pool, project_id, &format!("/tmp/{name}"), name)
            .await
            .expect("add repo")
            .id
    }

    async fn names(pool: &SqlitePool, project_id: Uuid) -> Vec<String> {
        ProjectRepo::find_repos_for_project(pool, project_id)
            .await
            .unwrap()
            .into_iter()
            .map(|r| r.display_name)
            .collect()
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
    fn merge_order_puts_unmentioned_repos_last_in_their_current_order() {
        let [a, b, c, d] = ids(4).try_into().unwrap();

        assert_eq!(
            merge_order(&[a, b, c, d], &[d, b]).unwrap(),
            vec![d, b, a, c]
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
            Err(ProjectRepoError::InvalidOrder(_))
        ));
    }

    #[tokio::test]
    async fn new_repos_go_at_the_end_whatever_their_name() {
        let pool = migrated_pool().await;
        let p = project(&pool).await;

        add(&pool, p, "zeta").await;
        add(&pool, p, "alpha").await;
        add(&pool, p, "mid").await;

        assert_eq!(names(&pool, p).await, ["zeta", "alpha", "mid"]);
    }

    #[tokio::test]
    async fn positions_count_from_zero_per_project() {
        let pool = migrated_pool().await;
        let [p, q] = [project(&pool).await, project(&pool).await];
        add(&pool, p, "a").await;
        add(&pool, p, "b").await;
        add(&pool, q, "c").await;

        let positions =
            |rows: Vec<ProjectRepo>| rows.iter().map(|r| r.position).collect::<Vec<_>>();
        assert_eq!(
            positions(ProjectRepo::find_by_project_id(&pool, p).await.unwrap()),
            [0, 1]
        );
        assert_eq!(
            positions(ProjectRepo::find_by_project_id(&pool, q).await.unwrap()),
            [0]
        );
    }

    #[tokio::test]
    async fn a_project_created_with_repos_keeps_the_given_order() {
        let pool = migrated_pool().await;
        let p = project(&pool).await;
        for name in ["web", "api", "docs"] {
            let repo = Repo::find_or_create(&pool, Path::new(&format!("/tmp/{name}")), name)
                .await
                .unwrap();
            ProjectRepo::create(&pool, p, repo.id).await.unwrap();
        }

        assert_eq!(names(&pool, p).await, ["web", "api", "docs"]);
    }

    #[tokio::test]
    async fn reorder_persists_and_returns_the_new_order() {
        let pool = migrated_pool().await;
        let p = project(&pool).await;
        let [a, b, c] = [
            add(&pool, p, "a").await,
            add(&pool, p, "b").await,
            add(&pool, p, "c").await,
        ];

        let returned = ProjectRepo::reorder(&pool, p, &[c, a, b]).await.unwrap();

        let returned: Vec<_> = returned.iter().map(|r| r.display_name.as_str()).collect();
        assert_eq!(returned, ["c", "a", "b"]);
        assert_eq!(names(&pool, p).await, ["c", "a", "b"]);
        let positions: Vec<_> = ProjectRepo::find_by_project_id(&pool, p)
            .await
            .unwrap()
            .iter()
            .map(|r| r.position)
            .collect();
        assert_eq!(positions, [0, 1, 2]);
    }

    #[tokio::test]
    async fn reorder_puts_repos_the_caller_has_not_seen_last() {
        let pool = migrated_pool().await;
        let p = project(&pool).await;
        let [a, b] = [add(&pool, p, "a").await, add(&pool, p, "b").await];
        // Added after the caller loaded [a, b].
        add(&pool, p, "new").await;

        ProjectRepo::reorder(&pool, p, &[b, a]).await.unwrap();

        assert_eq!(names(&pool, p).await, ["b", "a", "new"]);
    }

    #[tokio::test]
    async fn a_repo_added_after_a_reorder_goes_at_the_end() {
        let pool = migrated_pool().await;
        let p = project(&pool).await;
        let [a, b] = [add(&pool, p, "a").await, add(&pool, p, "b").await];
        ProjectRepo::reorder(&pool, p, &[b, a]).await.unwrap();

        add(&pool, p, "c").await;

        assert_eq!(names(&pool, p).await, ["b", "a", "c"]);
    }

    #[tokio::test]
    async fn reorder_ignores_repos_of_other_projects() {
        let pool = migrated_pool().await;
        let [p, q] = [project(&pool).await, project(&pool).await];
        let [a, b] = [add(&pool, p, "a").await, add(&pool, p, "b").await];
        let other = add(&pool, q, "other").await;

        ProjectRepo::reorder(&pool, p, &[other, b, a])
            .await
            .unwrap();

        assert_eq!(names(&pool, p).await, ["b", "a"]);
        assert_eq!(names(&pool, q).await, ["other"]);
    }

    #[tokio::test]
    async fn a_shared_repo_has_its_own_place_in_each_project() {
        let pool = migrated_pool().await;
        let [p, q] = [project(&pool).await, project(&pool).await];
        let shared = add(&pool, p, "shared").await;
        let a = add(&pool, p, "a").await;
        add(&pool, q, "b").await;
        add(&pool, q, "shared").await;

        ProjectRepo::reorder(&pool, p, &[a, shared]).await.unwrap();

        assert_eq!(names(&pool, p).await, ["a", "shared"]);
        assert_eq!(names(&pool, q).await, ["b", "shared"]);
    }

    #[tokio::test]
    async fn rejected_reorder_changes_nothing() {
        let pool = migrated_pool().await;
        let p = project(&pool).await;
        let [a, b] = [add(&pool, p, "a").await, add(&pool, p, "b").await];

        let result = ProjectRepo::reorder(&pool, p, &[b, b, a]).await;

        assert!(matches!(result, Err(ProjectRepoError::InvalidOrder(_))));
        assert_eq!(names(&pool, p).await, ["a", "b"]);
    }

    #[tokio::test]
    async fn removing_a_repo_keeps_the_others_in_order() {
        let pool = migrated_pool().await;
        let p = project(&pool).await;
        let [a, b, c] = [
            add(&pool, p, "a").await,
            add(&pool, p, "b").await,
            add(&pool, p, "c").await,
        ];
        ProjectRepo::reorder(&pool, p, &[c, b, a]).await.unwrap();

        ProjectRepo::remove_repo_from_project(&pool, p, b)
            .await
            .unwrap();
        add(&pool, p, "d").await;

        assert_eq!(names(&pool, p).await, ["c", "a", "d"]);
    }

    /// Runs every migration before the position one, links repos the way they
    /// existed then, and checks the migration backfills the order they were
    /// already listed in (by display name, per project).
    #[tokio::test]
    async fn migration_backfills_display_name_order() {
        let pool = empty_pool().await;
        let all = sqlx::migrate!("./migrations");
        let split = all
            .migrations
            .iter()
            .position(|m| m.version == POSITION_MIGRATION)
            .expect("position migration exists");
        let before = Migrator {
            migrations: Cow::Owned(all.migrations[..split].to_vec()),
            ..sqlx::migrate!("./migrations")
        };
        before.run(&pool).await.expect("earlier migrations");

        let [p, q] = [Uuid::new_v4(), Uuid::new_v4()];
        for id in [p, q] {
            sqlx::query("INSERT INTO projects (id, name) VALUES ($1, $2)")
                .bind(id)
                .bind(id.to_string())
                .execute(&pool)
                .await
                .unwrap();
        }
        // (project, path, display name) — linked out of name order, with two
        // repos sharing a name that rowid (link order) has to break.
        let links = [
            (p, "/r/web", "web"),
            (p, "/r/api", "api"),
            (p, "/r/twin-1", "twin"),
            (p, "/r/twin-2", "twin"),
            (q, "/r/zeta", "zeta"),
            (q, "/r/beta", "beta"),
        ];
        let mut twins = Vec::new();
        for (project_id, path, display_name) in links {
            let repo_id = Uuid::new_v4();
            sqlx::query("INSERT INTO repos (id, path, name, display_name) VALUES ($1, $2, $3, $3)")
                .bind(repo_id)
                .bind(path)
                .bind(display_name)
                .execute(&pool)
                .await
                .unwrap();
            sqlx::query("INSERT INTO project_repos (id, project_id, repo_id) VALUES ($1, $2, $3)")
                .bind(Uuid::new_v4())
                .bind(project_id)
                .bind(repo_id)
                .execute(&pool)
                .await
                .unwrap();
            if display_name == "twin" {
                twins.push(repo_id);
            }
        }

        all.run(&pool).await.expect("remaining migrations");

        let order = |rows: Vec<ProjectRepo>| {
            rows.iter()
                .map(|r| (r.repo_id, r.position))
                .collect::<Vec<_>>()
        };
        let p_rows = order(ProjectRepo::find_by_project_id(&pool, p).await.unwrap());
        assert_eq!(names(&pool, p).await, ["api", "twin", "twin", "web"]);
        assert_eq!(
            p_rows.iter().map(|(_, pos)| *pos).collect::<Vec<_>>(),
            [0, 1, 2, 3]
        );
        assert_eq!([p_rows[1].0, p_rows[2].0], [twins[0], twins[1]]);
        assert_eq!(names(&pool, q).await, ["beta", "zeta"]);
        let q_positions: Vec<_> = order(ProjectRepo::find_by_project_id(&pool, q).await.unwrap())
            .iter()
            .map(|(_, pos)| *pos)
            .collect();
        assert_eq!(q_positions, [0, 1]);
    }
}
