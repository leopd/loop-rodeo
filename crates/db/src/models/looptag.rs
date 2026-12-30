//! Looptags attached to cards, the record of what they did, and messages
//! waiting for a card's main agent. See `docs/design/looptags.md`.
//!
//! Queries are built at runtime (`sqlx::query_as` with `FromRow`) rather than
//! with the checked macros, as in `scheduled_follow_up.rs`, so iterating on
//! these tables doesn't churn the SQLx offline cache.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::{FromRow, SqlitePool};
use ts_rs::TS;
use uuid::Uuid;

/// One looptag attached to a card. The card's looptags are ordered by
/// `position`, which is the order they act in at every hook.
#[derive(Debug, Clone, FromRow, Serialize, Deserialize, TS)]
pub struct TaskLooptag {
    pub id: Uuid,
    pub task_id: Uuid,
    /// The name it was attached by, possibly qualified (`project:review`).
    pub name: String,
    #[ts(type = "number")]
    pub position: i64,
    /// Firings since it was attached.
    #[ts(type = "number")]
    pub firings: i64,
    /// A "once per operator message" hook has fired since the operator's last
    /// message.
    pub rested: bool,
    pub last_fired_at: Option<DateTime<Utc>>,
    /// The session that attached it; `None` for the operator.
    pub attached_by_session_id: Option<Uuid>,
    pub created_at: DateTime<Utc>,
}

macro_rules! looptag_columns {
    () => {
        "id, task_id, name, position, firings, rested, last_fired_at, attached_by_session_id, created_at"
    };
}

impl TaskLooptag {
    /// The card's looptags in card order.
    pub async fn find_by_task(pool: &SqlitePool, task_id: Uuid) -> Result<Vec<Self>, sqlx::Error> {
        sqlx::query_as::<_, Self>(concat!(
            "SELECT ",
            looptag_columns!(),
            " FROM task_looptags WHERE task_id = $1 ORDER BY position ASC, created_at ASC"
        ))
        .bind(task_id)
        .fetch_all(pool)
        .await
    }

    pub async fn find_by_id(pool: &SqlitePool, id: Uuid) -> Result<Option<Self>, sqlx::Error> {
        sqlx::query_as::<_, Self>(concat!(
            "SELECT ",
            looptag_columns!(),
            " FROM task_looptags WHERE id = $1"
        ))
        .bind(id)
        .fetch_optional(pool)
        .await
    }

    pub async fn find_by_name(
        pool: &SqlitePool,
        task_id: Uuid,
        name: &str,
    ) -> Result<Option<Self>, sqlx::Error> {
        sqlx::query_as::<_, Self>(concat!(
            "SELECT ",
            looptag_columns!(),
            " FROM task_looptags WHERE task_id = $1 AND name = $2"
        ))
        .bind(task_id)
        .bind(name)
        .fetch_optional(pool)
        .await
    }

    /// Every attachment, for the timer: there are only ever a few.
    pub async fn find_all(pool: &SqlitePool) -> Result<Vec<Self>, sqlx::Error> {
        sqlx::query_as::<_, Self>(concat!(
            "SELECT ",
            looptag_columns!(),
            " FROM task_looptags ORDER BY task_id, position ASC"
        ))
        .fetch_all(pool)
        .await
    }

