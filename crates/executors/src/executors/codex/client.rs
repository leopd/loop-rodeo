use std::{
    borrow::Cow,
    collections::{HashMap, VecDeque},
    io,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};

use async_trait::async_trait;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{self, Value};
use tokio::{
    io::{AsyncWrite, AsyncWriteExt, BufWriter},
    sync::Mutex,
};
use tokio_util::sync::CancellationToken;
use workspace_utils::approvals::{ApprovalStatus, QuestionOption, QuestionSpec};

use super::{
    jsonrpc::{JsonRpcCallbacks, JsonRpcPeer, NotificationOutcome},
    protocol::{
        ApprovalDecision, ApprovalResponse, ClientInfo, CommandApprovalParams,
        FileChangeApprovalParams, GetAuthStatusParams, GetAuthStatusResponse, InitializeParams,
        JSONRPCError, JSONRPCErrorBody, JSONRPCNotification, JSONRPCRequest, JSONRPCResponse,
        ListMcpServerStatusParams, ListMcpServerStatusResponse, METHOD_NOT_FOUND, RequestId,
        ReviewStartParams, ReviewTarget, ThreadForkParams, ThreadIdParams, ThreadResponse,
        ThreadSettings, ThreadStartParams, TurnCompletedNotification, TurnStartParams,
        TurnStartResponse, TurnStatus, UserInput, UserInputAnswer, UserInputParams,
        UserInputQuestion, UserInputResponse, notification, server_request,
    },
};
use crate::{
    approvals::{ExecutorApprovalError, ExecutorApprovalService},
    env::RepoContext,
    executors::{ExecutorError, ExecutorExitResult, codex::normalize_logs::Approval},
};

pub struct AppServerClient {
    rpc: OnceLock<JsonRpcPeer>,
    log_writer: LogWriter,
    approvals: Option<Arc<dyn ExecutorApprovalService>>,
    thread_id: Mutex<Option<String>>,
    pending_feedback: Mutex<VecDeque<String>>,
    auto_approve: bool,
    repo_context: RepoContext,
    commit_reminder: bool,
    commit_reminder_prompt: String,
    commit_reminder_sent: AtomicBool,
    cancel: CancellationToken,
}

impl AppServerClient {
    pub fn new(
        log_writer: LogWriter,
        approvals: Option<Arc<dyn ExecutorApprovalService>>,
        auto_approve: bool,
        repo_context: RepoContext,
        commit_reminder: bool,
        commit_reminder_prompt: String,
        cancel: CancellationToken,
    ) -> Arc<Self> {
        Arc::new(Self {
            rpc: OnceLock::new(),
            log_writer,
            approvals,
            auto_approve,
            thread_id: Mutex::new(None),
            pending_feedback: Mutex::new(VecDeque::new()),
            repo_context,
            commit_reminder,
            commit_reminder_prompt,
            commit_reminder_sent: AtomicBool::new(false),
            cancel,
        })
    }

    pub fn connect(&self, peer: JsonRpcPeer) {
        let _ = self.rpc.set(peer);
    }

    fn rpc(&self) -> &JsonRpcPeer {
        self.rpc.get().expect("Codex RPC peer not attached")
    }

    pub fn log_writer(&self) -> &LogWriter {
        &self.log_writer
    }

    pub async fn initialize(&self) -> Result<(), ExecutorError> {
        let params = InitializeParams {
            client_info: ClientInfo {
                name: "vibe-codex-executor".to_string(),
                title: None,
                version: env!("CARGO_PKG_VERSION").to_string(),
            },
        };
        self.send_request::<_, Value>("initialize", params).await?;
        self.rpc()
            .send(&JSONRPCNotification {
                method: "initialized".to_string(),
                params: None,
            })
            .await
    }

    pub async fn get_auth_status(&self) -> Result<GetAuthStatusResponse, ExecutorError> {
        self.send_request(
            "getAuthStatus",
            GetAuthStatusParams {
                include_token: Some(false),
                refresh_token: Some(false),
            },
        )
        .await
    }

