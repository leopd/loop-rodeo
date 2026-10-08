pub mod executor_approvals;

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration as StdDuration,
};

use dashmap::DashMap;
use db::models::{
    execution_process::ExecutionProcess,
    task::{Task, TaskStatus},
};
use executors::{
    approvals::ToolCallMetadata,
    logs::{
        ActionType, NormalizedEntry, NormalizedEntryType, ToolStatus,
        utils::{
            EntryIndexProvider,
            patch::{ConversationPatch, extract_normalized_entry_from_patch},
        },
    },
};
use futures::future::{BoxFuture, FutureExt, Shared};
use sqlx::{Error as SqlxError, SqlitePool};
use thiserror::Error;
use tokio::sync::{RwLock, oneshot};
use utils::{
    approvals::{ApprovalRequest, ApprovalResponse, ApprovalStatus, QuestionSpec},
    log_msg::LogMsg,
    msg_store::MsgStore,
};
use uuid::Uuid;

/// How long to wait for the agent's stdout normalizer to emit the tool-use
/// entry. MCP runs in a separate process and can POST `/questions/ask` before
/// the `started` line has been turned into a `Created` patch.
const QUESTION_ENTRY_WAIT: StdDuration = StdDuration::from_secs(2);
const QUESTION_ENTRY_POLL: StdDuration = StdDuration::from_millis(25);

#[derive(Debug)]
struct PendingApproval {
    entry_index: usize,
    entry: NormalizedEntry,
    execution_process_id: Uuid,
    tool_name: String,
    response_tx: oneshot::Sender<ApprovalStatus>,
}

type ApprovalWaiter = Shared<BoxFuture<'static, ApprovalStatus>>;

#[derive(Debug)]
pub struct ToolContext {
    pub tool_name: String,
    pub execution_process_id: Uuid,
}

#[derive(Clone)]
pub struct Approvals {
    pending: Arc<DashMap<String, PendingApproval>>,
    completed: Arc<DashMap<String, ApprovalStatus>>,
    msg_stores: Arc<RwLock<HashMap<Uuid, Arc<MsgStore>>>>,
}