    /// Attach `name` to the card at `position` (0-based; `None` or past the end
    /// appends). Returns `None` if it is already attached.
    pub async fn attach(
        pool: &SqlitePool,
        task_id: Uuid,
        name: &str,
        position: Option<usize>,
        attached_by_session_id: Option<Uuid>,
    ) -> Result<Option<Self>, sqlx::Error> {
        if Self::find_by_name(pool, task_id, name).await?.is_some() {
            return Ok(None);
        }
        let mut tx = pool.begin().await?;
        let existing: Vec<Uuid> = sqlx::query_scalar(
            "SELECT id FROM task_looptags WHERE task_id = $1 ORDER BY position ASC, created_at ASC",
        )
        .bind(task_id)
        .fetch_all(&mut *tx)
        .await?;
        let id = Uuid::new_v4();
        let mut order = existing;
        let at = position.unwrap_or(order.len()).min(order.len());
        order.insert(at, id);
        sqlx::query(
            "INSERT INTO task_looptags (id, task_id, name, position, attached_by_session_id)
             VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(id)
        .bind(task_id)
        .bind(name)
        .bind(at as i64)
        .bind(attached_by_session_id)
        .execute(&mut *tx)
        .await?;
        write_positions(&mut tx, &order).await?;
        tx.commit().await?;
        Self::find_by_id(pool, id).await
    }

    /// Detach by id. Returns whether anything was removed.
    pub async fn detach(pool: &SqlitePool, id: Uuid) -> Result<bool, sqlx::Error> {
        let Some(row) = Self::find_by_id(pool, id).await? else {
            return Ok(false);
        };
        let mut tx = pool.begin().await?;
        sqlx::query("DELETE FROM task_looptags WHERE id = $1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        let order: Vec<Uuid> = sqlx::query_scalar(
            "SELECT id FROM task_looptags WHERE task_id = $1 ORDER BY position ASC, created_at ASC",
        )
        .bind(row.task_id)
        .fetch_all(&mut *tx)
        .await?;
        write_positions(&mut tx, &order).await?;
        tx.commit().await?;
        Ok(true)
    }

    /// Move an attachment to `position` (0-based, clamped to the list).
    pub async fn move_to(pool: &SqlitePool, id: Uuid, position: usize) -> Result<(), sqlx::Error> {
        let Some(row) = Self::find_by_id(pool, id).await? else {
            return Ok(());
        };
        let mut tx = pool.begin().await?;
        let mut order: Vec<Uuid> = sqlx::query_scalar(
            "SELECT id FROM task_looptags WHERE task_id = $1 ORDER BY position ASC, created_at ASC",
        )
        .bind(row.task_id)
        .fetch_all(&mut *tx)
        .await?;
        order.retain(|x| *x != id);
        let at = position.min(order.len());
        order.insert(at, id);
        write_positions(&mut tx, &order).await?;
        tx.commit().await
    }

    /// Count a firing and remember when it happened.
    pub async fn record_firing(pool: &SqlitePool, id: Uuid, rest: bool) -> Result<(), sqlx::Error> {
        sqlx::query(
            "UPDATE task_looptags
             SET firings = firings + 1,
                 rested = (rested OR $2),
                 last_fired_at = datetime('now', 'subsec')
             WHERE id = $1",
        )
        .bind(id)
        .bind(rest)
        .execute(pool)
        .await?;
        Ok(())
    }

    /// Remember when a timer last came due, whether or not it fired, so a
    /// closed gate isn't rerun on every tick.
    pub async fn touch_timer(pool: &SqlitePool, id: Uuid) -> Result<(), sqlx::Error> {
        sqlx::query(
            "UPDATE task_looptags SET last_fired_at = datetime('now', 'subsec') WHERE id = $1",
        )
        .bind(id)
        .execute(pool)
        .await?;
        Ok(())
    }

    /// The operator sent the main agent a message: "once per operator message"
    /// hooks may fire again.
    pub async fn wake_all(pool: &SqlitePool, task_id: Uuid) -> Result<(), sqlx::Error> {
        sqlx::query("UPDATE task_looptags SET rested = FALSE WHERE task_id = $1")
            .bind(task_id)
            .execute(pool)
            .await?;
        Ok(())
    }
}

async fn write_positions(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    order: &[Uuid],
) -> Result<(), sqlx::Error> {
    for (i, id) in order.iter().enumerate() {
        sqlx::query("UPDATE task_looptags SET position = $1 WHERE id = $2")
            .bind(i as i64)
            .bind(id)
            .execute(&mut **tx)
            .await?;
    }
    Ok(())
}

/// What a looptag event records.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(rename_all = "snake_case")]
pub enum LooptagEventKind {
    Attached,
    Detached,
    Moved,
    /// A hook fired (it may have started a looptag agent, queued text for the
    /// main agent, or only run tool calls).
    Fired,
    /// A hook came due but didn't fire: its gate passed, or its previous agent
    /// was still running.
    Skipped,
    /// A hook couldn't run: its model alias is unmapped or broken. It runs
    /// once the operator maps the alias.
    Paused,
    /// A hook couldn't run for another reason (bad definition, failed start).
    Failed,
    /// A looptag agent sent the main agent a message.
    Told,
    /// A looptag agent stopped the main agent.
    Stopped,
    /// Waiting messages were delivered to the main agent as one follow-up.
    Delivered,
    /// A looptag reached its firing cap and was detached.
    CapReached,
}

impl LooptagEventKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Attached => "attached",
            Self::Detached => "detached",
            Self::Moved => "moved",
            Self::Fired => "fired",
            Self::Skipped => "skipped",
            Self::Paused => "paused",
            Self::Failed => "failed",
            Self::Told => "told",
            Self::Stopped => "stopped",
            Self::Delivered => "delivered",
            Self::CapReached => "cap_reached",
        }
    }

    fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "attached" => Self::Attached,
            "detached" => Self::Detached,
            "moved" => Self::Moved,
            "fired" => Self::Fired,
            "skipped" => Self::Skipped,
            "paused" => Self::Paused,
            "failed" => Self::Failed,
            "told" => Self::Told,
            "stopped" => Self::Stopped,
            "delivered" => Self::Delivered,
            "cap_reached" => Self::CapReached,
            _ => return None,
        })
    }
}

