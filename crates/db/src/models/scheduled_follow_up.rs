use chrono::{DateTime, Utc};
use executors::profile::ExecutorProfileId;
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, SqlitePool};
use ts_rs::TS;
use uuid::Uuid;

/// A follow-up message that will be sent to a session at `scheduled_for`.
/// At most one exists per session.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct ScheduledFollowUp {
    pub session_id: Uuid,
    pub prompt: String,
    pub executor_profile_id: ExecutorProfileId,
    pub scheduled_for: DateTime<Utc>,
    /// Set when the scheduler tried to send the message and failed.
    pub last_error: Option<String>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, FromRow)]
struct ScheduledFollowUpRow {
    session_id: Uuid,
    prompt: String,
    executor_profile_id: String,
    scheduled_for: DateTime<Utc>,
    last_error: Option<String>,
    created_at: DateTime<Utc>,
}

impl TryFrom<ScheduledFollowUpRow> for ScheduledFollowUp {
    type Error = sqlx::Error;

    fn try_from(row: ScheduledFollowUpRow) -> Result<Self, Self::Error> {
        Ok(Self {
            session_id: row.session_id,
            prompt: row.prompt,
            executor_profile_id: serde_json::from_str(&row.executor_profile_id)
                .map_err(|e| sqlx::Error::Decode(Box::new(e)))?,
            scheduled_for: row.scheduled_for,
            last_error: row.last_error,
            created_at: row.created_at,
        })
    }
}

// A macro rather than a const so queries can concat!() it and stay &'static str,
// which sqlx 0.9 requires of SQL that isn't wrapped in AssertSqlSafe.
macro_rules! columns {
    () => {
        "session_id, prompt, executor_profile_id, scheduled_for, last_error, created_at"
    };
}

impl ScheduledFollowUp {
    /// Create or replace the scheduled follow-up for a session.
    pub async fn upsert(
        pool: &SqlitePool,
        session_id: Uuid,
        prompt: &str,
        executor_profile_id: &ExecutorProfileId,
        scheduled_for: DateTime<Utc>,
    ) -> Result<Self, sqlx::Error> {
        let profile_json = serde_json::to_string(executor_profile_id)
            .map_err(|e| sqlx::Error::Encode(Box::new(e)))?;
        let row = sqlx::query_as::<_, ScheduledFollowUpRow>(concat!(
            "INSERT INTO scheduled_follow_ups
                 (session_id, prompt, executor_profile_id, scheduled_for)
             VALUES ($1, $2, $3, $4)
             ON CONFLICT(session_id) DO UPDATE SET
                 prompt = excluded.prompt,
                 executor_profile_id = excluded.executor_profile_id,
                 scheduled_for = excluded.scheduled_for,
                 last_error = NULL,
                 created_at = datetime('now', 'subsec')
             RETURNING ",
            columns!()
        ))
        .bind(session_id)
        .bind(prompt)
        .bind(profile_json)
        .bind(scheduled_for)
        .fetch_one(pool)
        .await?;
        row.try_into()
    }

    pub async fn find_by_session_id(
        pool: &SqlitePool,
        session_id: Uuid,
    ) -> Result<Option<Self>, sqlx::Error> {
        sqlx::query_as::<_, ScheduledFollowUpRow>(concat!(
            "SELECT ",
            columns!(),
            " FROM scheduled_follow_ups WHERE session_id = $1"
        ))
        .bind(session_id)
        .fetch_optional(pool)
        .await?
        .map(Self::try_from)
        .transpose()
    }

    /// Schedules whose time has arrived and that have not already failed.
    /// Failed ones stay in the table so the UI can show the error, but are
    /// not retried automatically.
    pub async fn find_due(pool: &SqlitePool, now: DateTime<Utc>) -> Result<Vec<Self>, sqlx::Error> {
        sqlx::query_as::<_, ScheduledFollowUpRow>(concat!(
            "SELECT ",
            columns!(),
            " FROM scheduled_follow_ups
             WHERE scheduled_for <= $1 AND last_error IS NULL
             ORDER BY scheduled_for ASC"
        ))
        .bind(now)
        .fetch_all(pool)
        .await?
        .into_iter()
        .map(Self::try_from)
        .collect()
    }