    /// Start a new thread and make it this session's thread.
    pub async fn start_thread(
        &self,
        settings: ThreadSettings,
    ) -> Result<ThreadResponse, ExecutorError> {
        let response: ThreadResponse = self
            .send_request("thread/start", ThreadStartParams { settings })
            .await?;
        self.register_thread(&response.thread.id).await;
        Ok(response)
    }

    /// Continue from a stored thread in a new thread of its own, and make that
    /// this session's thread. Forking keeps the earlier thread unchanged, so a
    /// VK follow-up that goes back to an earlier run resumes from that run.
    pub async fn fork_thread(
        &self,
        thread_id: &str,
        settings: ThreadSettings,
    ) -> Result<ThreadResponse, ExecutorError> {
        let response: ThreadResponse = self
            .send_request(
                "thread/fork",
                ThreadForkParams {
                    thread_id: thread_id.to_string(),
                    settings,
                    // The full history is not needed and can be huge.
                    exclude_turns: true,
                },
            )
            .await?;
        self.register_thread(&response.thread.id).await;
        Ok(response)
    }

    pub async fn start_turn(
        &self,
        thread_id: &str,
        prompt: String,
    ) -> Result<TurnStartResponse, ExecutorError> {
        self.send_request(
            "turn/start",
            TurnStartParams {
                thread_id: thread_id.to_string(),
                input: vec![UserInput::text(prompt)],
            },
        )
        .await
    }

    pub async fn start_review(
        &self,
        thread_id: &str,
        target: ReviewTarget,
    ) -> Result<(), ExecutorError> {
        self.send_request::<_, Value>(
            "review/start",
            ReviewStartParams {
                thread_id: thread_id.to_string(),
                target,
            },
        )
        .await
        .map(|_| ())
    }

    pub async fn start_compaction(&self, thread_id: &str) -> Result<(), ExecutorError> {
        self.send_request::<_, Value>(
            "thread/compact/start",
            ThreadIdParams {
                thread_id: thread_id.to_string(),
            },
        )
        .await
        .map(|_| ())
    }

    pub async fn list_mcp_server_status(
        &self,
        cursor: Option<String>,
    ) -> Result<ListMcpServerStatusResponse, ExecutorError> {
        self.send_request(
            "mcpServerStatus/list",
            ListMcpServerStatusParams {
                cursor,
                limit: None,
            },
        )
        .await
    }

    async fn register_thread(&self, thread_id: &str) {
        self.thread_id.lock().await.replace(thread_id.to_string());
    }

    async fn send_request<P, R>(&self, method: &str, params: P) -> Result<R, ExecutorError>
    where
        P: Serialize,
        R: DeserializeOwned + std::fmt::Debug,
    {
        let request = JSONRPCRequest {
            id: self.rpc().next_request_id(),
            method: method.to_string(),
            params: Some(serde_json::to_value(params)?),
        };
        self.rpc()
            .request(request.id.clone(), &request, method, self.cancel.clone())
            .await
    }

    async fn handle_server_request(
        &self,
        peer: &JsonRpcPeer,
        request: JSONRPCRequest,
    ) -> Result<(), ExecutorError> {
        let params = request.params.clone().unwrap_or(Value::Null);
        match request.method.as_str() {
            server_request::COMMAND_APPROVAL => {
                let parsed: CommandApprovalParams = serde_json::from_value(params.clone())?;
                self.handle_approval(
                    peer,
                    request.id,
                    "bash",
                    "codex.exec_command",
                    params,
                    &parsed.item_id,
                )
                .await
            }
            server_request::FILE_CHANGE_APPROVAL => {
                let parsed: FileChangeApprovalParams = serde_json::from_value(params.clone())?;
                self.handle_approval(
                    peer,
                    request.id,
                    "edit",
                    "codex.apply_patch",
                    params,
                    &parsed.item_id,
                )
                .await
            }
            server_request::USER_INPUT => {
                let parsed: UserInputParams = serde_json::from_value(params)?;
                let answers = self.ask_user(&parsed).await?;
                send_server_response(peer, request.id, UserInputResponse { answers }).await
            }
            other => {
                tracing::debug!("Declining unsupported Codex server request `{other}`");
                peer.send(&JSONRPCError {
                    id: request.id,
                    error: JSONRPCErrorBody {
                        code: METHOD_NOT_FOUND,
                        message: format!("vibe-kanban does not handle `{other}`"),
                        data: None,
                    },
                })
                .await
            }
        }
    }

