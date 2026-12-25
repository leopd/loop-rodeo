use std::{
    path::{Path, PathBuf},
    str::FromStr,
    sync::Arc,
};

use sqlx::{
    Error, Pool, Sqlite, SqlitePool,
    migrate::{MigrateError, Migrator},
    sqlite::{SqliteConnectOptions, SqliteConnection, SqliteJournalMode, SqlitePoolOptions},
};
use utils::assets::asset_dir;

pub mod models;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;

const BACKUP_DIR_NAME: &str = "db_backups";
const BACKUPS_TO_KEEP: usize = 5;

/// `db.20261007T031451Z.v20261115000000.sqlite`
///
/// The version is the last migration applied *before* the backup was taken.
/// Colons are illegal in Windows filenames, so the timestamp is compact.
fn backup_file_name(now: chrono::DateTime<chrono::Utc>, applied_version: i64) -> String {
    format!(
        "db.{}.v{applied_version}.sqlite",
        now.format("%Y%m%dT%H%M%SZ")
    )
}

fn is_backup_file(name: &str) -> bool {
    name.starts_with("db.") && name.ends_with(".sqlite")
}

/// Delete all but the newest `keep` backups. The timestamp in the name sorts
/// chronologically, so a lexical sort is enough.
fn prune_backups(dir: &Path, keep: usize) -> std::io::Result<()> {
    let mut backups: Vec<PathBuf> = std::fs::read_dir(dir)?
        .filter_map(|entry| entry.ok())
        .filter(|entry| is_backup_file(&entry.file_name().to_string_lossy()))
        .map(|entry| entry.path())
        .collect();
    backups.sort();
    let excess = backups.len().saturating_sub(keep);
    for old in &backups[..excess] {
        std::fs::remove_file(old)?;
    }
    Ok(())
}

/// Copy the database into `backup_dir` if `migrator` has migrations the
/// database hasn't applied yet. A brand-new database has nothing worth saving,
/// so it is skipped. Returns the backup path when one was written.
async fn backup_before_migrating(
    pool: &Pool<Sqlite>,
    migrator: &Migrator,
    backup_dir: &Path,
) -> Result<Option<PathBuf>, Error> {
    let has_table: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = '_sqlx_migrations')",
    )
    .fetch_one(pool)
    .await?;
    if !has_table {
        return Ok(None);
    }

    let applied: Vec<i64> =
        sqlx::query_scalar("SELECT version FROM _sqlx_migrations WHERE success = 1")
            .fetch_all(pool)
            .await?;
    let Some(&latest_applied) = applied.iter().max() else {
        return Ok(None);
    };
    if !migrator
        .iter()
        .any(|m| !m.migration_type.is_down_migration() && !applied.contains(&m.version))
    {
        return Ok(None);
    }

    std::fs::create_dir_all(backup_dir)?;
    let path = backup_dir.join(backup_file_name(chrono::Utc::now(), latest_applied));
    // VACUUM INTO yields a consistent snapshot even with open connections.
    sqlx::query("VACUUM INTO ?")
        .bind(path.to_string_lossy().into_owned())
        .execute(pool)
        .await?;
    tracing::info!("Backed up database to {:?} before migrating", path);

    if let Err(e) = prune_backups(backup_dir, BACKUPS_TO_KEEP) {
        tracing::warn!("Failed to prune old database backups: {}", e);
    }
    Ok(Some(path))
}

async fn run_migrations(pool: &Pool<Sqlite>) -> Result<(), Error> {
    use std::collections::HashSet;

    let migrator = sqlx::migrate!("./migrations");
    backup_before_migrating(pool, &migrator, &asset_dir().join(BACKUP_DIR_NAME)).await?;
    let mut processed_versions: HashSet<i64> = HashSet::new();

    loop {
        match migrator.run(pool).await {
            Ok(()) => return Ok(()),
            Err(MigrateError::VersionMismatch(version)) => {
                if cfg!(debug_assertions) {
                    // return the error in debug mode to catch migration issues early
                    return Err(sqlx::Error::Migrate(Box::new(
                        MigrateError::VersionMismatch(version),
                    )));
                }

                if !cfg!(windows) {
                    // On non-Windows platforms, we do not attempt to auto-fix checksum mismatches
                    return Err(sqlx::Error::Migrate(Box::new(
                        MigrateError::VersionMismatch(version),
                    )));
                }

                // Guard against infinite loop
                if !processed_versions.insert(version) {
                    return Err(sqlx::Error::Migrate(Box::new(
                        MigrateError::VersionMismatch(version),
                    )));
                }

                // On Windows, there can be checksum mismatches due to line ending differences
                // or other platform-specific issues. Update the stored checksum and retry.
                tracing::warn!(
                    "Migration version {} has checksum mismatch, updating stored checksum (likely platform-specific difference)",
                    version
                );

                // Find the migration with the mismatched version and get its current checksum
                if let Some(migration) = migrator.iter().find(|m| m.version == version) {
                    // Update the checksum in _sqlx_migrations to match the current file
                    sqlx::query("UPDATE _sqlx_migrations SET checksum = ? WHERE version = ?")
                        .bind(&*migration.checksum)
                        .bind(version)
                        .execute(pool)
                        .await?;
                } else {
                    // Migration not found in current set, can't fix
                    return Err(sqlx::Error::Migrate(Box::new(
                        MigrateError::VersionMismatch(version),
                    )));
                }
            }
            Err(e) => return Err(e.into()),
        }
    }
}