/// One entry in a card's looptag record.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct LooptagEvent {
    pub id: Uuid,
    pub task_id: Uuid,
    pub kind: LooptagEventKind,
    pub looptag_name: Option<String>,
    /// The session that caused it; `None` for the operator or LR itself.
    pub actor_session_id: Option<Uuid>,
    /// The looptag agent session a firing started.
    pub session_id: Option<Uuid>,
    #[ts(type = "Record<string, unknown>")]
    pub detail: Value,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, FromRow)]
struct LooptagEventRow {
    id: Uuid,
    task_id: Uuid,
    kind: String,
    looptag_name: Option<String>,
    actor_session_id: Option<Uuid>,
    session_id: Option<Uuid>,
    detail: String,
    created_at: DateTime<Utc>,
}

impl TryFrom<LooptagEventRow> for LooptagEvent {
    type Error = sqlx::Error;

    fn try_from(row: LooptagEventRow) -> Result<Self, Self::Error> {
        Ok(Self {
            id: row.id,
            task_id: row.task_id,
            kind: LooptagEventKind::parse(&row.kind).ok_or_else(|| {
                sqlx::Error::Decode(format!("unknown looptag event kind {}", row.kind).into())
            })?,
            looptag_name: row.looptag_name,
            actor_session_id: row.actor_session_id,
            session_id: row.session_id,
            detail: serde_json::from_str(&row.detail).unwrap_or(Value::Null),
            created_at: row.created_at,
        })
    }
}

/// The fields of a new event.
#[derive(Debug, Clone)]
pub struct NewLooptagEvent<'a> {
    pub task_id: Uuid,
    pub kind: LooptagEventKind,
    pub looptag_name: Option<&'a str>,
    pub actor_session_id: Option<Uuid>,
    pub session_id: Option<Uuid>,
    pub detail: Value,
}

impl LooptagEvent {
    pub async fn record(
        pool: &SqlitePool,
        event: NewLooptagEvent<'_>,
    ) -> Result<Uuid, sqlx::Error> {
        let id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO looptag_events (id, task_id, kind, looptag_name, actor_session_id, session_id, detail)
             VALUES ($1, $2, $3, $4, $5, $6, $7)",
        )
        .bind(id)
        .bind(event.task_id)
        .bind(event.kind.as_str())
        .bind(event.looptag_name)
        .bind(event.actor_session_id)
        .bind(event.session_id)
        .bind(event.detail.to_string())
        .execute(pool)
        .await?;
        Ok(id)
    }

    /// The card's record, oldest first, at most the last `limit` entries.
    pub async fn find_by_task(
        pool: &SqlitePool,
        task_id: Uuid,
        limit: i64,
    ) -> Result<Vec<Self>, sqlx::Error> {
        let rows = sqlx::query_as::<_, LooptagEventRow>(
            "SELECT * FROM (
                 SELECT id, task_id, kind, looptag_name, actor_session_id, session_id, detail, created_at
                 FROM looptag_events WHERE task_id = $1
                 ORDER BY created_at DESC LIMIT $2
             ) ORDER BY created_at ASC",
        )
        .bind(task_id)
        .bind(limit)
        .fetch_all(pool)
        .await?;
        rows.into_iter().map(TryInto::try_into).collect()
    }

    /// Paused firings that haven't been resumed, oldest first, across cards.
    pub async fn find_paused(pool: &SqlitePool) -> Result<Vec<Self>, sqlx::Error> {
        let rows = sqlx::query_as::<_, LooptagEventRow>(
            "SELECT id, task_id, kind, looptag_name, actor_session_id, session_id, detail, created_at
             FROM looptag_events
             WHERE kind = 'paused' AND json_extract(detail, '$.resumed') IS NULL
             ORDER BY created_at ASC",
        )
        .fetch_all(pool)
        .await?;
        rows.into_iter().map(TryInto::try_into).collect()
    }

    /// Mark a paused firing as dealt with, so it is resumed only once.
    pub async fn mark_resumed(pool: &SqlitePool, id: Uuid) -> Result<(), sqlx::Error> {
        sqlx::query(
            "UPDATE looptag_events SET detail = json_set(detail, '$.resumed', datetime('now')) WHERE id = $1",
        )
        .bind(id)
        .execute(pool)
        .await?;
        Ok(())
    }
}