    async fn handle_approval(
        &self,
        peer: &JsonRpcPeer,
        request_id: RequestId,
        tool_name: &str,
        logged_tool_name: &str,
        input: Value,
        item_id: &str,
    ) -> Result<(), ExecutorError> {
        let status = self
            .request_tool_approval(tool_name, input, item_id)
            .await
            .inspect_err(|err| {
                if !matches!(
                    err,
                    ExecutorError::ExecutorApprovalError(ExecutorApprovalError::Cancelled)
                ) {
                    tracing::error!(
                        "Codex {logged_tool_name} approval failed for item {item_id}: {err}"
                    );
                }
            })?;
        self.log_writer
            .log_raw(
                &Approval::approval_response(
                    item_id.to_string(),
                    logged_tool_name.to_string(),
                    status.clone(),
                )
                .raw(),
            )
            .await?;
        let (decision, feedback) = approval_decision(self.auto_approve, &status);
        // Queue the feedback before answering: `cancel` ends the turn, and the
        // turn/completed that follows must find it.
        if let Some(message) = feedback {
            self.enqueue_feedback(message).await;
        }
        send_server_response(peer, request_id, ApprovalResponse { decision }).await
    }

    async fn request_tool_approval(
        &self,
        tool_name: &str,
        tool_input: Value,
        tool_call_id: &str,
    ) -> Result<ApprovalStatus, ExecutorError> {
        if self.auto_approve {
            return Ok(ApprovalStatus::Approved);
        }
        let approval_service = self
            .approvals
            .as_ref()
            .ok_or(ExecutorApprovalError::ServiceUnavailable)?;

        Ok(approval_service
            .request_tool_approval(tool_name, tool_input, tool_call_id, self.cancel.clone())
            .await?)
    }

    /// Put Codex's questions to the user. Unanswered questions get no entry in
    /// the reply, which Codex treats as no answer.
    async fn ask_user(
        &self,
        params: &UserInputParams,
    ) -> Result<HashMap<String, UserInputAnswer>, ExecutorError> {
        let specs = question_specs(&params.questions);
        if specs.is_empty() {
            return Ok(HashMap::new());
        }
        let Some(approvals) = self.approvals.as_ref() else {
            return Ok(HashMap::new());
        };
        let status = match approvals
            .request_user_question(
                "question",
                specs.clone(),
                &params.item_id,
                self.cancel.clone(),
            )
            .await
        {
            Ok(status) => status,
            Err(ExecutorApprovalError::Cancelled) => return Ok(HashMap::new()),
            Err(err) => {
                tracing::error!("Codex question failed for item {}: {err}", params.item_id);
                return Ok(HashMap::new());
            }
        };
        Ok(question_answers(&params.questions, &specs, &status))
    }

    async fn enqueue_feedback(&self, message: String) {
        if message.trim().is_empty() {
            return;
        }
        self.pending_feedback.lock().await.push_back(message);
    }

    /// Send queued denial feedback as new turns. Returns whether there was any.
    async fn flush_pending_feedback(&self) -> bool {
        let messages: Vec<String> = self.pending_feedback.lock().await.drain(..).collect();
        if messages.is_empty() {
            return false;
        }
        let Some(thread_id) = self.thread_id.lock().await.clone() else {
            tracing::warn!(
                "pending Codex feedback but no thread; dropping {} messages",
                messages.len()
            );
            return false;
        };
        let mut sent = false;
        for message in messages {
            let trimmed = message.trim();
            if trimmed.is_empty() {
                continue;
            }
            self.spawn_turn(&thread_id, format!("User feedback: {trimmed}"));
            sent = true;
        }
        sent
    }