#[derive(Debug, Error)]
pub enum ApprovalError {
    #[error("approval request not found")]
    NotFound,
    #[error("approval request already completed")]
    AlreadyCompleted,
    #[error("no executor session found for session_id: {0}")]
    NoExecutorSession(String),
    #[error("corresponding tool use entry not found for approval request")]
    NoToolUseEntry,
    #[error(transparent)]
    Custom(#[from] anyhow::Error),
    #[error(transparent)]
    Sqlx(#[from] SqlxError),
}

impl Approvals {
    pub fn new(msg_stores: Arc<RwLock<HashMap<Uuid, Arc<MsgStore>>>>) -> Self {
        Self {
            pending: Arc::new(DashMap::new()),
            completed: Arc::new(DashMap::new()),
            msg_stores,
        }
    }

    pub async fn create_with_waiter(
        &self,
        request: ApprovalRequest,
    ) -> Result<(ApprovalRequest, ApprovalWaiter), ApprovalError> {
        let (tx, rx) = oneshot::channel();
        let waiter: ApprovalWaiter = rx
            .map(|result| result.unwrap_or(ApprovalStatus::TimedOut))
            .boxed()
            .shared();
        let req_id = request.id.clone();

        if let Some(store) = self.msg_store_by_id(&request.execution_process_id).await {
            // Find the matching tool use entry by name and input
            let matching_tool = find_matching_tool_use(store.clone(), &request.tool_call_id);

            if let Some((idx, matching_tool)) = matching_tool {
                let approval_entry = matching_tool
                    .with_tool_status(ToolStatus::PendingApproval {
                        approval_id: req_id.clone(),
                        requested_at: request.created_at,
                        timeout_at: request.timeout_at,
                    })
                    .ok_or(ApprovalError::NoToolUseEntry)?;
                store.push_patch(ConversationPatch::replace(idx, approval_entry));

                self.pending.insert(
                    req_id.clone(),
                    PendingApproval {
                        entry_index: idx,
                        entry: matching_tool,
                        execution_process_id: request.execution_process_id,
                        tool_name: request.tool_name.clone(),
                        response_tx: tx,
                    },
                );
                tracing::debug!(
                    "Created approval {} for tool '{}' at entry index {}",
                    req_id,
                    request.tool_name,
                    idx
                );
            } else {
                tracing::warn!(
                    "No matching tool use entry found for approval request: tool='{}', execution_process_id={}",
                    request.tool_name,
                    request.execution_process_id
                );
            }
        } else {
            tracing::warn!(
                "No msg_store found for execution_process_id: {}",
                request.execution_process_id
            );
        }

        self.spawn_timeout_watcher(req_id.clone(), request.timeout_at, waiter.clone());
        Ok((request, waiter))
    }

    /// Create a pending question raised by an agent through the MCP tool, and
    /// return a waiter for the answer.
    ///
    /// Waits briefly for the conversation entry (stdout normalize can lag the
    /// MCP HTTP call). Always rewrites the entry to `ActionType::UserQuestion`
    /// so the UI gets a real question card — Cursor normalizes MCP tools as a
    /// generic `Tool` action that would otherwise render as a blank approval.
    /// If no entry appears in time, synthesizes one rather than failing the
    /// agent's blocked tool call.
    pub async fn create_question_with_waiter(
        &self,
        pool: &SqlitePool,
        request: ApprovalRequest,
        tool_suffix: &str,
    ) -> Result<(ApprovalRequest, ApprovalWaiter), ApprovalError> {
        // Surface the question on the board the same way executor-native
        // approvals do: an unanswered question needs the user's attention, so
        // flip the task InProgress -> InReview. `respond` flips it back when the
        // answer arrives. Without this, MCP-path questions (Cursor, Codex, …)
        // leave the card sitting in InProgress with no signal.
        ensure_task_in_review(pool, request.execution_process_id).await;

        self.create_question_with_waiter_timeout(request, tool_suffix, QUESTION_ENTRY_WAIT)
            .await
    }

    async fn create_question_with_waiter_timeout(
        &self,
        request: ApprovalRequest,
        tool_suffix: &str,
        wait: StdDuration,
    ) -> Result<(ApprovalRequest, ApprovalWaiter), ApprovalError> {
        let store = self
            .msg_store_by_id(&request.execution_process_id)
            .await
            .ok_or(ApprovalError::NoExecutorSession(
                request.execution_process_id.to_string(),
            ))?;

        let questions = questions_from_tool_input(&request.tool_input)?;
        let matched =
            wait_for_question_entry(store.clone(), &request.tool_call_id, tool_suffix, wait).await;

        let (tx, rx) = oneshot::channel();
        let waiter: ApprovalWaiter = rx
            .map(|result| result.unwrap_or(ApprovalStatus::TimedOut))
            .boxed()
            .shared();
        let req_id = request.id.clone();

        let tool_name = matched
            .as_ref()
            .and_then(|(_, entry)| match &entry.entry_type {
                NormalizedEntryType::ToolUse { tool_name, .. } => Some(tool_name.clone()),
                _ => None,
            })
            .unwrap_or_else(|| tool_suffix.to_string());

        let content = questions
            .first()
            .map(|q| q.header.clone())
            .unwrap_or_else(|| "Question".to_string());

        let approval_entry = NormalizedEntry {
            timestamp: None,
            entry_type: NormalizedEntryType::ToolUse {
                tool_name,
                action_type: ActionType::UserQuestion {
                    questions: questions.clone(),
                },
                status: ToolStatus::PendingApproval {
                    approval_id: req_id.clone(),
                    requested_at: request.created_at,
                    timeout_at: request.timeout_at,
                },
            },
            content,
            metadata: None,
        };

        let idx = if let Some((idx, _)) = matched {
            store.push_patch(ConversationPatch::replace(idx, approval_entry.clone()));
            idx
        } else {
            let created_names = created_tool_use_names(&store);
            tracing::error!(
                execution_process_id = %request.execution_process_id,
                tool_suffix,
                ?created_names,
                "question tool-use entry not found after wait; synthesizing conversation entry"
            );
            let idx = EntryIndexProvider::start_from(&store).next();
            store.push_patch(ConversationPatch::add_normalized_entry(
                idx,
                approval_entry.clone(),
            ));
            idx
        };

        self.pending.insert(
            req_id.clone(),
            PendingApproval {
                entry_index: idx,
                entry: approval_entry,
                execution_process_id: request.execution_process_id,
                tool_name: request.tool_name.clone(),
                response_tx: tx,
            },
        );

        // Questions must not auto-timeout — the user may answer hours or days
        // later. Tool-approval requests still use spawn_timeout_watcher.
        Ok((request, waiter))
    }

    #[tracing::instrument(skip(self, id, req))]
    pub async fn respond(
        &self,
        pool: &SqlitePool,
        id: &str,
        req: ApprovalResponse,
    ) -> Result<(ApprovalStatus, ToolContext), ApprovalError> {
        if let Some((_, p)) = self.pending.remove(id) {
            self.completed.insert(id.to_string(), req.status.clone());
            let _ = p.response_tx.send(req.status.clone());

            if let Some(store) = self.msg_store_by_id(&p.execution_process_id).await {
                let status = ToolStatus::from_approval_status(&req.status).ok_or(
                    ApprovalError::Custom(anyhow::anyhow!("Invalid approval status")),
                )?;
                let updated_entry = p
                    .entry
                    .with_tool_status(status)
                    .ok_or(ApprovalError::NoToolUseEntry)?;

                store.push_patch(ConversationPatch::replace(p.entry_index, updated_entry));
            } else {
                tracing::warn!(
                    "No msg_store found for execution_process_id: {}",
                    p.execution_process_id
                );
            }

            let tool_ctx = ToolContext {
                tool_name: p.tool_name,
                execution_process_id: p.execution_process_id,
            };

            // If resolved (approved, denied, or a question answered), and the task is
            // still InReview, move it back to InProgress
            if matches!(
                req.status,
                ApprovalStatus::Approved
                    | ApprovalStatus::Denied { .. }
                    | ApprovalStatus::Answered { .. }
            ) && let Ok(ctx) =
                ExecutionProcess::load_context(pool, tool_ctx.execution_process_id).await
                && ctx.task.status == TaskStatus::InReview
                && let Err(e) = Task::update_status(pool, ctx.task.id, TaskStatus::InProgress).await
            {
                tracing::warn!(
                    "Failed to update task status to InProgress after approval response: {}",
                    e
                );
            }

            Ok((req.status, tool_ctx))
        } else if self.completed.contains_key(id) {
            Err(ApprovalError::AlreadyCompleted)
        } else {
            Err(ApprovalError::NotFound)
        }
    }

    #[tracing::instrument(skip(self, id, timeout_at, waiter))]
    fn spawn_timeout_watcher(
        &self,
        id: String,
        timeout_at: chrono::DateTime<chrono::Utc>,
        waiter: ApprovalWaiter,
    ) {
        let pending = self.pending.clone();
        let completed = self.completed.clone();
        let msg_stores = self.msg_stores.clone();

        let now = chrono::Utc::now();
        let to_wait = (timeout_at - now)
            .to_std()
            .unwrap_or_else(|_| StdDuration::from_secs(0));
        let deadline = tokio::time::Instant::now() + to_wait;

        tokio::spawn(async move {
            let status = tokio::select! {
                biased;

                resolved = waiter.clone() => resolved,
                _ = tokio::time::sleep_until(deadline) => ApprovalStatus::TimedOut,
            };

            let is_timeout = matches!(&status, ApprovalStatus::TimedOut);
            completed.insert(id.clone(), status.clone());

            if is_timeout && let Some((_, pending_approval)) = pending.remove(&id) {
                if pending_approval.response_tx.send(status.clone()).is_err() {
                    tracing::debug!("approval '{}' timeout notification receiver dropped", id);
                }

                let store = {
                    let map = msg_stores.read().await;
                    map.get(&pending_approval.execution_process_id).cloned()
                };

                if let Some(store) = store {
                    if let Some(updated_entry) = pending_approval
                        .entry
                        .with_tool_status(ToolStatus::TimedOut)
                    {
                        store.push_patch(ConversationPatch::replace(
                            pending_approval.entry_index,
                            updated_entry,
                        ));
                    } else {
                        tracing::warn!(
                            "Timed out approval '{}' but couldn't update tool status (no tool-use entry).",
                            id
                        );
                    }
                } else {
                    tracing::warn!(
                        "No msg_store found for execution_process_id: {}",
                        pending_approval.execution_process_id
                    );
                }
            }
        });
    }

    async fn msg_store_by_id(&self, execution_process_id: &Uuid) -> Option<Arc<MsgStore>> {
        let map = self.msg_stores.read().await;
        map.get(execution_process_id).cloned()
    }

    pub(crate) async fn cancel(&self, id: &str) {
        if let Some((_, pending_approval)) = self.pending.remove(id) {
            self.completed.insert(
                id.to_string(),
                ApprovalStatus::Denied {
                    reason: Some("Cancelled".to_string()),
                },
            );

            if let Some(store) = self
                .msg_store_by_id(&pending_approval.execution_process_id)
                .await
                && let Some(entry) = pending_approval.entry.with_tool_status(ToolStatus::Denied {
                    reason: Some("Cancelled".to_string()),
                })
            {
                store.push_patch(ConversationPatch::replace(
                    pending_approval.entry_index,
                    entry,
                ));
            }

            tracing::debug!("Cancelled approval '{}'", id);
        }
    }

    /// Check which execution processes have pending approvals.
    /// Returns a set of execution_process_ids that have at least one pending approval.
    pub fn get_pending_execution_process_ids(
        &self,
        execution_process_ids: &[Uuid],
    ) -> HashSet<Uuid> {
        let id_set: HashSet<_> = execution_process_ids.iter().collect();
        self.pending
            .iter()
            .filter_map(|entry| {
                let ep_id = entry.value().execution_process_id;
                if id_set.contains(&ep_id) {
                    Some(ep_id)
                } else {
                    None
                }
            })
            .collect()
    }
}

pub(crate) async fn ensure_task_in_review(pool: &SqlitePool, execution_process_id: Uuid) {
    if let Ok(ctx) = ExecutionProcess::load_context(pool, execution_process_id).await
        && ctx.task.status == TaskStatus::InProgress
        && let Err(e) = Task::update_status(pool, ctx.task.id, TaskStatus::InReview).await
    {
        tracing::warn!(
            "Failed to update task status to InReview for approval request: {}",
            e
        );
    }
}

/// Find a matching tool use entry that hasn't been assigned to an approval yet
/// Matches by tool call id from tool metadata
fn find_matching_tool_use(
    store: Arc<MsgStore>,
    tool_call_id: &str,
) -> Option<(usize, NormalizedEntry)> {
    let history = store.get_history();

    // Single loop through history
    for msg in history.iter().rev() {
        if let LogMsg::JsonPatch(patch) = msg
            && let Some((idx, entry)) = extract_normalized_entry_from_patch(patch)
            && let NormalizedEntryType::ToolUse { status, .. } = &entry.entry_type
        {
            // Only match tools that are in Created state
            if !matches!(status, ToolStatus::Created) {
                continue;
            }

            // Match by tool call id from metadata
            if let Some(metadata) = &entry.metadata
                && let Ok(ToolCallMetadata {
                    tool_call_id: entry_call_id,
                    ..
                }) = serde_json::from_value::<ToolCallMetadata>(metadata.clone())
                && entry_call_id == tool_call_id
            {
                tracing::debug!(
                    "Matched tool use entry at index {idx} for tool call id '{tool_call_id}'"
                );
                return Some((idx, entry));
            }
        }
    }

    None
}

/// Find the pending tool-use entry for a question that arrived over MCP.
///
/// Unlike [`find_matching_tool_use`], there is no tool call id to match on: an
/// MCP tool runs in a separate process and is never told the client's id for the
/// call. So the newest unclaimed tool use whose name looks like the question tool
/// is used instead. Agents issue one tool call at a time and the entry is
/// usually normalized before the tool's own request arrives, so "newest
/// unclaimed" is the call being made — but see [`wait_for_question_tool_use`].
pub(crate) fn find_question_tool_use(
    store: Arc<MsgStore>,
    tool_suffix: &str,
) -> Option<(usize, NormalizedEntry)> {
    for msg in store.get_history().iter().rev() {
        if let LogMsg::JsonPatch(patch) = msg
            && let Some((idx, entry)) = extract_normalized_entry_from_patch(patch)
            && let NormalizedEntryType::ToolUse {
                status, tool_name, ..
            } = &entry.entry_type
        {
            if !matches!(status, ToolStatus::Created) {
                continue;
            }
            // MCP tool names are namespaced by client and server, e.g.
            // `mcp__vibe_kanban__ask_user_question`, and the separator differs
            // between agents - so match on the suffix rather than the full name.
            if tool_name
                .rsplit(['_', '.', '/', ':'])
                .next()
                .is_some_and(|last| !last.is_empty())
                && tool_name.ends_with(tool_suffix)
            {
                tracing::debug!("Matched MCP question tool use '{tool_name}' at index {idx}");
                return Some((idx, entry));
            }
        }
    }
    None
}

async fn wait_for_question_entry(
    store: Arc<MsgStore>,
    tool_call_id: &str,
    tool_suffix: &str,
    wait: StdDuration,
) -> Option<(usize, NormalizedEntry)> {
    let deadline = tokio::time::Instant::now() + wait;
    loop {
        if !tool_call_id.is_empty()
            && let Some(found) = find_matching_tool_use(store.clone(), tool_call_id)
        {
            return Some(found);
        }
        if let Some(found) = find_question_tool_use(store.clone(), tool_suffix) {
            return Some(found);
        }
        if wait.is_zero() || tokio::time::Instant::now() >= deadline {
            return None;
        }
        tokio::time::sleep(QUESTION_ENTRY_POLL).await;
    }
}

fn questions_from_tool_input(
    tool_input: &serde_json::Value,
) -> Result<Vec<QuestionSpec>, ApprovalError> {
    let questions = tool_input.get("questions").ok_or_else(|| {
        ApprovalError::Custom(anyhow::anyhow!(
            "question tool_input missing `questions` field"
        ))
    })?;
    serde_json::from_value(questions.clone())
        .map_err(|e| ApprovalError::Custom(anyhow::anyhow!("invalid question tool_input: {e}")))
}

fn created_tool_use_names(store: &MsgStore) -> Vec<String> {
    let mut names = Vec::new();
    for msg in store.get_history().iter() {
        if let LogMsg::JsonPatch(patch) = msg
            && let Some((_, entry)) = extract_normalized_entry_from_patch(patch)
            && let NormalizedEntryType::ToolUse {
                status: ToolStatus::Created,
                tool_name,
                ..
            } = &entry.entry_type
        {
            names.push(tool_name.clone());
        }
    }
    names
}

#[cfg(test)]
mod tests {
    use std::{collections::HashMap, sync::Arc};

    use db::models::{
        execution_process::{CreateExecutionProcess, ExecutionProcessRunReason},
        project::{CreateProject, Project},
        session::{CreateSession, Session},
        task::CreateTask,
        workspace::{CreateWorkspace, Workspace},
    };
    use executors::{
        actions::{
            ExecutorAction, ExecutorActionType,
            script::{ScriptContext, ScriptRequest, ScriptRequestLanguage},
        },
        logs::{ActionType, NormalizedEntry, NormalizedEntryType, ToolStatus},
    };
    use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
    use utils::{
        approvals::{CreateApprovalRequest, QuestionAnswer, QuestionOption},
        msg_store::MsgStore,
    };

    use super::*;

    /// Fresh in-memory DB with the real schema applied.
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

    /// Seed a project/task/workspace/session plus a running coding-agent process,
    /// with the task already `InProgress` (as it is once an attempt is running).
    /// Returns `(task_id, execution_process_id)`.
    async fn seed_in_progress_task(pool: &SqlitePool) -> (Uuid, Uuid) {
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

        let task_id = Uuid::new_v4();
        Task::create(
            pool,
            &CreateTask::from_title_description(project_id, "t".to_string(), None),
            task_id,
        )
        .await
        .unwrap();
        Task::update_status(pool, task_id, TaskStatus::InProgress)
            .await
            .unwrap();

        let workspace_id = Uuid::new_v4();
        Workspace::create(
            pool,
            &CreateWorkspace {
                branch: "main".to_string(),
                agent_working_dir: None,
            },
            workspace_id,
            task_id,
        )
        .await
        .unwrap();

        let session = Session::create(
            pool,
            &CreateSession { executor: None },
            Uuid::new_v4(),
            workspace_id,
        )
        .await
        .unwrap();

        // The action shape is irrelevant to the status logic; load_context only
        // needs the row to exist and join through to the task.
        let action = ExecutorAction::new(
            ExecutorActionType::ScriptRequest(ScriptRequest {
                script: "true".to_string(),
                language: ScriptRequestLanguage::Bash,
                context: ScriptContext::SetupScript,
                working_dir: None,
            }),
            None,
        );
        let process_id = Uuid::new_v4();
        ExecutionProcess::create(
            pool,
            &CreateExecutionProcess {
                session_id: session.id,
                executor_action: action,
                run_reason: ExecutionProcessRunReason::CodingAgent,
            },
            process_id,
            &[],
        )
        .await
        .unwrap();

        (task_id, process_id)
    }

    /// Build the approvals service with a msg_store that already holds a `Created`
    /// question tool-use entry for `process_id`, so the waiter attaches without
    /// having to synthesize. Returns the service and the attached request.
    async fn ask_question_for(pool: &SqlitePool, process_id: Uuid) -> (Approvals, ApprovalRequest) {
        let store = Arc::new(MsgStore::new());
        store.push_patch(ConversationPatch::add_normalized_entry(
            0,
            create_tool_use_entry(
                "mcp__vibe_kanban__ask_user_question",
                "n/a",
                "call-1",
                ToolStatus::Created,
            ),
        ));
        let msg_stores = Arc::new(RwLock::new(HashMap::from([(process_id, store)])));
        let approvals = Approvals::new(msg_stores);

        let request = ApprovalRequest::from_create_question(
            CreateApprovalRequest {
                tool_name: "ask_user_question".to_string(),
                tool_input: sample_question_input(),
                tool_call_id: String::new(),
            },
            process_id,
        );

        let (request, _waiter) = approvals
            .create_question_with_waiter(pool, request, "ask_user_question")
            .await
            .expect("question should attach");
        (approvals, request)
    }

    async fn task_status(pool: &SqlitePool, task_id: Uuid) -> TaskStatus {
        Task::find_by_id(pool, task_id)
            .await
            .unwrap()
            .unwrap()
            .status
    }

    /// Asking a question over the MCP path must surface the task on the board the
    /// same way executor-native approvals do: InProgress -> InReview.
    #[tokio::test]
    async fn mcp_question_moves_task_from_in_progress_to_in_review() {
        let pool = test_pool().await;
        let (task_id, process_id) = seed_in_progress_task(&pool).await;

        let _ = ask_question_for(&pool, process_id).await;

        assert_eq!(task_status(&pool, task_id).await, TaskStatus::InReview);
    }

    /// Answering flips the task back to InProgress, so a resolved question no
    /// longer looks like it needs attention.
    #[tokio::test]
    async fn answering_mcp_question_moves_task_back_to_in_progress() {
        let pool = test_pool().await;
        let (task_id, process_id) = seed_in_progress_task(&pool).await;

        let (approvals, request) = ask_question_for(&pool, process_id).await;
        assert_eq!(task_status(&pool, task_id).await, TaskStatus::InReview);

        approvals
            .respond(
                &pool,
                &request.id,
                ApprovalResponse {
                    execution_process_id: process_id,
                    status: ApprovalStatus::Answered {
                        answers: vec![QuestionAnswer {
                            header: "Rate limiter".to_string(),
                            selected: vec!["Fixed window".to_string()],
                            free_text: None,
                        }],
                    },
                },
            )
            .await
            .expect("respond should succeed");

        assert_eq!(task_status(&pool, task_id).await, TaskStatus::InProgress);
    }

    /// `cancel` deliberately does NOT revert the task status. It is only reached
    /// when a running process is stopped, and the stop flow (local-deployment
    /// container) sets the task to InReview immediately afterwards — reverting
    /// here would fight that and flip a card belonging to a no-longer-running
    /// agent back to "in progress". This pins that decision.
    #[tokio::test]
    async fn cancelling_mcp_question_leaves_task_in_review() {
        let pool = test_pool().await;
        let (task_id, process_id) = seed_in_progress_task(&pool).await;

        let (approvals, request) = ask_question_for(&pool, process_id).await;
        assert_eq!(task_status(&pool, task_id).await, TaskStatus::InReview);

        approvals.cancel(&request.id).await;

        assert_eq!(task_status(&pool, task_id).await, TaskStatus::InReview);
    }

    fn create_tool_use_entry(
        tool_name: &str,
        file_path: &str,
        id: &str,
        status: ToolStatus,
    ) -> NormalizedEntry {
        NormalizedEntry {
            timestamp: None,
            entry_type: NormalizedEntryType::ToolUse {
                tool_name: tool_name.to_string(),
                action_type: ActionType::FileRead {
                    path: file_path.to_string(),
                },
                status,
            },
            content: format!("Reading {file_path}"),
            metadata: Some(
                serde_json::to_value(ToolCallMetadata {
                    tool_call_id: id.to_string(),
                })
                .unwrap(),
            ),
        }
    }

    fn sample_question_input() -> serde_json::Value {
        serde_json::json!({
            "questions": [{
                "header": "Rate limiter",
                "question": "Which approach?",
                "options": [
                    {"label": "Token bucket", "description": "Smooth"},
                    {"label": "Fixed window", "description": "Simple"}
                ],
                "multi_select": false
            }]
        })
    }

    #[tokio::test]
    async fn rewrites_matched_mcp_entry_as_user_question() {
        let process_id = Uuid::new_v4();
        let store = Arc::new(MsgStore::new());
        store.push_patch(ConversationPatch::add_normalized_entry(
            0,
            create_tool_use_entry(
                "mcp:vibe_kanban:ask_user_question",
                "n/a",
                "call-1",
                ToolStatus::Created,
            ),
        ));
        let msg_stores = Arc::new(RwLock::new(HashMap::from([(process_id, store.clone())])));
        let approvals = Approvals::new(msg_stores);

        let request = ApprovalRequest::from_create(
            CreateApprovalRequest {
                tool_name: "ask_user_question".to_string(),
                tool_input: sample_question_input(),
                tool_call_id: String::new(),
            },
            process_id,
        );

        let (request, _waiter) = approvals
            .create_question_with_waiter_timeout(request, "ask_user_question", StdDuration::ZERO)
            .await
            .expect("should attach question");

        let (_, entry) = store
            .get_history()
            .iter()
            .rev()
            .find_map(|msg| {
                if let LogMsg::JsonPatch(patch) = msg {
                    extract_normalized_entry_from_patch(patch)
                } else {
                    None
                }
            })
            .expect("entry in store");

        match &entry.entry_type {
            NormalizedEntryType::ToolUse {
                tool_name,
                action_type: ActionType::UserQuestion { questions },
                status: ToolStatus::PendingApproval { approval_id, .. },
            } => {
                assert_eq!(tool_name, "mcp:vibe_kanban:ask_user_question");
                assert_eq!(approval_id, &request.id);
                assert_eq!(questions[0].header, "Rate limiter");
                assert_eq!(
                    questions[0].options[0],
                    QuestionOption {
                        label: "Token bucket".to_string(),
                        description: Some("Smooth".to_string()),
                    }
                );
            }
            other => panic!("expected pending UserQuestion, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn synthesizes_user_question_when_entry_never_appears() {
        let process_id = Uuid::new_v4();
        let store = Arc::new(MsgStore::new());
        let msg_stores = Arc::new(RwLock::new(HashMap::from([(process_id, store.clone())])));
        let approvals = Approvals::new(msg_stores);

        let request = ApprovalRequest::from_create(
            CreateApprovalRequest {
                tool_name: "ask_user_question".to_string(),
                tool_input: sample_question_input(),
                tool_call_id: String::new(),
            },
            process_id,
        );

        let (request, _waiter) = approvals
            .create_question_with_waiter_timeout(request, "ask_user_question", StdDuration::ZERO)
            .await
            .expect("should synthesize rather than fail");

        let (_, entry) = store
            .get_history()
            .iter()
            .rev()
            .find_map(|msg| {
                if let LogMsg::JsonPatch(patch) = msg {
                    extract_normalized_entry_from_patch(patch)
                } else {
                    None
                }
            })
            .expect("synthesized entry");

        match &entry.entry_type {
            NormalizedEntryType::ToolUse {
                action_type: ActionType::UserQuestion { questions },
                status: ToolStatus::PendingApproval { approval_id, .. },
                ..
            } => {
                assert_eq!(approval_id, &request.id);
                assert_eq!(questions[0].header, "Rate limiter");
            }
            other => panic!("expected synthesized UserQuestion, got {other:?}"),
        }
    }

    /// MCP tool names are namespaced differently by each agent, and the question
    /// tool must be found under any of those spellings - otherwise the waiter is
    /// dropped and the agent is told nobody answered.
    #[test]
    fn finds_the_mcp_question_tool_under_any_namespacing() {
        for tool_name in [
            "mcp__vibe_kanban__ask_user_question",
            "vibe_kanban.ask_user_question",
            "mcp_vibe_kanban_ask_user_question",
            "mcp:vibe_kanban:ask_user_question",
            "ask_user_question",
        ] {
            let store = Arc::new(MsgStore::new());
            store.push_patch(
                executors::logs::utils::patch::ConversationPatch::add_normalized_entry(
                    0,
                    create_tool_use_entry(tool_name, "n/a", "call-1", ToolStatus::Created),
                ),
            );

            let found = find_question_tool_use(store, "ask_user_question");
            assert!(found.is_some(), "should match tool name '{tool_name}'");
            assert_eq!(found.unwrap().0, 0);
        }
    }

    #[test]
    fn question_matcher_ignores_other_tools_and_claimed_entries() {
        let store = Arc::new(MsgStore::new());
        // An unrelated tool must not be mistaken for the question tool.
        store.push_patch(
            executors::logs::utils::patch::ConversationPatch::add_normalized_entry(
                0,
                create_tool_use_entry("Read", "foo.rs", "read-1", ToolStatus::Created),
            ),
        );
        assert!(find_question_tool_use(store.clone(), "ask_user_question").is_none());

        // An entry already awaiting an answer is claimed, so a second question
        // must not attach to it and silently steal the first one's waiter.
        store.push_patch(
            executors::logs::utils::patch::ConversationPatch::add_normalized_entry(
                1,
                create_tool_use_entry(
                    "mcp__vibe_kanban__ask_user_question",
                    "n/a",
                    "call-1",
                    ToolStatus::PendingApproval {
                        approval_id: "a1".to_string(),
                        requested_at: chrono::Utc::now(),
                        timeout_at: chrono::Utc::now(),
                    },
                ),
            ),
        );
        assert!(find_question_tool_use(store.clone(), "ask_user_question").is_none());

        // A fresh call does match, and the newest unclaimed one wins.
        store.push_patch(
            executors::logs::utils::patch::ConversationPatch::add_normalized_entry(
                2,
                create_tool_use_entry(
                    "mcp__vibe_kanban__ask_user_question",
                    "n/a",
                    "call-2",
                    ToolStatus::Created,
                ),
            ),
        );
        assert_eq!(
            find_question_tool_use(store, "ask_user_question").map(|(idx, _)| idx),
            Some(2)
        );
    }

    #[test]
    fn test_parallel_tool_call_approval_matching() {
        let store = Arc::new(MsgStore::new());

        // Setup: Simulate 3 parallel Read tool calls with different files
        let read_foo = create_tool_use_entry("Read", "foo.rs", "foo-id", ToolStatus::Created);
        let read_bar = create_tool_use_entry("Read", "bar.rs", "bar-id", ToolStatus::Created);
        let read_baz = create_tool_use_entry("Read", "baz.rs", "baz-id", ToolStatus::Created);

        store.push_patch(
            executors::logs::utils::patch::ConversationPatch::add_normalized_entry(0, read_foo),
        );
        store.push_patch(
            executors::logs::utils::patch::ConversationPatch::add_normalized_entry(1, read_bar),
        );
        store.push_patch(
            executors::logs::utils::patch::ConversationPatch::add_normalized_entry(2, read_baz),
        );

        let (idx_foo, _) =
            find_matching_tool_use(store.clone(), "foo-id").expect("Should match foo.rs");
        let (idx_bar, _) =
            find_matching_tool_use(store.clone(), "bar-id").expect("Should match bar.rs");
        let (idx_baz, _) =
            find_matching_tool_use(store.clone(), "baz-id").expect("Should match baz.rs");

        assert_eq!(idx_foo, 0, "foo.rs should match first entry");
        assert_eq!(idx_bar, 1, "bar.rs should match second entry");
        assert_eq!(idx_baz, 2, "baz.rs should match third entry");

        // Test 2: Already pending tools are skipped
        let read_pending = create_tool_use_entry(
            "Read",
            "pending.rs",
            "pending-id",
            ToolStatus::PendingApproval {
                approval_id: "test-id".to_string(),
                requested_at: chrono::Utc::now(),
                timeout_at: chrono::Utc::now(),
            },
        );
        store.push_patch(
            executors::logs::utils::patch::ConversationPatch::add_normalized_entry(3, read_pending),
        );

        assert!(
            find_matching_tool_use(store.clone(), "pending-id").is_none(),
            "Should not match tools in PendingApproval state"
        );

        // Test 3: Wrong tool id returns None
        assert!(
            find_matching_tool_use(store.clone(), "wrong-id").is_none(),
            "Should not match different tool ids"
        );
    }
}
