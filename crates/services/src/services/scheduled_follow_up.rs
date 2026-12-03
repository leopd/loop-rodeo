use std::time::Duration;

use chrono::Utc;
use db::{
    DBService,
    models::{
        execution_process::ExecutionProcess,
        scheduled_follow_up::ScheduledFollowUp,
        scratch::{Scratch, ScratchType},
        session::Session,
        workspace::Workspace,
    },
};
use thiserror::Error;
use tokio::time::interval;
use tracing::{debug, error, info, warn};

use crate::services::container::{ContainerError, ContainerService};

#[derive(Debug, Error)]
enum SendError {
    #[error(transparent)]
    Database(#[from] sqlx::Error),
    #[error(transparent)]
    Container(#[from] ContainerError),
    #[error("Workspace not found")]
    WorkspaceNotFound,
}

/// Sends follow-up messages that were scheduled for a future time.
///
/// Schedules live in the database, so they survive restarts and fire without
/// any browser open. A schedule that came due while the server was down is sent
/// on the first tick after startup.
pub struct ScheduledFollowUpService<C: ContainerService> {
    db: DBService,
    container: C,
    poll_interval: Duration,
}

impl<C: ContainerService + Send + Sync + 'static> ScheduledFollowUpService<C> {
    pub fn spawn(db: DBService, container: C) -> tokio::task::JoinHandle<()> {
        let service = Self {
            db,
            container,
            poll_interval: Duration::from_secs(10),
        };
        tokio::spawn(async move {
            service.start().await;
        })
    }

    async fn start(&self) {
        info!(
            "Starting scheduled follow-up service with interval {:?}",
            self.poll_interval
        );
        let mut interval = interval(self.poll_interval);
        loop {
            interval.tick().await;
            if let Err(e) = self.send_due().await {
                error!("Error sending scheduled follow-ups: {}", e);
            }
        }
    }

    async fn send_due(&self) -> Result<(), sqlx::Error> {
        for scheduled in ScheduledFollowUp::find_due(&self.db.pool, Utc::now()).await? {
            let session_id = scheduled.session_id;
            match self.send(&scheduled).await {
                Ok(true) => {
                    info!("Sent scheduled follow-up for session {}", session_id);
                    self.finish(session_id, None).await;
                }
                Ok(false) => {
                    debug!(
                        "Session {} is busy; will retry scheduled follow-up",
                        session_id
                    );
                }
                Err(e) => {
                    warn!(
                        "Scheduled follow-up for session {} failed: {}",
                        session_id, e
                    );
                    self.finish(session_id, Some(e.to_string())).await;
                }
            }
        }
        Ok(())
    }

    /// Returns `Ok(false)` if the send should be retried on a later tick
    /// because the workspace is busy.
    async fn send(&self, scheduled: &ScheduledFollowUp) -> Result<bool, SendError> {
        let pool = &self.db.pool;

        let Some(session) = Session::find_by_id(pool, scheduled.session_id).await? else {
            // Session is gone; nothing to send to. Treat as done so the row is cleared.
            return Ok(true);
        };
        let workspace = Workspace::find_by_id(pool, session.workspace_id)
            .await?
            .ok_or(SendError::WorkspaceNotFound)?;

        // Don't start a second agent on top of a running one; wait for it to stop.
        if ExecutionProcess::has_running_non_dev_server_processes_for_workspace(pool, workspace.id)
            .await?
        {
            return Ok(false);
        }

        self.container.ensure_container_exists(&workspace).await?;
        self.container
            .start_follow_up(
                &workspace,
                &session,
                scheduled.prompt.clone(),
                &scheduled.executor_profile_id,
                false,
            )
            .await?;

        // The draft the user typed before scheduling is now sent.
        if let Err(e) = Scratch::delete(pool, session.id, &ScratchType::DraftFollowUp).await {
            debug!(
                "Failed to delete draft follow-up scratch for session {}: {}",
                session.id, e
            );
        }
        Ok(true)
    }

    /// Clear a schedule that was sent, or record why it could not be.
    async fn finish(&self, session_id: uuid::Uuid, error: Option<String>) {
        let pool = &self.db.pool;
        let result = match error {
            None => ScheduledFollowUp::delete(pool, session_id)
                .await
                .map(|_| ()),
            Some(e) => ScheduledFollowUp::set_error(pool, session_id, &e).await,
        };
        if let Err(e) = result {
            error!(
                "Failed to update scheduled follow-up for session {}: {}",
                session_id, e
            );
        }
        if let Err(e) = ScheduledFollowUp::notify_task(pool, session_id).await {
            debug!("Failed to notify task of schedule change: {}", e);
        }
    }
}