    /// Start a turn without waiting for the reply (used from the read loop,
    /// which must keep reading for the reply to arrive).
    fn spawn_turn(&self, thread_id: &str, message: String) {
        let peer = self.rpc().clone();
        let cancel = self.cancel.clone();
        let request = JSONRPCRequest {
            id: peer.next_request_id(),
            method: "turn/start".to_string(),
            params: serde_json::to_value(TurnStartParams {
                thread_id: thread_id.to_string(),
                input: vec![UserInput::text(message)],
            })
            .ok(),
        };
        tokio::spawn(async move {
            if let Err(err) = peer
                .request::<TurnStartResponse, _>(request.id.clone(), &request, "turn/start", cancel)
                .await
            {
                tracing::error!("failed to start Codex turn: {err}");
            }
        });
    }

    async fn on_turn_completed(&self, completed: TurnCompletedNotification) -> NotificationOutcome {
        let status = completed.turn.status.unwrap_or(TurnStatus::Completed);
        // A turn VK cancelled to pass on denial feedback: carry on with it.
        if self.flush_pending_feedback().await {
            return NotificationOutcome::Continue;
        }

        if status == TurnStatus::Completed
            && self.commit_reminder
            && !self.commit_reminder_sent.swap(true, Ordering::SeqCst)
            && let changes = self.repo_context.check_uncommitted_changes().await
            && !changes.is_empty()
            && let Some(thread_id) = self.thread_id.lock().await.clone()
        {
            self.spawn_turn(
                &thread_id,
                format!("{}\n{}", self.commit_reminder_prompt, changes),
            );
            return NotificationOutcome::Continue;
        }

        NotificationOutcome::Finished(match status {
            TurnStatus::Failed => ExecutorExitResult::Failure,
            _ => ExecutorExitResult::Success,
        })
    }
}

/// How an approval status answers Codex, plus any feedback to send as the
/// next turn.
fn approval_decision(
    auto_approve: bool,
    status: &ApprovalStatus,
) -> (ApprovalDecision, Option<String>) {
    if auto_approve {
        return (ApprovalDecision::AcceptForSession, None);
    }
    match status {
        ApprovalStatus::Approved => (ApprovalDecision::Accept, None),
        ApprovalStatus::Denied { reason } => {
            match reason.as_deref().map(str::trim).filter(|r| !r.is_empty()) {
                // Stop the turn so the reason reaches Codex before it carries on.
                Some(reason) => (ApprovalDecision::Cancel, Some(reason.to_string())),
                None => (ApprovalDecision::Decline, None),
            }
        }
        // An approval has no answer channel; pass an answer on as feedback.
        ApprovalStatus::Answered { .. } => (ApprovalDecision::Cancel, status.answer_text()),
        ApprovalStatus::TimedOut | ApprovalStatus::Pending => (ApprovalDecision::Decline, None),
    }
}

/// VK question cards for Codex's questions. VK attributes answers by header,
/// so headers are made unique.
pub(crate) fn question_specs(questions: &[UserInputQuestion]) -> Vec<QuestionSpec> {
    let mut seen = std::collections::HashSet::new();
    questions
        .iter()
        .enumerate()
        .map(|(i, q)| {
            let base = if q.header.trim().is_empty() {
                format!("Question {}", i + 1)
            } else {
                q.header.trim().to_string()
            };
            let mut header = base.clone();
            let mut n = 2;
            while !seen.insert(header.clone()) {
                header = format!("{base} ({n})");
                n += 1;
            }
            QuestionSpec {
                header,
                question: q.question.clone(),
                options: q
                    .options
                    .iter()
                    .flatten()
                    .map(|o| QuestionOption {
                        label: o.label.clone(),
                        description: o.description.clone().filter(|d| !d.is_empty()),
                    })
                    .collect(),
                multi_select: false,
            }
        })
        .collect()
}