/// A message waiting for a card's main agent.
#[derive(Debug, Clone, FromRow, Serialize, Deserialize, TS)]
pub struct LooptagMessage {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub looptag_name: String,
    pub from_session_id: Option<Uuid>,
    pub message: String,
    pub delivered_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

impl LooptagMessage {
    pub async fn create(
        pool: &SqlitePool,
        workspace_id: Uuid,
        looptag_name: &str,
        from_session_id: Option<Uuid>,
        message: &str,
    ) -> Result<Uuid, sqlx::Error> {
        let id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO looptag_messages (id, workspace_id, looptag_name, from_session_id, message)
             VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(id)
        .bind(workspace_id)
        .bind(looptag_name)
        .bind(from_session_id)
        .bind(message)
        .execute(pool)
        .await?;
        Ok(id)
    }

    /// Undelivered messages for the workspace's main agent, oldest first.
    pub async fn find_pending(
        pool: &SqlitePool,
        workspace_id: Uuid,
    ) -> Result<Vec<Self>, sqlx::Error> {
        sqlx::query_as::<_, Self>(
            "SELECT id, workspace_id, looptag_name, from_session_id, message, delivered_at, created_at
             FROM looptag_messages
             WHERE workspace_id = $1 AND delivered_at IS NULL
             ORDER BY created_at ASC",
        )
        .bind(workspace_id)
        .fetch_all(pool)
        .await
    }

    pub async fn mark_delivered(pool: &SqlitePool, ids: &[Uuid]) -> Result<(), sqlx::Error> {
        for id in ids {
            sqlx::query(
                "UPDATE looptag_messages SET delivered_at = datetime('now', 'subsec') WHERE id = $1",
            )
            .bind(id)
            .execute(pool)
            .await?;
        }
        Ok(())
    }
}

/// One turn of a session's conversation: what it was asked and how it ended.
#[derive(Debug, Clone, FromRow, Serialize)]
pub struct SessionTurn {
    pub execution_process_id: Uuid,
    pub status: String,
    pub prompt: Option<String>,
    /// The agent's final message.
    pub summary: Option<String>,
    pub created_at: DateTime<Utc>,
}

impl SessionTurn {
    /// The last `tail` coding-agent turns of a session, oldest first.
    pub async fn find_tail(
        pool: &SqlitePool,
        session_id: Uuid,
        tail: i64,
    ) -> Result<Vec<Self>, sqlx::Error> {
        sqlx::query_as::<_, Self>(
            "SELECT * FROM (
                 SELECT ep.id AS execution_process_id, ep.status AS status,
                        cat.prompt AS prompt, cat.summary AS summary, ep.created_at AS created_at
                 FROM execution_processes ep
                 JOIN coding_agent_turns cat ON cat.execution_process_id = ep.id
                 WHERE ep.session_id = $1 AND ep.run_reason = 'codingagent' AND ep.dropped = FALSE
                 ORDER BY ep.created_at DESC LIMIT $2
             ) ORDER BY created_at ASC",
        )
        .bind(session_id)
        .bind(tail)
        .fetch_all(pool)
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::migrated_pool;