    pub async fn set_error(
        pool: &SqlitePool,
        session_id: Uuid,
        error: &str,
    ) -> Result<(), sqlx::Error> {
        sqlx::query("UPDATE scheduled_follow_ups SET last_error = $2 WHERE session_id = $1")
            .bind(session_id)
            .bind(error)
            .execute(pool)
            .await?;
        Ok(())
    }

    /// Re-emit the session's task on the live task stream.
    ///
    /// Task cards show a "scheduled" indicator derived from this table, but the
    /// stream only reacts to writes to `tasks`. A no-op update of the task row
    /// fires the same change hook without altering any data.
    pub async fn notify_task(pool: &SqlitePool, session_id: Uuid) -> Result<(), sqlx::Error> {
        sqlx::query(
            "UPDATE tasks SET updated_at = updated_at
             WHERE id = (SELECT w.task_id FROM sessions s
                         JOIN workspaces w ON w.id = s.workspace_id
                         WHERE s.id = $1)",
        )
        .bind(session_id)
        .execute(pool)
        .await?;
        Ok(())
    }

    /// Delete the schedule. Returns whether a row was removed.
    pub async fn delete(pool: &SqlitePool, session_id: Uuid) -> Result<bool, sqlx::Error> {
        let result = sqlx::query("DELETE FROM scheduled_follow_ups WHERE session_id = $1")
            .bind(session_id)
            .execute(pool)
            .await?;
        Ok(result.rows_affected() > 0)
    }
}

#[cfg(test)]
mod tests {
    use chrono::Duration;
    use executors::executors::BaseCodingAgent;

    use super::*;

    async fn pool() -> SqlitePool {
        let pool = SqlitePool::connect(":memory:").await.unwrap();
        sqlx::query(
            "CREATE TABLE scheduled_follow_ups (
                session_id BLOB PRIMARY KEY NOT NULL,
                prompt TEXT NOT NULL,
                executor_profile_id TEXT NOT NULL,
                scheduled_for TEXT NOT NULL,
                last_error TEXT,
                created_at TEXT NOT NULL DEFAULT (datetime('now', 'subsec'))
            )",
        )
        .execute(&pool)
        .await
        .unwrap();
        pool
    }

    fn profile() -> ExecutorProfileId {
        ExecutorProfileId {
            executor: BaseCodingAgent::ClaudeCode,
            variant: None,
        }
    }

    #[tokio::test]
    async fn upsert_replaces_existing_schedule() {
        let pool = pool().await;
        let id = Uuid::new_v4();
        let t1 = Utc::now() + Duration::hours(1);
        let t2 = Utc::now() + Duration::hours(2);

        ScheduledFollowUp::upsert(&pool, id, "first", &profile(), t1)
            .await
            .unwrap();
        ScheduledFollowUp::set_error(&pool, id, "boom")
            .await
            .unwrap();
        ScheduledFollowUp::upsert(&pool, id, "second", &profile(), t2)
            .await
            .unwrap();

        let found = ScheduledFollowUp::find_by_session_id(&pool, id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(found.prompt, "second");
        assert_eq!(found.scheduled_for, t2);
        assert_eq!(found.last_error, None, "re-scheduling clears the error");
    }

    #[tokio::test]
    async fn find_due_returns_only_past_due_unfailed_rows() {
        let pool = pool().await;
        let now = Utc::now();
        let (due, future, failed) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());

        for (id, offset) in [(due, -5), (future, 60), (failed, -5)] {
            ScheduledFollowUp::upsert(&pool, id, "p", &profile(), now + Duration::minutes(offset))
                .await
                .unwrap();
        }
        ScheduledFollowUp::set_error(&pool, failed, "boom")
            .await
            .unwrap();

        let found = ScheduledFollowUp::find_due(&pool, now).await.unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].session_id, due);
    }

    #[tokio::test]
    async fn delete_reports_whether_a_row_existed() {
        let pool = pool().await;
        let id = Uuid::new_v4();
        ScheduledFollowUp::upsert(&pool, id, "p", &profile(), Utc::now())
            .await
            .unwrap();

        assert!(ScheduledFollowUp::delete(&pool, id).await.unwrap());
        assert!(!ScheduledFollowUp::delete(&pool, id).await.unwrap());
    }
}