fn question_answers(
    questions: &[UserInputQuestion],
    specs: &[QuestionSpec],
    status: &ApprovalStatus,
) -> HashMap<String, UserInputAnswer> {
    let ApprovalStatus::Answered { answers } = status else {
        return HashMap::new();
    };
    questions
        .iter()
        .zip(specs)
        .filter_map(|(question, spec)| {
            let answer = answers.iter().find(|a| a.header == spec.header)?;
            let mut values = answer.selected.clone();
            if let Some(text) = answer
                .free_text
                .as_deref()
                .map(str::trim)
                .filter(|t| !t.is_empty())
            {
                values.push(text.to_string());
            }
            (!values.is_empty()).then(|| (question.id.clone(), UserInputAnswer { answers: values }))
        })
        .collect()
}

#[async_trait]
impl JsonRpcCallbacks for AppServerClient {
    async fn on_request(
        &self,
        peer: &JsonRpcPeer,
        raw: &str,
        request: JSONRPCRequest,
    ) -> Result<(), ExecutorError> {
        self.log_writer.log_raw(raw).await?;
        self.handle_server_request(peer, request).await
    }

    async fn on_response(
        &self,
        _peer: &JsonRpcPeer,
        raw: &str,
        _response: &JSONRPCResponse,
    ) -> Result<(), ExecutorError> {
        self.log_writer.log_raw(raw).await
    }

    async fn on_error(
        &self,
        _peer: &JsonRpcPeer,
        raw: &str,
        _error: &JSONRPCError,
    ) -> Result<(), ExecutorError> {
        self.log_writer.log_raw(raw).await
    }

    async fn on_notification(
        &self,
        _peer: &JsonRpcPeer,
        raw: &str,
        notification: JSONRPCNotification,
    ) -> Result<NotificationOutcome, ExecutorError> {
        self.log_writer
            .log_raw(&loggable(raw, &notification))
            .await?;

        if notification.method == notification::TURN_COMPLETED
            && let Some(params) = notification.params
            && let Ok(completed) = serde_json::from_value::<TurnCompletedNotification>(params)
        {
            return Ok(self.on_turn_completed(completed).await);
        }
        Ok(NotificationOutcome::Continue)
    }

    async fn on_non_json(&self, raw: &str) -> Result<(), ExecutorError> {
        self.log_writer.log_raw(raw).await
    }
}

/// A notification as it goes into VK's log. `thread/started` carries the whole
/// thread, history included, which can be large enough to be truncated in the
/// log, corrupting the line; VK needs none of it.
fn loggable<'a>(raw: &'a str, notification: &JSONRPCNotification) -> Cow<'a, str> {
    if notification.method != "thread/started" {
        return Cow::Borrowed(raw);
    }
    let mut trimmed = notification.clone();
    if let Some(Value::Object(thread)) = trimmed.params.as_mut().and_then(|p| p.get_mut("thread")) {
        thread.remove("turns");
    }
    serde_json::to_string(&trimmed)
        .map(Cow::Owned)
        .unwrap_or(Cow::Borrowed(raw))
}

async fn send_server_response<T>(
    peer: &JsonRpcPeer,
    request_id: RequestId,
    response: T,
) -> Result<(), ExecutorError>
where
    T: Serialize,
{
    let payload = JSONRPCResponse {
        id: request_id,
        result: serde_json::to_value(response)
            .map_err(|err| ExecutorError::Io(io::Error::other(err.to_string())))?,
    };
    peer.send(&payload).await
}

#[derive(Clone)]
pub struct LogWriter {
    writer: Arc<Mutex<BufWriter<Box<dyn AsyncWrite + Send + Unpin>>>>,
}

impl LogWriter {
    pub fn new(writer: impl AsyncWrite + Send + Unpin + 'static) -> Self {
        Self {
            writer: Arc::new(Mutex::new(BufWriter::new(Box::new(writer)))),
        }
    }