    async fn task(pool: &SqlitePool) -> Uuid {
        let project = Uuid::new_v4();
        sqlx::query("INSERT INTO projects (id, name) VALUES ($1, 'p')")
            .bind(project)
            .execute(pool)
            .await
            .unwrap();
        let task = Uuid::new_v4();
        sqlx::query("INSERT INTO tasks (id, project_id, title) VALUES ($1, $2, 't')")
            .bind(task)
            .bind(project)
            .execute(pool)
            .await
            .unwrap();
        task
    }

    fn names(rows: &[TaskLooptag]) -> Vec<&str> {
        rows.iter().map(|r| r.name.as_str()).collect()
    }

    #[tokio::test]
    async fn attach_detach_and_move_keep_a_dense_card_order() {
        let pool = migrated_pool().await;
        let task = task(&pool).await;

        TaskLooptag::attach(&pool, task, "a", None, None)
            .await
            .unwrap();
        TaskLooptag::attach(&pool, task, "b", None, None)
            .await
            .unwrap();
        TaskLooptag::attach(&pool, task, "c", Some(0), None)
            .await
            .unwrap();
        let rows = TaskLooptag::find_by_task(&pool, task).await.unwrap();
        assert_eq!(names(&rows), ["c", "a", "b"]);
        assert_eq!(
            rows.iter().map(|r| r.position).collect::<Vec<_>>(),
            [0, 1, 2]
        );

        // Attaching a second time is refused, not duplicated.
        assert!(
            TaskLooptag::attach(&pool, task, "a", None, None)
                .await
                .unwrap()
                .is_none()
        );

        let b = rows.iter().find(|r| r.name == "b").unwrap().id;
        TaskLooptag::move_to(&pool, b, 0).await.unwrap();
        let rows = TaskLooptag::find_by_task(&pool, task).await.unwrap();
        assert_eq!(names(&rows), ["b", "c", "a"]);

        // Past the end clamps to the end.
        TaskLooptag::move_to(&pool, b, 99).await.unwrap();
        let rows = TaskLooptag::find_by_task(&pool, task).await.unwrap();
        assert_eq!(names(&rows), ["c", "a", "b"]);

        let c = rows[0].id;
        assert!(TaskLooptag::detach(&pool, c).await.unwrap());
        let rows = TaskLooptag::find_by_task(&pool, task).await.unwrap();
        assert_eq!(names(&rows), ["a", "b"]);
        assert_eq!(rows.iter().map(|r| r.position).collect::<Vec<_>>(), [0, 1]);
    }

    #[tokio::test]
    async fn firings_count_and_rest_until_the_operator_speaks() {
        let pool = migrated_pool().await;
        let task = task(&pool).await;
        let row = TaskLooptag::attach(&pool, task, "a", None, None)
            .await
            .unwrap()
            .unwrap();
        TaskLooptag::record_firing(&pool, row.id, true)
            .await
            .unwrap();
        let row = TaskLooptag::find_by_id(&pool, row.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(row.firings, 1);
        assert!(row.rested);
        assert!(row.last_fired_at.is_some());

        TaskLooptag::wake_all(&pool, task).await.unwrap();
        let row = TaskLooptag::find_by_id(&pool, row.id)
            .await
            .unwrap()
            .unwrap();
        assert!(!row.rested);
        assert_eq!(row.firings, 1);
    }

    #[tokio::test]
    async fn paused_events_are_found_until_resumed() {
        let pool = migrated_pool().await;
        let task = task(&pool).await;
        let id = LooptagEvent::record(
            &pool,
            NewLooptagEvent {
                task_id: task,
                kind: LooptagEventKind::Paused,
                looptag_name: Some("review"),
                actor_session_id: None,
                session_id: None,
                detail: serde_json::json!({"alias": "strong"}),
            },
        )
        .await
        .unwrap();
        let paused = LooptagEvent::find_paused(&pool).await.unwrap();
        assert_eq!(paused.len(), 1);
        assert_eq!(paused[0].detail["alias"], "strong");

        LooptagEvent::mark_resumed(&pool, id).await.unwrap();
        assert!(LooptagEvent::find_paused(&pool).await.unwrap().is_empty());
        let all = LooptagEvent::find_by_task(&pool, task, 10).await.unwrap();
        assert_eq!(all[0].kind, LooptagEventKind::Paused);
    }
}