#[derive(Clone)]
pub struct DBService {
    pub pool: Pool<Sqlite>,
}

impl DBService {
    pub async fn new() -> Result<DBService, Error> {
        let database_url = format!(
            "sqlite://{}",
            asset_dir().join("db.sqlite").to_string_lossy()
        );
        let options = SqliteConnectOptions::from_str(&database_url)?
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Delete);
        let pool = SqlitePool::connect_with(options).await?;
        run_migrations(&pool).await?;
        Ok(DBService { pool })
    }

    pub async fn new_with_after_connect<F>(after_connect: F) -> Result<DBService, Error>
    where
        F: for<'a> Fn(
                &'a mut SqliteConnection,
            ) -> std::pin::Pin<
                Box<dyn std::future::Future<Output = Result<(), Error>> + Send + 'a>,
            > + Send
            + Sync
            + 'static,
    {
        let pool = Self::create_pool(Some(Arc::new(after_connect))).await?;
        Ok(DBService { pool })
    }

    async fn create_pool<F>(after_connect: Option<Arc<F>>) -> Result<Pool<Sqlite>, Error>
    where
        F: for<'a> Fn(
                &'a mut SqliteConnection,
            ) -> std::pin::Pin<
                Box<dyn std::future::Future<Output = Result<(), Error>> + Send + 'a>,
            > + Send
            + Sync
            + 'static,
    {
        let database_url = format!(
            "sqlite://{}",
            asset_dir().join("db.sqlite").to_string_lossy()
        );
        let options = SqliteConnectOptions::from_str(&database_url)?
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Delete);

        let pool = if let Some(hook) = after_connect {
            SqlitePoolOptions::new()
                .after_connect(move |conn, _meta| {
                    let hook = hook.clone();
                    Box::pin(async move {
                        hook(conn).await?;
                        Ok(())
                    })
                })
                .connect_with(options)
                .await?
        } else {
            SqlitePool::connect_with(options).await?
        };

        run_migrations(&pool).await?;
        Ok(pool)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("vk-db-backup-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    async fn file_pool(dir: &Path) -> Pool<Sqlite> {
        let options = SqliteConnectOptions::new()
            .filename(dir.join("source.sqlite"))
            .create_if_missing(true);
        SqlitePool::connect_with(options).await.unwrap()
    }

    #[test]
    fn backup_name_is_sortable_and_has_no_colons() {
        let when = chrono::DateTime::parse_from_rfc3339("2026-10-07T03:14:51Z")
            .unwrap()
            .with_timezone(&chrono::Utc);
        let name = backup_file_name(when, 20261115000000);
        assert_eq!(name, "db.20261007T031451Z.v20261115000000.sqlite");
        assert!(is_backup_file(&name));
    }

    #[test]
    fn prune_keeps_only_the_newest_backups() {
        let dir = temp_dir();
        for stamp in ["20260101", "20260102", "20260103", "20260104"] {
            std::fs::write(dir.join(format!("db.{stamp}T000000Z.v1.sqlite")), b"").unwrap();
        }
        std::fs::write(dir.join("notes.txt"), b"").unwrap();

        prune_backups(&dir, 2).unwrap();

        let mut left: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(
            left,
            [
                "db.20260103T000000Z.v1.sqlite",
                "db.20260104T000000Z.v1.sqlite",
                "notes.txt"
            ]
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn fresh_database_is_not_backed_up() {
        let dir = temp_dir();
        let backups = dir.join("backups");
        let pool = file_pool(&dir).await;
        let migrator = sqlx::migrate!("./migrations");

        let backup = backup_before_migrating(&pool, &migrator, &backups)
            .await
            .unwrap();

        assert!(backup.is_none());
        assert!(!backups.exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn up_to_date_database_is_not_backed_up() {
        let dir = temp_dir();
        let backups = dir.join("backups");
        let pool = file_pool(&dir).await;
        let migrator = sqlx::migrate!("./migrations");
        migrator.run(&pool).await.unwrap();

        let backup = backup_before_migrating(&pool, &migrator, &backups)
            .await
            .unwrap();

        assert!(backup.is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn pending_migration_triggers_a_backup_with_the_data() {
        let dir = temp_dir();
        let backups = dir.join("backups");
        let pool = file_pool(&dir).await;
        let migrator = sqlx::migrate!("./migrations");
        migrator.run(&pool).await.unwrap();
        // Pretend the newest migration hasn't been applied yet.
        let newest = migrator.iter().map(|m| m.version).max().unwrap();
        sqlx::query("DELETE FROM _sqlx_migrations WHERE version = ?")
            .bind(newest)
            .execute(&pool)
            .await
            .unwrap();

        let path = backup_before_migrating(&pool, &migrator, &backups)
            .await
            .unwrap()
            .expect("backup should be taken");

        assert_eq!(path.parent(), Some(backups.as_path()));
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        assert!(is_backup_file(&name), "{name}");
        let backup_pool = SqlitePool::connect_with(SqliteConnectOptions::new().filename(&path))
            .await
            .unwrap();
        let tables: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM sqlite_master WHERE name = 'tasks'")
                .fetch_one(&backup_pool)
                .await
                .unwrap();
        assert_eq!(tables, 1);
        backup_pool.close().await;
        std::fs::remove_dir_all(dir).unwrap();
    }
}