    pub async fn log_raw(&self, raw: &str) -> Result<(), ExecutorError> {
        let mut guard = self.writer.lock().await;
        guard
            .write_all(raw.as_bytes())
            .await
            .map_err(ExecutorError::Io)?;
        guard.write_all(b"\n").await.map_err(ExecutorError::Io)?;
        guard.flush().await.map_err(ExecutorError::Io)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use workspace_utils::approvals::QuestionAnswer;

    use super::*;
    use crate::executors::codex::protocol::UserInputOption;

    #[test]
    fn approvals_map_to_codex_decisions() {
        use ApprovalDecision::*;
        let denied = |reason: Option<&str>| ApprovalStatus::Denied {
            reason: reason.map(str::to_string),
        };
        assert_eq!(
            approval_decision(false, &ApprovalStatus::Approved),
            (Accept, None)
        );
        assert_eq!(approval_decision(false, &denied(None)), (Decline, None));
        assert_eq!(
            approval_decision(false, &denied(Some("  "))),
            (Decline, None)
        );
        assert_eq!(
            approval_decision(false, &denied(Some(" use rg instead "))),
            (Cancel, Some("use rg instead".to_string()))
        );
        assert_eq!(
            approval_decision(false, &ApprovalStatus::TimedOut),
            (Decline, None)
        );
        assert_eq!(
            approval_decision(true, &denied(None)),
            (AcceptForSession, None)
        );
    }

    fn question(id: &str, header: &str, options: &[&str]) -> UserInputQuestion {
        UserInputQuestion {
            id: id.to_string(),
            header: header.to_string(),
            question: format!("{id}?"),
            is_other: true,
            is_secret: false,
            options: Some(
                options
                    .iter()
                    .map(|label| UserInputOption {
                        label: label.to_string(),
                        description: Some(String::new()),
                    })
                    .collect(),
            ),
        }
    }

    #[test]
    fn questions_get_unique_headers_and_answers_go_back_by_id() {
        let questions = vec![
            question("db", "Storage", &["Postgres", "SQLite"]),
            question("cache", "Storage", &["Redis"]),
            question("name", "", &[]),
        ];
        let specs = question_specs(&questions);
        let headers: Vec<&str> = specs.iter().map(|s| s.header.as_str()).collect();
        assert_eq!(headers, ["Storage", "Storage (2)", "Question 3"]);
        assert_eq!(specs[0].options.len(), 2);
        assert!(specs[0].options[0].description.is_none());

        let status = ApprovalStatus::Answered {
            answers: vec![
                QuestionAnswer {
                    header: "Storage (2)".to_string(),
                    selected: vec!["Redis".to_string()],
                    free_text: None,
                },
                QuestionAnswer {
                    header: "Question 3".to_string(),
                    selected: vec![],
                    free_text: Some(" widget ".to_string()),
                },
            ],
        };
        let answers = question_answers(&questions, &specs, &status);
        assert_eq!(answers.len(), 2, "the unanswered question is left out");
        assert_eq!(answers["cache"].answers, ["Redis"]);
        assert_eq!(answers["name"].answers, ["widget"]);

        let declined = question_answers(&questions, &specs, &ApprovalStatus::TimedOut);
        assert!(declined.is_empty());
    }

    #[test]
    fn thread_started_is_logged_without_its_history() {
        let raw =
            r#"{"method":"thread/started","params":{"thread":{"id":"t1","turns":[{"id":"x"}]}}}"#;
        let notification: JSONRPCNotification = serde_json::from_str(raw).unwrap();
        let logged = loggable(raw, &notification);
        let value: Value = serde_json::from_str(&logged).unwrap();
        assert_eq!(value["params"]["thread"]["id"], "t1");
        assert!(value["params"]["thread"].get("turns").is_none());

        let other = r#"{"method":"turn/started","params":{"turn":{"id":"x"}}}"#;
        let notification: JSONRPCNotification = serde_json::from_str(other).unwrap();
        assert!(matches!(loggable(other, &notification), Cow::Borrowed(_)));
    }
}
