use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::Arc,
};

use futures::StreamExt;
use serde::Deserialize;
use serde_json::Value;
use workspace_utils::{
    approvals::ApprovalStatus, log_msg::LogMsg, msg_store::MsgStore, path::make_path_relative,
};

use super::types::{
    MessageInfo, MessagePartDeltaEvent, MessageRole, OpencodeExecutorEvent, Part,
    PermissionAskedEvent, SdkEvent, SdkTodo, SessionStatus, ToolPart, ToolStateUpdate,
    parse_opencode_questions,
};
use crate::{
    approvals::ToolCallMetadata,
    logs::{
        ActionType, CommandExitStatus, CommandRunResult, FileChange, NormalizedEntry,
        NormalizedEntryError, NormalizedEntryType, TodoItem, TokenUsageInfo, ToolResult,
        ToolStatus,
        stderr_processor::{stderr_log_processor, stdout_lines_with_inline_stderr},
        utils::{
            EntryIndexProvider,
            patch::{
                add_normalized_entry, extract_normalized_entry_from_patch,
                replace_normalized_entry, upsert_normalized_entry,
            },
        },
    },
};

fn system_message(content: String) -> NormalizedEntry {
    NormalizedEntry {
        timestamp: None,
        entry_type: NormalizedEntryType::SystemMessage,
        content,
        metadata: None,
    }
}

pub fn normalize_logs(msg_store: Arc<MsgStore>, worktree_path: &Path) {
    let entry_index = EntryIndexProvider::start_from(&msg_store);

    let worktree_path = worktree_path.to_path_buf();
    tokio::spawn(async move {
        let mut stored_session_id = false;
        // OpenCode repeats a step's `message.updated` and so its token count;
        // one entry per change is enough.
        let mut last_token_usage = None;
        let mut state = LogState::new(entry_index.clone(), msg_store.clone());

        let mut stdout_lines = stdout_lines_with_inline_stderr(
            msg_store.clone(),
            stderr_log_processor(entry_index.clone()),
        );
        while let Some(Ok(line)) = stdout_lines.next().await {
            let Some(event) = parse_event(&line) else {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }

                add_normalized_entry(
                    &msg_store,
                    &entry_index,
                    system_message(trimmed.to_string()),
                );
                continue;
            };

            match event {
                OpencodeExecutorEvent::StartupLog { .. } => {}
                OpencodeExecutorEvent::SessionStart { session_id } => {
                    if !stored_session_id {
                        msg_store.push_session_id(session_id);
                        stored_session_id = true;
                    }
                }
                OpencodeExecutorEvent::SdkEvent { event } => {
                    state.handle_sdk_event(&event, &worktree_path, &msg_store);
                }
                OpencodeExecutorEvent::TokenUsage {
                    total_tokens,
                    model_context_window,
                } => {
                    if last_token_usage == Some((total_tokens, model_context_window)) {
                        continue;
                    }
                    last_token_usage = Some((total_tokens, model_context_window));
                    add_normalized_entry(
                        &msg_store,
                        &entry_index,
                        NormalizedEntry {
                            timestamp: None,
                            entry_type: NormalizedEntryType::TokenUsageInfo(TokenUsageInfo {
                                total_tokens,
                                model_context_window,
                            }),
                            content: format!(
                                "Tokens used: {} / Context window: {}",
                                total_tokens, model_context_window
                            ),
                            metadata: None,
                        },
                    );
                }
                OpencodeExecutorEvent::SlashCommandResult { message } => {
                    let idx = entry_index.next();
                    state.add_normalized_entry_with_index(
                        idx,
                        NormalizedEntry {
                            timestamp: None,
                            entry_type: NormalizedEntryType::AssistantMessage,
                            content: message,
                            metadata: None,
                        },
                    );
                }
                OpencodeExecutorEvent::ApprovalResponse {
                    tool_call_id,
                    status,
                } => {
                    state.handle_approval_response(
                        &tool_call_id,
                        status,
                        &worktree_path,
                        &msg_store,
                    );
                }
                OpencodeExecutorEvent::SystemMessage { content } => {
                    let idx = entry_index.next();
                    msg_store.push_patch(
                        crate::logs::utils::ConversationPatch::add_normalized_entry(
                            idx,
                            NormalizedEntry {
                                timestamp: None,
                                entry_type: NormalizedEntryType::SystemMessage,
                                content,
                                metadata: None,
                            },
                        ),
                    );
                }
                OpencodeExecutorEvent::Error { message } => {
                    let idx = entry_index.next();
                    msg_store.push_patch(
                        crate::logs::utils::ConversationPatch::add_normalized_entry(
                            idx,
                            NormalizedEntry {
                                timestamp: None,
                                entry_type: NormalizedEntryType::ErrorMessage {
                                    error_type: NormalizedEntryError::Other,
                                },
                                content: message,
                                metadata: None,
                            },
                        ),
                    );
                }
                OpencodeExecutorEvent::Done => {}
            }
        }
    });
}

fn parse_event(line: &str) -> Option<OpencodeExecutorEvent> {
    serde_json::from_str::<OpencodeExecutorEvent>(line.trim()).ok()
}

#[derive(Debug, Clone)]
struct StreamingText {
    index: usize,
    content: String,
}

#[derive(Debug, Clone)]
enum UpdateMode {
    Append,
    Set,
}

#[derive(Default)]
struct LogState {
    entry_index: EntryIndexProvider,
    msg_store: Arc<MsgStore>,
    message_roles: HashMap<String, MessageRole>,
    assistant_text: HashMap<String, StreamingText>,
    thinking_text: HashMap<String, StreamingText>,
    /// Ids of reasoning parts. OpenCode streams them with
    /// `message.part.delta` events whose `field` is `"text"`, like a reply, so
    /// only the part id says a delta is reasoning.
    reasoning_parts: HashSet<String>,
    tool_states: HashMap<String, ToolCallState>,
    approvals: HashMap<String, ApprovalStatus>,
    model_system_message_emitted: bool,
    todo_update_entry: Option<usize>,
    todo_update_fingerprint: Option<String>,
    retry_status_fingerprint: Option<String>,
    /// Unknown SDK event types already announced once in the conversation.
    seen_unknown_event_types: HashSet<String>,
}

impl LogState {
    fn new(entry_index: EntryIndexProvider, msg_store: Arc<MsgStore>) -> Self {
        Self {
            entry_index,
            msg_store,
            message_roles: HashMap::new(),
            assistant_text: HashMap::new(),
            thinking_text: HashMap::new(),
            reasoning_parts: HashSet::new(),
            tool_states: HashMap::new(),
            approvals: HashMap::new(),
            model_system_message_emitted: false,
            todo_update_entry: None,
            todo_update_fingerprint: None,
            retry_status_fingerprint: None,
            seen_unknown_event_types: HashSet::new(),
        }
    }

    fn handle_sdk_event(&mut self, raw: &Value, worktree_path: &Path, msg_store: &Arc<MsgStore>) {
        let Some(event) = SdkEvent::parse(raw) else {
            // Malformed envelopes / unparseable known types: server log only.
            // Dumping raw payloads into the transcript floods the UI (e.g. per-token
            // stream events) without helping the user.
            let raw_text = raw.to_string();
            if !raw_text.trim().is_empty() {
                tracing::debug!("Unrecognized OpenCode SDK event: {raw_text}");
            }
            return;
        };

        match event {
            SdkEvent::MessageUpdated(event) => {
                let info = event.info;
                self.maybe_emit_model_system_message(&info);
                self.message_roles.insert(info.id, info.role);
            }
            SdkEvent::MessagePartUpdated(event) => {
                self.handle_part_update(
                    event.part,
                    event.delta.as_deref(),
                    worktree_path,
                    msg_store,
                );
            }
            SdkEvent::MessagePartDelta(event) => {
                self.handle_part_delta(event, msg_store);
            }
            SdkEvent::TodoUpdated(event) => {
                self.handle_todo_updated(&event.todos, msg_store);
            }
            SdkEvent::SessionStatus(event) => {
                self.handle_session_status(event.status);
            }
            SdkEvent::SessionIdle => {}
            SdkEvent::SessionCompacted => {
                self.add_normalized_entry(system_message("Session compacted".to_string()));
            }
            SdkEvent::PermissionAsked(event) => {
                self.handle_permission_asked(event, worktree_path, msg_store);
            }
            SdkEvent::PermissionReplied
            | SdkEvent::QuestionAsked
            | SdkEvent::QuestionResolved
            | SdkEvent::MessageRemoved
            | SdkEvent::MessagePartRemoved
            | SdkEvent::CommandExecuted
            | SdkEvent::SessionDiff
            | SdkEvent::SessionUpdated
            | SdkEvent::TuiSessionSelect => {}
            SdkEvent::SessionError(event) => {
                let (error_type, message) = match event.error {
                    Some(err) if err.kind() == "ProviderAuthError" => (
                        NormalizedEntryError::SetupRequired,
                        err.message()
                            .unwrap_or_else(|| format!("OpenCode session error: {}", err.raw)),
                    ),
                    Some(err) => (
                        NormalizedEntryError::Other,
                        format!("OpenCode session error: {}", err.raw),
                    ),
                    None => (
                        NormalizedEntryError::Other,
                        "OpenCode session error".to_string(),
                    ),
                };

                let idx = self.entry_index.next();
                self.add_normalized_entry_with_index(
                    idx,
                    NormalizedEntry {
                        timestamp: None,
                        entry_type: NormalizedEntryType::ErrorMessage { error_type },
                        content: message,
                        metadata: None,
                    },
                );
            }
            SdkEvent::Unknown { type_, properties } => {
                self.handle_unknown_sdk_event(&type_, &properties);
            }
        }
    }

    /// Unknown event types are protocol noise (new telemetry, TUI hooks, etc.).
    /// Log every occurrence at debug; surface each distinct type once in chat so
    /// SDK drift is visible without flooding the transcript.
    fn handle_unknown_sdk_event(&mut self, type_: &str, properties: &Value) {
        tracing::debug!(
            event_type = %type_,
            properties = %properties,
            "Unrecognized OpenCode SDK event type"
        );

        if self.seen_unknown_event_types.insert(type_.to_string()) {
            self.add_normalized_entry(system_message(format!(
                "OpenCode emitted unknown event type `{type_}` (further events of this type suppressed; see server logs)"
            )));
        }
    }

    fn handle_session_status(&mut self, status: SessionStatus) {
        match status {
            SessionStatus::Retry {
                attempt,
                message,
                next,
            } => {
                let fingerprint = format!("{attempt}:{next}:{message}");
                if self.retry_status_fingerprint.as_deref() == Some(fingerprint.as_str()) {
                    return;
                }
                self.retry_status_fingerprint = Some(fingerprint);

                self.add_normalized_entry(system_message(format!(
                    "OpenCode retry (attempt {attempt}): {message} (next in {next}ms)"
                )));
            }
            SessionStatus::Idle | SessionStatus::Busy | SessionStatus::Other => {}
        }
    }

    fn handle_todo_updated(&mut self, todos: &[SdkTodo], msg_store: &Arc<MsgStore>) {
        let fingerprint = fingerprint_todos(todos);
        if self.todo_update_fingerprint.as_deref() == Some(fingerprint.as_str()) {
            return;
        }
        self.todo_update_fingerprint = Some(fingerprint);

        let mapped = todos
            .iter()
            .map(|todo| TodoItem {
                content: todo.content.clone(),
                status: todo.status.clone(),
                priority: Some(todo.priority.clone()),
            })
            .collect::<Vec<_>>();

        let entry = NormalizedEntry {
            timestamp: None,
            entry_type: NormalizedEntryType::ToolUse {
                tool_name: "todo".to_string(),
                action_type: ActionType::TodoManagement {
                    todos: mapped,
                    operation: "update".to_string(),
                },
                status: ToolStatus::Success,
            },
            content: "TODO list updated".to_string(),
            metadata: None,
        };

        if let Some(index) = self.todo_update_entry {
            replace_normalized_entry(msg_store, index, entry);
        } else {
            let index = add_normalized_entry(msg_store, &self.entry_index, entry);
            self.todo_update_entry = Some(index);
        }
    }

    fn maybe_emit_model_system_message(&mut self, info: &MessageInfo) {
        if self.model_system_message_emitted {
            return;
        }

        let Some(model_id) = info.model_id() else {
            return;
        };
        let Some(provider_id) = info.provider_id() else {
            return;
        };

        self.add_normalized_entry(system_message(format!(
            "model: {model_id}  provider: {provider_id}"
        )));
        self.model_system_message_emitted = true;
    }

    fn handle_part_delta(&mut self, event: MessagePartDeltaEvent, msg_store: &Arc<MsgStore>) {
        if event.delta.is_empty() {
            return;
        }

        let field = event.field.as_deref().unwrap_or("text");
        let is_reasoning_part = event
            .part_id
            .as_ref()
            .is_some_and(|id| self.reasoning_parts.contains(id));
        let field = if field == "text" && is_reasoning_part {
            "reasoning"
        } else {
            field
        };
        match field {
            "text" => {
                if self.message_roles.get(&event.message_id) == Some(&MessageRole::User) {
                    tracing::debug!(
                        "Skipping text delta for user message_id {}",
                        event.message_id
                    );
                    return;
                }

                let entry_index = self.entry_index.clone();
                update_streaming_text(
                    &entry_index,
                    &event.delta,
                    NormalizedEntryType::AssistantMessage,
                    &event.message_id,
                    &mut self.assistant_text,
                    msg_store,
                    UpdateMode::Append,
                );
            }
            "reasoning" | "thinking" => {
                let entry_index = self.entry_index.clone();
                update_streaming_text(
                    &entry_index,
                    &event.delta,
                    NormalizedEntryType::Thinking,
                    &event.message_id,
                    &mut self.thinking_text,
                    msg_store,
                    UpdateMode::Append,
                );
            }
            other => {
                tracing::debug!(
                    field = other,
                    message_id = %event.message_id,
                    part_id = ?event.part_id,
                    "Ignoring OpenCode part delta for unsupported field"
                );
            }
        }
    }

    fn handle_part_update(
        &mut self,
        part: Part,
        delta: Option<&str>,
        worktree_path: &Path,
        msg_store: &Arc<MsgStore>,
    ) {
        match part {
            Part::Text(part) => {
                if self.message_roles.get(&part.message_id) != Some(&MessageRole::Assistant) {
                    tracing::debug!(
                        "Skipping text part for non-assistant message_id {}",
                        part.message_id
                    );
                    return;
                }

                let (text, mode) = if let Some(delta) = delta {
                    (delta, UpdateMode::Append)
                } else {
                    (part.text.as_str(), UpdateMode::Set)
                };

                let entry_index = self.entry_index.clone();
                update_streaming_text(
                    &entry_index,
                    text,
                    NormalizedEntryType::AssistantMessage,
                    &part.message_id,
                    &mut self.assistant_text,
                    msg_store,
                    mode,
                );
            }
            Part::Reasoning(part) => {
                if let Some(id) = &part.id {
                    self.reasoning_parts.insert(id.clone());
                }
                let (text, mode) = if let Some(delta) = delta {
                    (delta, UpdateMode::Append)
                } else {
                    (part.text.as_str(), UpdateMode::Set)
                };

                let entry_index = self.entry_index.clone();
                update_streaming_text(
                    &entry_index,
                    text,
                    NormalizedEntryType::Thinking,
                    &part.message_id,
                    &mut self.thinking_text,
                    msg_store,
                    mode,
                );
            }
            Part::Tool(part) => {
                let part = *part;
                if part.call_id.trim().is_empty() {
                    tracing::debug!(
                        "Skipping tool part with empty call_id for message_id {}",
                        part.message_id
                    );
                    return;
                }

                let tool_state = self
                    .tool_states
                    .entry(part.call_id.clone())
                    .or_insert_with(|| ToolCallState::new(part.call_id.clone()));

                tool_state.set_approval_if_missing(self.approvals.get(&part.call_id).cloned());

                let terminal = matches!(
                    part.state,
                    ToolStateUpdate::Completed { .. } | ToolStateUpdate::Error { .. }
                );
                tool_state.update_from_part(part);
                // A question card is written by the approval service onto this
                // index. Later running/title updates must not replace it with a
                // generic tool row, or the card vanishes while the call is still
                // waiting.
                if let Some(index) = tool_state.index
                    && !terminal
                    && pending_question_at(msg_store, index)
                {
                    return;
                }
                let entry = tool_state.to_normalized_entry(worktree_path);
                if let Some(index) = tool_state.index {
                    replace_normalized_entry(msg_store, index, entry);
                } else {
                    let index = add_normalized_entry(msg_store, &self.entry_index, entry);
                    tool_state.index = Some(index);
                }
            }
            Part::Other => {}
        }
    }

    fn handle_approval_response(
        &mut self,
        tool_call_id: &str,
        status: ApprovalStatus,
        worktree_path: &Path,
        msg_store: &Arc<MsgStore>,
    ) {
        self.approvals
            .insert(tool_call_id.to_string(), status.clone());

        if let ApprovalStatus::Denied { reason } = &status {
            let tool_name = self
                .tool_states
                .get(tool_call_id)
                .map(|t| t.tool_name().to_string())
                .unwrap_or_else(|| "tool".to_string());

            let idx = self.entry_index.next();
            self.add_normalized_entry_with_index(
                idx,
                NormalizedEntry {
                    timestamp: None,
                    entry_type: NormalizedEntryType::UserFeedback {
                        denied_tool: tool_name,
                    },
                    content: reason
                        .as_deref()
                        .map(str::trim)
                        .filter(|r| !r.is_empty())
                        .unwrap_or("User denied this tool use request")
                        .to_string(),
                    metadata: None,
                },
            );
        }

        let Some(tool_state) = self.tool_states.get_mut(tool_call_id) else {
            return;
        };

        tool_state.set_approval(status);

        let Some(index) = tool_state.index else {
            return;
        };

        replace_normalized_entry(
            msg_store,
            index,
            tool_state.to_normalized_entry(worktree_path),
        );
    }

    fn handle_permission_asked(
        &mut self,
        event: PermissionAskedEvent,
        worktree_path: &Path,
        msg_store: &Arc<MsgStore>,
    ) {
        let Some(tool) = event.tool else {
            self.add_normalized_entry(system_message(format!(
                "OpenCode permission requested: {}",
                event.permission
            )));
            return;
        };

        let call_id = tool.call_id.trim();
        if call_id.is_empty() {
            return;
        }

        let tool_state = self
            .tool_states
            .entry(call_id.to_string())
            .or_insert_with(|| ToolCallState::new(call_id.to_string()));

        // `permission` is an approval category (e.g. "edit", "bash"), not necessarily the tool
        // name ("write" vs "edit"). Only fall back to it when we haven't seen a tool name yet.
        if tool_state.tool_name() == "tool" {
            tool_state.set_tool_name(event.permission.clone());
        }

        // `permission.asked` can carry richer metadata than the initial tool part updates (e.g.
        // diffs for file edits). Store that data so users can review it before approving.
        if tool_state.other_metadata().is_none() && !event.metadata.is_null() {
            tool_state.set_other_metadata(event.metadata.clone());
        }

        if tool_state.file_edit_file_path().is_none() {
            if let Some(path) = extract_file_path_from_permission_metadata(&event.metadata) {
                tool_state.set_file_edit_file_path(path.to_string());
            } else if let Some(pattern) = event
                .patterns
                .iter()
                .find(|p| !p.trim().is_empty() && !p.contains('*') && !p.contains('?'))
            {
                tool_state.set_file_edit_file_path(pattern.trim().to_string());
            }
        }

        if let Some(diff) = extract_diff_from_metadata(&event.metadata)
            && !diff.trim().is_empty()
        {
            let should_update = match tool_state.file_edit_unified_diff() {
                None => true,
                Some(existing) => diff.len() > existing.len(),
            };
            if should_update {
                tool_state.set_file_edit_unified_diff(diff.to_string());
            }
        }

        let entry = tool_state.to_normalized_entry(worktree_path);
        if let Some(index) = tool_state.index {
            replace_normalized_entry(msg_store, index, entry);
        } else {
            let index = add_normalized_entry(msg_store, &self.entry_index, entry);
            tool_state.index = Some(index);
        }
    }

    fn add_normalized_entry(&mut self, entry: NormalizedEntry) -> usize {
        add_normalized_entry(&self.msg_store, &self.entry_index, entry)
    }

    fn add_normalized_entry_with_index(&mut self, index: usize, entry: NormalizedEntry) {
        self.msg_store
            .push_patch(crate::logs::utils::ConversationPatch::add_normalized_entry(
                index, entry,
            ));
    }
}

fn update_streaming_text(
    entry_index: &EntryIndexProvider,
    text: &str,
    entry_type: NormalizedEntryType,
    message_id: &str,
    map: &mut HashMap<String, StreamingText>,
    msg_store: &Arc<MsgStore>,
    mode: UpdateMode,
) {
    if text.is_empty() {
        return;
    }

    let is_new = !map.contains_key(message_id);

    if is_new && text == "\n" {
        return;
    }

    let state = map
        .entry(message_id.to_string())
        .or_insert_with(|| StreamingText {
            index: entry_index.next(),
            content: String::new(),
        });

    match mode {
        UpdateMode::Append => state.content.push_str(text),
        UpdateMode::Set => state.content = text.to_string(),
    }

    let entry = NormalizedEntry {
        timestamp: None,
        entry_type,
        content: state.content.clone(),
        metadata: None,
    };
    upsert_normalized_entry(msg_store, state.index, entry, is_new);
}

#[derive(Debug, Clone)]
struct ToolCallState {
    index: Option<usize>,
    call_id: String,
    tool_name: String,
    state: ToolStateStatus,
    title: Option<String>,
    approval: Option<ApprovalStatus>,
    data: ToolData,
}

#[derive(Debug, Clone, Default)]
enum ToolData {
    #[default]
    Unknown,
    Bash {
        command: Option<String>,
        output: Option<String>,
        error: Option<String>,
        exit_code: Option<i32>,
    },
    Read {
        file_path: Option<String>,
    },
    FileEdit {
        kind: FileEditKind,
        file_path: Option<String>,
        write_content: Option<String>,
        unified_diff: Option<String>,
    },
    WebFetch {
        url: Option<String>,
    },
    Search {
        query: Option<String>,
    },
    Todo {
        operation: TodoOperation,
        todos: Vec<TodoItem>,
    },
    Task {
        description: Option<String>,
    },
    Other {
        input: Option<Value>,
        metadata: Option<Value>,
        output: Option<String>,
        error: Option<String>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum FileEditKind {
    #[default]
    Edit,
    Write,
    MultiEdit,
}

#[derive(Debug, Clone, Copy, Default)]
enum TodoOperation {
    Read,
    #[default]
    Write,
}

impl ToolCallState {
    fn new(call_id: String) -> Self {
        Self {
            index: None,
            call_id,
            tool_name: "tool".to_string(),
            state: ToolStateStatus::Unknown,
            title: None,
            approval: None,
            data: ToolData::Other {
                input: None,
                metadata: None,
                output: None,
                error: None,
            },
        }
    }

    fn tool_name(&self) -> &str {
        &self.tool_name
    }

    fn set_tool_name(&mut self, name: String) {
        if name.trim().is_empty() {
            return;
        }
        self.tool_name = name;
        self.maybe_promote();
    }

    fn set_approval_if_missing(&mut self, approval: Option<ApprovalStatus>) {
        if self.approval.is_none() {
            self.approval = approval;
        }
    }

    fn set_approval(&mut self, approval: ApprovalStatus) {
        self.approval = Some(approval);
    }

    fn tool_status(&self) -> ToolStatus {
        if let Some(ApprovalStatus::Denied { reason }) = &self.approval {
            return ToolStatus::Denied {
                reason: reason.clone(),
            };
        }
        if matches!(self.approval, Some(ApprovalStatus::TimedOut)) {
            return ToolStatus::TimedOut;
        }
        match self.state {
            ToolStateStatus::Completed => ToolStatus::Success,
            ToolStateStatus::Error => ToolStatus::Failed,
            _ => ToolStatus::Created,
        }
    }

    fn update_from_part(&mut self, part: ToolPart) {
        self.set_tool_name(part.tool.clone());

        let (input, output, metadata, error) = match &part.state {
            ToolStateUpdate::Pending { input } => {
                self.state = ToolStateStatus::Pending;
                (input.clone(), None, None, None)
            }
            ToolStateUpdate::Running {
                input,
                title,
                metadata,
            } => {
                self.state = ToolStateStatus::Running;
                if let Some(t) = title.as_ref().filter(|t| !t.trim().is_empty()) {
                    self.title = Some(t.clone());
                }
                (input.clone(), None, metadata.clone(), None)
            }
            ToolStateUpdate::Completed {
                input,
                output,
                title,
                metadata,
            } => {
                self.state = ToolStateStatus::Completed;
                if let Some(t) = title.as_ref().filter(|t| !t.trim().is_empty()) {
                    self.title = Some(t.clone());
                }
                (input.clone(), output.clone(), metadata.clone(), None)
            }
            ToolStateUpdate::Error {
                input,
                error,
                metadata,
            } => {
                self.state = ToolStateStatus::Error;
                let err = error.clone().filter(|e| !e.trim().is_empty());
                (input.clone(), None, metadata.clone(), err)
            }
            ToolStateUpdate::Unknown => (None, None, None, None),
        };

        self.apply_tool_data(input, output, metadata, error);
    }

    fn apply_tool_data(
        &mut self,
        input: Option<Value>,
        output: Option<String>,
        metadata: Option<Value>,
        error: Option<String>,
    ) {
        match &mut self.data {
            ToolData::Bash {
                command,
                output: out,
                error: err,
                exit_code,
            } => {
                if let Some(v) = input.and_then(|v| serde_json::from_value::<BashInput>(v).ok()) {
                    *command = Some(v.command);
                }
                if let Some(o) = output {
                    *out = Some(o);
                    *err = None;
                }
                if let Some(e) = error {
                    *err = Some(e);
                }
                if let Some(m) = metadata {
                    *exit_code = m.get("exit").and_then(Value::as_i64).map(|c| c as i32);
                }
            }
            ToolData::Read { file_path } => {
                if let Some(v) = input.and_then(|v| serde_json::from_value::<FilePathInput>(v).ok())
                {
                    *file_path = Some(v.file_path);
                }
            }
            ToolData::FileEdit {
                kind,
                file_path,
                write_content,
                unified_diff,
            } => {
                if let Some(inp) = input {
                    match kind {
                        FileEditKind::Write => {
                            if let Ok(v) = serde_json::from_value::<WriteInput>(inp) {
                                *file_path = Some(v.file_path);
                                *write_content = Some(v.content);
                            }
                        }
                        FileEditKind::Edit | FileEditKind::MultiEdit => {
                            if let Ok(v) = serde_json::from_value::<FilePathInput>(inp) {
                                *file_path = Some(v.file_path);
                            }
                        }
                    }
                }
                if matches!(kind, FileEditKind::Edit | FileEditKind::MultiEdit)
                    && let Some(m) = metadata
                    && let Some(d) = extract_diff_from_metadata(&m)
                {
                    *unified_diff = Some(d.to_string());
                }
            }
            ToolData::WebFetch { url } => {
                if let Some(u) =
                    input.and_then(|v| v.get("url").and_then(Value::as_str).map(str::to_string))
                {
                    *url = Some(u);
                }
            }
            ToolData::Search { query } => {
                if let Some(inp) = input {
                    *query = inp
                        .get("query")
                        .and_then(Value::as_str)
                        .or_else(|| inp.get("pattern").and_then(Value::as_str))
                        .map(str::to_string);
                }
            }
            ToolData::Todo { operation, todos } => {
                let source = match operation {
                    TodoOperation::Write => input,
                    TodoOperation::Read => metadata,
                };
                if let Some(v) =
                    source.and_then(|v| serde_json::from_value::<TodosContainer>(v).ok())
                {
                    *todos = v.todos;
                }
            }
            ToolData::Task { description } => {
                if let Some(d) = input.and_then(|v| {
                    v.get("description")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                }) {
                    *description = Some(d);
                }
            }
            ToolData::Unknown => {
                // Upgrade Unknown to Other when we receive tool data
                self.data = ToolData::Other {
                    input: None,
                    metadata: None,
                    output: None,
                    error: None,
                };
                self.apply_tool_data(input, output, metadata, error);
            }
            ToolData::Other {
                input: inp,
                metadata: meta,
                output: out,
                error: err,
            } => {
                if let Some(i) = input {
                    *inp = Some(i);
                }
                if let Some(m) = metadata {
                    *meta = Some(m);
                }
                if let Some(o) = output {
                    *out = Some(o);
                    *err = None;
                }
                if let Some(e) = error {
                    *err = Some(e);
                }
            }
        }
    }

    /// Promote from generic/unknown to a specific tool type when tool name is recognized.
    fn maybe_promote(&mut self) {
        let (inp, meta, out, err) = match &self.data {
            ToolData::Other {
                input,
                metadata,
                output,
                error,
            } => (
                input.clone(),
                metadata.clone(),
                output.clone(),
                error.clone(),
            ),
            ToolData::Unknown => (None, None, None, None),
            _ => return, // Already promoted
        };

        self.data = match self.tool_name.as_str() {
            "bash" => ToolData::Bash {
                command: None,
                output: out.clone(),
                error: err.clone(),
                exit_code: None,
            },
            "read" => ToolData::Read { file_path: None },
            "edit" | "write" | "multiedit" => ToolData::FileEdit {
                kind: match self.tool_name.as_str() {
                    "write" => FileEditKind::Write,
                    "multiedit" => FileEditKind::MultiEdit,
                    _ => FileEditKind::Edit,
                },
                file_path: None,
                write_content: None,
                unified_diff: None,
            },
            "webfetch" => ToolData::WebFetch { url: None },
            "websearch" | "codesearch" | "grep" | "glob" => ToolData::Search { query: None },
            "todoread" | "todowrite" => ToolData::Todo {
                operation: if self.tool_name == "todoread" {
                    TodoOperation::Read
                } else {
                    TodoOperation::Write
                },
                todos: vec![],
            },
            "task" => ToolData::Task { description: None },
            _ => return,
        };

        // Re-apply the data we had (only needed for non-Bash tools as Bash already has out/err)
        self.apply_tool_data(inp, out, meta, err);
    }

    fn to_normalized_entry(&self, worktree_path: &Path) -> NormalizedEntry {
        let action_type = self.build_action_type(worktree_path);
        let content = self.build_content(&action_type);
        NormalizedEntry {
            timestamp: None,
            entry_type: NormalizedEntryType::ToolUse {
                tool_name: self.tool_name.clone(),
                action_type,
                status: self.tool_status(),
            },
            content,
            metadata: serde_json::to_value(ToolCallMetadata {
                tool_call_id: self.call_id.clone(),
            })
            .ok(),
        }
    }

    fn build_action_type(&self, worktree_path: &Path) -> ActionType {
        match &self.data {
            ToolData::Bash {
                command,
                output,
                error,
                exit_code,
            } => ActionType::CommandRun {
                command: command.clone().unwrap_or_default(),
                result: Some(CommandRunResult {
                    exit_status: exit_code.map(|code| CommandExitStatus::ExitCode { code }),
                    output: output.as_deref().or(error.as_deref()).map(str::to_string),
                }),
            },
            ToolData::Read { file_path } => ActionType::FileRead {
                path: file_path
                    .as_deref()
                    .map(|p| make_relative_path(p, worktree_path))
                    .unwrap_or_default(),
            },
            ToolData::FileEdit {
                kind,
                file_path,
                write_content,
                unified_diff,
            } => {
                let path = file_path
                    .as_deref()
                    .map(|p| make_relative_path(p, worktree_path))
                    .unwrap_or_default();
                let changes = match kind {
                    FileEditKind::Write => write_content
                        .as_ref()
                        .filter(|s| !s.is_empty())
                        .map(|c| vec![FileChange::Write { content: c.clone() }])
                        .unwrap_or_default(),
                    FileEditKind::Edit | FileEditKind::MultiEdit => unified_diff
                        .as_ref()
                        .map(|d| {
                            vec![FileChange::Edit {
                                unified_diff: workspace_utils::diff::normalize_unified_diff(
                                    &path, d,
                                ),
                                has_line_numbers: true,
                            }]
                        })
                        .unwrap_or_default(),
                };
                ActionType::FileEdit { path, changes }
            }
            ToolData::WebFetch { url } => ActionType::WebFetch {
                url: url.clone().unwrap_or_default(),
            },
            ToolData::Search { query } => ActionType::Search {
                query: query.clone().unwrap_or_default(),
            },
            ToolData::Todo { operation, todos } => ActionType::TodoManagement {
                todos: todos.clone(),
                operation: match operation {
                    TodoOperation::Read => "read",
                    TodoOperation::Write => "write",
                }
                .to_string(),
            },
            ToolData::Task { description } => ActionType::TaskCreate {
                description: description.clone().unwrap_or_default(),
                subagent_type: None,
                result: None,
            },
            ToolData::Unknown => ActionType::Tool {
                tool_name: self.tool_name.clone(),
                arguments: None,
                result: None,
            },
            ToolData::Other {
                input,
                output,
                error,
                ..
            } if is_question_tool(&self.tool_name) => {
                let questions = input
                    .as_ref()
                    .map(parse_opencode_questions)
                    .unwrap_or_default();
                if questions.is_empty() {
                    ActionType::Tool {
                        tool_name: self.tool_name.clone(),
                        arguments: input.clone(),
                        result: output
                            .as_deref()
                            .or(error.as_deref())
                            .map(|o| ToolResult::markdown(o.to_string())),
                    }
                } else {
                    ActionType::UserQuestion { questions }
                }
            }
            ToolData::Other {
                input,
                output,
                error,
                ..
            } => ActionType::Tool {
                tool_name: self.tool_name.clone(),
                arguments: input
                    .as_ref()
                    .and_then(|v| v.as_object().map(|_| v.clone())),
                result: output
                    .as_deref()
                    .or(error.as_deref())
                    .map(|o| ToolResult::markdown(o.to_string())),
            },
        }
    }

    fn build_content(&self, action_type: &ActionType) -> String {
        let content = match action_type {
            ActionType::CommandRun { command, .. } => command.clone(),
            ActionType::FileRead { path } => path.clone(),
            ActionType::FileEdit { path, .. } => path.clone(),
            ActionType::Search { query } => query.clone(),
            ActionType::WebFetch { url } => url.clone(),
            ActionType::TodoManagement { .. } => "TODO list updated".to_string(),
            _ => String::new(),
        }
        .trim()
        .to_string();

        if !content.is_empty() {
            content
        } else {
            self.title.as_deref().unwrap_or(&self.tool_name).to_string()
        }
    }

    /// Access to metadata for permission.asked handling
    fn other_metadata(&self) -> Option<&Value> {
        match &self.data {
            ToolData::Other { metadata, .. } => metadata.as_ref(),
            _ => None,
        }
    }

    fn set_other_metadata(&mut self, meta: Value) {
        if let ToolData::Other { metadata, .. } = &mut self.data {
            *metadata = Some(meta);
        }
    }

    fn file_edit_file_path(&self) -> Option<&str> {
        match &self.data {
            ToolData::FileEdit { file_path, .. } => file_path.as_deref(),
            _ => None,
        }
    }

    fn set_file_edit_file_path(&mut self, path: String) {
        if let ToolData::FileEdit { file_path, .. } = &mut self.data {
            *file_path = Some(path);
        }
    }

    fn file_edit_unified_diff(&self) -> Option<&str> {
        match &self.data {
            ToolData::FileEdit { unified_diff, .. } => unified_diff.as_deref(),
            _ => None,
        }
    }

    fn set_file_edit_unified_diff(&mut self, diff: String) {
        if let ToolData::FileEdit { unified_diff, .. } = &mut self.data {
            *unified_diff = Some(diff);
        }
    }
}

#[derive(Debug, Deserialize)]
struct BashInput {
    command: String,
}

#[derive(Debug, Deserialize)]
struct FilePathInput {
    #[serde(rename = "filePath")]
    file_path: String,
}

#[derive(Debug, Deserialize)]
struct WriteInput {
    #[serde(rename = "filePath")]
    file_path: String,
    content: String,
}

#[derive(Debug, Deserialize)]
struct TodosContainer {
    #[serde(default)]
    todos: Vec<TodoItem>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ToolStateStatus {
    Pending,
    Running,
    Completed,
    Error,
    Unknown,
}

fn is_question_tool(name: &str) -> bool {
    name == "question" || name.ends_with("ask_user_question")
}

/// Latest patch for `index`, if it is still a pinned question card.
fn pending_question_at(store: &MsgStore, index: usize) -> bool {
    store
        .get_history()
        .iter()
        .rev()
        .find_map(|msg| {
            let LogMsg::JsonPatch(patch) = msg else {
                return None;
            };
            let (idx, entry) = extract_normalized_entry_from_patch(patch)?;
            if idx != index {
                return None;
            }
            Some(matches!(
                entry.entry_type,
                NormalizedEntryType::ToolUse {
                    action_type: ActionType::UserQuestion { .. },
                    status: ToolStatus::PendingApproval { .. },
                    ..
                }
            ))
        })
        .unwrap_or(false)
}

fn make_relative_path(path: &str, worktree_path: &Path) -> String {
    make_path_relative(path, &worktree_path.to_string_lossy())
}

fn fingerprint_todos(todos: &[SdkTodo]) -> String {
    let mut parts = todos
        .iter()
        .map(|t| format!("{}:{}:{}:{}", t.id, t.status, t.priority, t.content))
        .collect::<Vec<_>>();
    parts.sort();
    parts.join("|")
}

fn extract_diff_from_metadata(metadata: &Value) -> Option<&str> {
    metadata.get("diff").and_then(Value::as_str).or_else(|| {
        metadata
            .get("results")
            .and_then(Value::as_array)
            .and_then(|results| results.last())
            .and_then(|last| last.get("diff"))
            .and_then(Value::as_str)
    })
}

fn extract_file_path_from_permission_metadata(metadata: &Value) -> Option<&str> {
    let candidate = metadata
        .get("filePath")
        .and_then(Value::as_str)
        .or_else(|| metadata.get("filepath").and_then(Value::as_str))
        .or_else(|| metadata.get("path").and_then(Value::as_str))
        .or_else(|| metadata.get("file").and_then(Value::as_str))?;

    let trimmed = candidate.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}

#[cfg(test)]
mod tests {
    use workspace_utils::log_msg::LogMsg;

    use super::*;
    use crate::logs::utils::patch::extract_normalized_entry_from_patch;

    fn test_state() -> (LogState, Arc<MsgStore>, std::path::PathBuf) {
        let msg_store = Arc::new(MsgStore::new());
        let entry_index = EntryIndexProvider::test_new();
        let state = LogState::new(entry_index, msg_store.clone());
        (state, msg_store, std::path::PathBuf::from("/tmp/wt"))
    }

    fn entries(msg_store: &MsgStore) -> Vec<NormalizedEntry> {
        msg_store
            .get_history()
            .into_iter()
            .filter_map(|msg| match msg {
                LogMsg::JsonPatch(patch) => {
                    extract_normalized_entry_from_patch(&patch).map(|(_, e)| e)
                }
                _ => None,
            })
            .collect()
    }

    fn sdk_event(type_: &str, properties: Value) -> Value {
        serde_json::json!({
            "type": type_,
            "properties": properties,
        })
    }

    #[test]
    fn test_message_part_delta_appends_assistant_text() {
        let (mut state, msg_store, wt) = test_state();

        state.handle_sdk_event(
            &sdk_event(
                "message.updated",
                serde_json::json!({
                    "info": {
                        "id": "msg_1",
                        "role": "assistant",
                        "providerID": "xai",
                        "modelID": "grok-4.5"
                    }
                }),
            ),
            &wt,
            &msg_store,
        );

        state.handle_sdk_event(
            &sdk_event(
                "message.part.delta",
                serde_json::json!({
                    "sessionID": "ses_1",
                    "messageID": "msg_1",
                    "partID": "prt_1",
                    "field": "text",
                    "delta": "Hel"
                }),
            ),
            &wt,
            &msg_store,
        );
        state.handle_sdk_event(
            &sdk_event(
                "message.part.delta",
                serde_json::json!({
                    "sessionID": "ses_1",
                    "messageID": "msg_1",
                    "partID": "prt_1",
                    "field": "text",
                    "delta": "lo"
                }),
            ),
            &wt,
            &msg_store,
        );

        let entries = entries(&msg_store);
        let assistant: Vec<_> = entries
            .iter()
            .filter(|e| matches!(e.entry_type, NormalizedEntryType::AssistantMessage))
            .collect();
        assert_eq!(assistant.len(), 2); // add + replace (upsert)
        assert_eq!(assistant.last().unwrap().content, "Hello");
        assert!(
            !entries.iter().any(|e| e.content.contains("Unrecognized")),
            "delta events must not surface as unrecognized system messages"
        );
    }

    #[test]
    fn test_unknown_event_type_announced_once() {
        let (mut state, msg_store, wt) = test_state();
        let event = sdk_event("telemetry.ping", serde_json::json!({ "n": 1 }));

        state.handle_sdk_event(&event, &wt, &msg_store);
        state.handle_sdk_event(
            &sdk_event("telemetry.ping", serde_json::json!({ "n": 2 })),
            &wt,
            &msg_store,
        );
        state.handle_sdk_event(
            &sdk_event("other.noise", serde_json::json!({})),
            &wt,
            &msg_store,
        );

        let entries = entries(&msg_store);
        assert_eq!(entries.len(), 2);
        assert!(entries[0].content.contains("`telemetry.ping`"));
        assert!(entries[0].content.contains("suppressed"));
        assert!(!entries[0].content.contains("\"n\":"));
        assert!(entries[1].content.contains("`other.noise`"));
    }

    #[test]
    fn test_malformed_sdk_event_produces_no_entries() {
        let (mut state, msg_store, wt) = test_state();
        state.handle_sdk_event(
            &serde_json::json!({ "not": "an envelope" }),
            &wt,
            &msg_store,
        );
        assert!(entries(&msg_store).is_empty());
    }

    #[test]
    fn test_sdk_event_parse_message_part_delta() {
        let raw = sdk_event(
            "message.part.delta",
            serde_json::json!({
                "sessionID": "ses_1",
                "messageID": "msg_1",
                "partID": "prt_1",
                "field": "text",
                "delta": "4"
            }),
        );
        let parsed = SdkEvent::parse(&raw).expect("parse");
        match parsed {
            SdkEvent::MessagePartDelta(e) => {
                assert_eq!(e.message_id, "msg_1");
                assert_eq!(e.delta, "4");
                assert_eq!(e.field.as_deref(), Some("text"));
            }
            other => panic!("expected MessagePartDelta, got {other:?}"),
        }
    }

    #[test]
    fn question_asked_is_not_an_unknown_event() {
        let (mut state, msg_store, wt) = test_state();
        state.handle_sdk_event(
            &sdk_event(
                "question.asked",
                serde_json::json!({
                    "id": "que_1",
                    "sessionID": "ses_1",
                    "questions": [{
                        "header": "Auth",
                        "question": "Which auth?",
                        "options": [{"label": "JWT", "description": "tokens"}]
                    }]
                }),
            ),
            &wt,
            &msg_store,
        );
        let texts: Vec<String> = entries(&msg_store).into_iter().map(|e| e.content).collect();
        assert!(
            texts.iter().all(|t| !t.contains("unknown event type")),
            "{texts:?}"
        );
    }

    #[test]
    fn running_tool_update_does_not_clobber_a_pending_question() {
        let (mut state, msg_store, wt) = test_state();
        let part = |status: &str| {
            sdk_event(
                "message.part.updated",
                serde_json::json!({
                    "part": {
                        "type": "tool",
                        "messageID": "msg_1",
                        "callID": "call_1",
                        "tool": "question",
                        "state": {
                            "status": status,
                            "input": {
                                "questions": [{
                                    "header": "Auth",
                                    "question": "Which auth?",
                                    "options": [{"label": "JWT"}]
                                }]
                            }
                        }
                    }
                }),
            )
        };

        state.handle_sdk_event(&part("pending"), &wt, &msg_store);
        let before = entries(&msg_store);
        assert_eq!(before.len(), 1);
        let index = 0;
        let now = chrono::Utc::now();
        let pinned = NormalizedEntry {
            timestamp: None,
            entry_type: NormalizedEntryType::ToolUse {
                tool_name: "question".to_string(),
                action_type: ActionType::UserQuestion {
                    questions: parse_opencode_questions(&serde_json::json!({
                        "questions": [{
                            "header": "Auth",
                            "question": "Which auth?",
                            "options": [{"label": "JWT"}]
                        }]
                    })),
                },
                status: ToolStatus::PendingApproval {
                    approval_id: "appr_1".to_string(),
                    requested_at: now,
                    timeout_at: now,
                },
            },
            content: "Auth".to_string(),
            metadata: None,
        };
        msg_store.push_patch(crate::logs::utils::patch::ConversationPatch::replace(
            index, pinned,
        ));

        state.handle_sdk_event(&part("running"), &wt, &msg_store);

        let latest = entries(&msg_store).into_iter().last().expect("entry");
        match latest.entry_type {
            NormalizedEntryType::ToolUse {
                action_type: ActionType::UserQuestion { .. },
                status: ToolStatus::PendingApproval { approval_id, .. },
                ..
            } => assert_eq!(approval_id, "appr_1"),
            other => panic!("pending question was clobbered: {other:?}"),
        }
    }

    // -----------------------------------------------------------------------
    // Whole-log tests: raw executor lines through `normalize_logs`.
    // -----------------------------------------------------------------------

    use serde_json::json;

    use crate::logs::utils::test_support::{NormalizedRun, entry_kind, run_normalizer};

    const WT: &str = "/tmp/wt";
    const SESSION: &str = "ses_01";

    async fn run<S: AsRef<str>>(lines: &[S]) -> NormalizedRun {
        run_normalizer(lines, |store| normalize_logs(store, Path::new(WT))).await
    }

    /// One executor log line carrying an SDK event.
    fn sdk(type_: &str, properties: Value) -> String {
        json!({ "type": "sdk_event", "event": { "type": type_, "properties": properties } })
            .to_string()
    }

    fn assistant(id: &str) -> String {
        sdk(
            "message.updated",
            json!({ "info": { "id": id, "sessionID": SESSION, "role": "assistant" } }),
        )
    }

    fn user(id: &str) -> String {
        sdk(
            "message.updated",
            json!({ "info": { "id": id, "sessionID": SESSION, "role": "user" } }),
        )
    }

    fn text_part(kind: &str, message_id: &str, text: &str, delta: Option<&str>) -> String {
        let mut props = json!({
            "part": { "type": kind, "id": "prt_x", "sessionID": SESSION, "messageID": message_id, "text": text }
        });
        if let Some(delta) = delta {
            props["delta"] = json!(delta);
        }
        sdk("message.part.updated", props)
    }

    fn delta(message_id: &str, field: Option<&str>, text: &str) -> String {
        let mut props = json!({ "sessionID": SESSION, "messageID": message_id, "delta": text });
        if let Some(field) = field {
            props["field"] = json!(field);
        }
        sdk("message.part.delta", props)
    }

    fn tool(call_id: &str, name: &str, state: Value) -> String {
        sdk(
            "message.part.updated",
            json!({
                "part": {
                    "type": "tool", "id": format!("prt_{call_id}"), "sessionID": SESSION,
                    "messageID": "msg_a1", "callID": call_id, "tool": name, "state": state
                }
            }),
        )
    }

    fn permission(
        call_id: Option<&str>,
        permission: &str,
        patterns: &[&str],
        metadata: Value,
    ) -> String {
        let mut props = json!({
            "id": "per_1", "sessionID": SESSION, "permission": permission,
            "patterns": patterns, "metadata": metadata,
        });
        if let Some(call_id) = call_id {
            props["tool"] = json!({ "messageID": "msg_a1", "callID": call_id });
        }
        sdk("permission.asked", props)
    }

    fn approval(call_id: &str, status: Value) -> String {
        json!({ "type": "approval_response", "tool_call_id": call_id, "status": status })
            .to_string()
    }

    fn only_tool(run: &NormalizedRun) -> (String, ActionType, ToolStatus, String) {
        let tools = run.of_type("tool_use");
        assert_eq!(tools.len(), 1, "{:?}", run.entries);
        tool_parts(tools[0])
    }

    fn tool_parts(entry: &NormalizedEntry) -> (String, ActionType, ToolStatus, String) {
        match &entry.entry_type {
            NormalizedEntryType::ToolUse {
                tool_name,
                action_type,
                status,
            } => (
                tool_name.clone(),
                action_type.clone(),
                status.clone(),
                entry.content.clone(),
            ),
            other => panic!("not a tool use: {other:?}"),
        }
    }

    fn call_id(entry: &NormalizedEntry) -> String {
        serde_json::from_value::<ToolCallMetadata>(entry.metadata.clone().expect("metadata"))
            .expect("tool call metadata")
            .tool_call_id
    }

    fn summary(run: &NormalizedRun) -> Vec<(String, String)> {
        run.entries
            .iter()
            .map(|e| (entry_kind(e), e.content.clone()))
            .collect()
    }

    /// A rename-and-test turn in the shape OpenCode 1.18 streams it: model
    /// line, streamed reasoning, read / edit / bash tools moving through
    /// pending -> running -> completed, a todo list updated in place, and a
    /// streamed final answer.
    #[tokio::test]
    async fn a_full_session_normalizes_to_one_entry_per_item() {
        let lines: Vec<&str> = include_str!("fixtures/session.jsonl").lines().collect();
        let run = run(&lines).await;

        assert_eq!(run.session_ids, vec![SESSION.to_string()]);
        assert_eq!(
            summary(&run),
            vec![
                (
                    "system_message".into(),
                    "model: claude-sonnet-4-5  provider: anthropic".into()
                ),
                ("thinking".into(), "Let me look at the code.".into()),
                ("tool_use".into(), "src/lib.rs".into()),
                ("tool_use".into(), "TODO list updated".into()),
                ("tool_use".into(), "src/lib.rs".into()),
                ("tool_use".into(), "cargo test".into()),
                (
                    "assistant_message".into(),
                    "Renamed `a` to `b`; tests pass.".into()
                ),
                (
                    "token_usage_info".into(),
                    "Tokens used: 2000 / Context window: 200000".into()
                ),
            ]
        );

        let (name, action, status, _) = tool_parts(&run.entries[2]);
        assert_eq!(name, "read");
        assert!(matches!(action, ActionType::FileRead { ref path } if path == "src/lib.rs"));
        assert_eq!(status, ToolStatus::Success);
        assert_eq!(call_id(&run.entries[2]), "call_read");
        // pending, running, completed: one entry replaced in place.
        assert_eq!(run.versions[&2].len(), 3);

        // The second, identical `todo.updated` is dropped; the changed one
        // replaces the entry rather than adding another.
        assert_eq!(run.versions[&3].len(), 2);
        match tool_parts(&run.entries[3]).1 {
            ActionType::TodoManagement { todos, operation } => {
                assert_eq!(operation, "update");
                let got: Vec<_> = todos
                    .iter()
                    .map(|t| (t.content.as_str(), t.status.as_str(), t.priority.as_deref()))
                    .collect();
                assert_eq!(
                    got,
                    vec![
                        ("Read the code", "completed", Some("high")),
                        ("Rename a to b", "completed", Some("medium")),
                    ]
                );
            }
            other => panic!("expected todo management, got {other:?}"),
        }

        match tool_parts(&run.entries[4]) {
            (name, ActionType::FileEdit { path, changes }, ToolStatus::Success, _) => {
                assert_eq!(name, "edit");
                assert_eq!(path, "src/lib.rs");
                assert_eq!(changes.len(), 1);
                match &changes[0] {
                    FileChange::Edit {
                        unified_diff,
                        has_line_numbers,
                    } => {
                        assert!(has_line_numbers);
                        assert!(unified_diff.contains("-pub fn a() {}"), "{unified_diff}");
                        assert!(unified_diff.contains("+pub fn b() {}"), "{unified_diff}");
                    }
                    other => panic!("expected an edit, got {other:?}"),
                }
            }
            other => panic!("unexpected edit entry {other:?}"),
        }

        match tool_parts(&run.entries[5]) {
            (name, ActionType::CommandRun { command, result }, ToolStatus::Success, _) => {
                assert_eq!(name, "bash");
                assert_eq!(command, "cargo test");
                let result = result.expect("result");
                assert!(matches!(
                    result.exit_status,
                    Some(CommandExitStatus::ExitCode { code: 0 })
                ));
                assert_eq!(result.output.as_deref(), Some("test result: ok. 3 passed"));
            }
            other => panic!("unexpected bash entry {other:?}"),
        }

        // The user's own prompt text never shows up as an assistant message.
        assert!(
            run.entries
                .iter()
                .all(|e| !e.content.contains("Rename a to b")
                    || matches!(e.entry_type, NormalizedEntryType::ToolUse { .. })),
        );
    }

    #[tokio::test]
    async fn executor_side_events_map_to_their_own_entries() {
        let run = run(&[
            json!({ "type": "startup_log", "message": "booting" }).to_string(),
            json!({ "type": "session_start", "session_id": "ses_first" }).to_string(),
            json!({ "type": "session_start", "session_id": "ses_second" }).to_string(),
            json!({ "type": "slash_command_result", "message": "## Commands" }).to_string(),
            json!({ "type": "system_message", "content": "Please commit your changes" })
                .to_string(),
            json!({ "type": "error", "message": "OpenCode executor error: boom" }).to_string(),
            "   ".to_string(),
            "npm warn deprecated something".to_string(),
            json!({ "type": "done" }).to_string(),
        ])
        .await;

        assert_eq!(run.session_ids, vec!["ses_first".to_string()]);
        assert_eq!(
            summary(&run),
            vec![
                ("assistant_message".into(), "## Commands".into()),
                ("system_message".into(), "Please commit your changes".into()),
                (
                    "error_message".into(),
                    "OpenCode executor error: boom".into()
                ),
                (
                    "system_message".into(),
                    "npm warn deprecated something".into()
                ),
            ]
        );
        assert!(matches!(
            run.entries[2].entry_type,
            NormalizedEntryType::ErrorMessage {
                error_type: NormalizedEntryError::Other
            }
        ));
    }

    #[tokio::test]
    async fn session_errors_distinguish_auth_failures() {
        let run = run(&[
            sdk(
                "session.error",
                json!({ "sessionID": SESSION, "error": {
                    "name": "ProviderAuthError",
                    "data": { "providerID": "anthropic", "message": "No API key for anthropic" }
                }}),
            ),
            sdk(
                "session.error",
                json!({ "sessionID": SESSION, "error": { "name": "ProviderAuthError", "data": {} } }),
            ),
            sdk(
                "session.error",
                json!({ "sessionID": SESSION, "error": { "name": "APIError", "data": { "message": "overloaded" } } }),
            ),
            sdk("session.error", json!({ "sessionID": SESSION })),
        ])
        .await;

        let got: Vec<_> = run
            .entries
            .iter()
            .map(|e| match &e.entry_type {
                NormalizedEntryType::ErrorMessage { error_type } => {
                    (error_type.clone(), e.content.clone())
                }
                other => panic!("expected error, got {other:?}"),
            })
            .collect();
        assert_eq!(
            got[0],
            (
                NormalizedEntryError::SetupRequired,
                "No API key for anthropic".into()
            )
        );
        // Auth error without a message falls back to the raw payload.
        assert_eq!(got[1].0, NormalizedEntryError::SetupRequired);
        assert!(
            got[1].1.starts_with("OpenCode session error: {"),
            "{}",
            got[1].1
        );
        assert!(got[1].1.contains("ProviderAuthError"));
        assert_eq!(got[2].0, NormalizedEntryError::Other);
        assert!(
            got[2].1.contains("APIError") && got[2].1.contains("overloaded"),
            "{}",
            got[2].1
        );
        assert_eq!(
            got[3],
            (NormalizedEntryError::Other, "OpenCode session error".into())
        );
    }

    #[tokio::test]
    async fn retry_status_is_announced_once_per_attempt() {
        let retry = |attempt: u64, next: u64| {
            sdk(
                "session.status",
                json!({ "sessionID": SESSION, "status": {
                    "type": "retry", "attempt": attempt, "message": "rate limited", "next": next
                }}),
            )
        };
        let run = run(&[
            sdk(
                "session.status",
                json!({ "sessionID": SESSION, "status": { "type": "busy" } }),
            ),
            retry(1, 2000),
            retry(1, 2000),
            retry(2, 4000),
            sdk(
                "session.status",
                json!({ "sessionID": SESSION, "status": { "type": "weird" } }),
            ),
            sdk("session.compacted", json!({ "sessionID": SESSION })),
            sdk("permission.replied", json!({ "sessionID": SESSION })),
            sdk("message.removed", json!({})),
            sdk("message.part.removed", json!({})),
            sdk("command.executed", json!({})),
            sdk("session.diff", json!({})),
            sdk("tui.session.select", json!({})),
            sdk("question.replied", json!({})),
            sdk("question.rejected", json!({})),
        ])
        .await;

        assert_eq!(
            summary(&run),
            vec![
                (
                    "system_message".into(),
                    "OpenCode retry (attempt 1): rate limited (next in 2000ms)".into()
                ),
                (
                    "system_message".into(),
                    "OpenCode retry (attempt 2): rate limited (next in 4000ms)".into()
                ),
                ("system_message".into(), "Session compacted".into()),
            ]
        );
    }

    #[tokio::test]
    async fn model_line_is_emitted_once_and_reads_the_nested_model() {
        let run = run(&[
            // No model info yet: nothing to announce.
            assistant("msg_0"),
            sdk(
                "message.updated",
                json!({ "info": { "id": "msg_1", "role": "assistant",
                    "model": { "providerId": "xai", "modelId": "grok-4.5" },
                    "providerID": "ignored", "modelID": "ignored" } }),
            ),
            sdk(
                "message.updated",
                json!({ "info": { "id": "msg_2", "role": "assistant",
                    "providerID": "anthropic", "modelID": "claude-sonnet-4-5" } }),
            ),
            // Provider without a model is not enough either.
            sdk(
                "message.updated",
                json!({ "info": { "id": "msg_3", "role": "assistant", "providerID": "anthropic" } }),
            ),
        ])
        .await;
        assert_eq!(
            summary(&run),
            vec![(
                "system_message".into(),
                "model: grok-4.5  provider: xai".into()
            )]
        );
    }

    #[tokio::test]
    async fn streaming_text_rules() {
        let run = run(&[
            user("msg_u"),
            assistant("msg_a"),
            // Text deltas on the user's own message are the prompt echo.
            delta("msg_u", Some("text"), "my prompt"),
            // Text parts for messages whose role we never saw are dropped.
            text_part("text", "msg_unknown", "orphan", None),
            // A lone newline never opens an entry.
            delta("msg_a", None, "\n"),
            delta("msg_a", Some("text"), ""),
            // Fields we don't render are ignored.
            delta("msg_a", Some("snapshot"), "xyz"),
            // `field` defaults to text.
            delta("msg_a", None, "Hello"),
            // A part update with `delta` appends...
            text_part("text", "msg_a", "ignored full text", Some(", world")),
            // ...and one without replaces with the full text.
            text_part("text", "msg_a", "Hello, world!", None),
            // Reasoning via the `thinking` alias, then a full snapshot.
            delta("msg_a", Some("thinking"), "hmm"),
            text_part("reasoning", "msg_a", "ignored", Some(" ok")),
            delta("msg_r", Some("reasoning"), "second"),
            text_part("reasoning", "msg_r", "second thought", None),
            // Unknown part types are ignored.
            sdk(
                "message.part.updated",
                json!({ "part": { "type": "step-start", "messageID": "msg_a" } }),
            ),
        ])
        .await;

        assert_eq!(
            summary(&run),
            vec![
                ("assistant_message".into(), "Hello, world!".into()),
                ("thinking".into(), "hmm ok".into()),
                ("thinking".into(), "second thought".into()),
            ]
        );
        // Every update to the streamed message rewrites the same entry.
        assert_eq!(run.versions[&0].len(), 3);
    }

    #[tokio::test]
    async fn each_tool_kind_maps_to_its_action() {
        let done = |input: Value, output: &str, metadata: Value| json!({ "status": "completed", "input": input, "output": output, "metadata": metadata });
        let run = run(&[
            tool(
                "c_write",
                "write",
                done(json!({ "filePath": "/tmp/wt/new.txt", "content": "hello\n" }), "", json!({})),
            ),
            tool(
                "c_multi",
                "multiedit",
                done(
                    json!({ "filePath": "/tmp/wt/m.rs", "edits": [] }),
                    "",
                    json!({ "results": [
                        { "diff": "--- a\n+++ b\n@@ -1 +1 @@\n-first\n+FIRST\n" },
                        { "diff": "--- a\n+++ b\n@@ -2 +2 @@\n-second\n+SECOND\n" }
                    ]}),
                ),
            ),
            tool("c_fetch", "webfetch", done(json!({ "url": "https://example.com", "format": "markdown" }), "page", json!({}))),
            tool("c_grep", "grep", done(json!({ "pattern": "fn main", "path": "/tmp/wt" }), "1 match", json!({}))),
            tool("c_web", "websearch", done(json!({ "query": "rust axum" }), "results", json!({}))),
            tool(
                "c_todo_w",
                "todowrite",
                done(json!({ "todos": [{ "content": "a", "status": "pending", "priority": "low" }] }), "", json!({})),
            ),
            tool(
                "c_todo_r",
                "todoread",
                done(json!({}), "", json!({ "todos": [{ "content": "b", "status": "completed" }] })),
            ),
            tool("c_task", "task", done(json!({ "description": "Explore repo", "prompt": "..." }), "", json!({}))),
            tool(
                "c_mcp",
                "vibe_kanban_list_tasks",
                done(json!({ "project_id": "p1" }), "[]", json!({})),
            ),
            tool("c_scalar", "weird", done(json!("not an object"), "", json!({}))),
        ])
        .await;

        let tools: Vec<_> = run
            .of_type("tool_use")
            .into_iter()
            .map(tool_parts)
            .collect();
        assert_eq!(tools.len(), 10, "{:?}", run.entries);

        match &tools[0].1 {
            ActionType::FileEdit { path, changes } => {
                assert_eq!(path, "new.txt");
                assert!(
                    matches!(&changes[..], [FileChange::Write { content }] if content == "hello\n")
                );
            }
            other => panic!("write: {other:?}"),
        }
        match &tools[1].1 {
            ActionType::FileEdit { path, changes } => {
                assert_eq!(path, "m.rs");
                // The last result's diff is the cumulative one.
                match &changes[..] {
                    [FileChange::Edit { unified_diff, .. }] => {
                        assert!(unified_diff.contains("+SECOND"), "{unified_diff}");
                        assert!(!unified_diff.contains("+FIRST"), "{unified_diff}");
                    }
                    other => panic!("multiedit changes: {other:?}"),
                }
            }
            other => panic!("multiedit: {other:?}"),
        }
        assert!(
            matches!(&tools[2].1, ActionType::WebFetch { url } if url == "https://example.com")
        );
        assert_eq!(tools[2].3, "https://example.com");
        assert!(matches!(&tools[3].1, ActionType::Search { query } if query == "fn main"));
        assert!(matches!(&tools[4].1, ActionType::Search { query } if query == "rust axum"));
        match &tools[5].1 {
            ActionType::TodoManagement { todos, operation } => {
                assert_eq!(operation, "write");
                assert_eq!(todos.len(), 1);
                assert_eq!(todos[0].priority.as_deref(), Some("low"));
            }
            other => panic!("todowrite: {other:?}"),
        }
        match &tools[6].1 {
            ActionType::TodoManagement { todos, operation } => {
                assert_eq!(operation, "read");
                assert_eq!(todos[0].content, "b");
            }
            other => panic!("todoread: {other:?}"),
        }
        assert!(matches!(
            &tools[7].1,
            ActionType::TaskCreate { description, .. } if description == "Explore repo"
        ));
        // No content of its own: the tool name stands in.
        assert_eq!(tools[7].3, "task");
        match &tools[8].1 {
            ActionType::Tool {
                tool_name,
                arguments,
                result,
            } => {
                assert_eq!(tool_name, "vibe_kanban_list_tasks");
                assert_eq!(arguments, &Some(json!({ "project_id": "p1" })));
                assert_eq!(result.as_ref().map(|r| r.value.clone()), Some(json!("[]")));
            }
            other => panic!("mcp tool: {other:?}"),
        }
        // Non-object inputs are not passed through as arguments.
        assert!(matches!(
            &tools[9].1,
            ActionType::Tool {
                arguments: None,
                ..
            }
        ));
        assert!(tools.iter().all(|t| t.2 == ToolStatus::Success));
    }

    #[tokio::test]
    async fn failed_tools_carry_their_error() {
        let run = run(&[
            tool(
                "c_bash",
                "bash",
                json!({ "status": "running", "input": { "command": "false" } }),
            ),
            tool(
                "c_bash",
                "bash",
                json!({ "status": "error", "input": { "command": "false" }, "error": "exit 1",
                        "metadata": { "exit": 1 } }),
            ),
            tool(
                "c_other",
                "custom",
                json!({ "status": "error", "input": { "x": 1 }, "error": "   " }),
            ),
            tool("c_odd", "custom2", json!({ "status": "exploded" })),
        ])
        .await;
        let tools: Vec<_> = run
            .of_type("tool_use")
            .into_iter()
            .map(tool_parts)
            .collect();
        match &tools[0] {
            (_, ActionType::CommandRun { command, result }, ToolStatus::Failed, content) => {
                assert_eq!(command, "false");
                assert_eq!(content, "false");
                let result = result.as_ref().unwrap();
                assert_eq!(result.output.as_deref(), Some("exit 1"));
                assert!(matches!(
                    result.exit_status,
                    Some(CommandExitStatus::ExitCode { code: 1 })
                ));
            }
            other => panic!("bash: {other:?}"),
        }
        // A blank error string is not an error message.
        match &tools[1] {
            (_, ActionType::Tool { result, .. }, ToolStatus::Failed, _) => {
                assert!(result.is_none())
            }
            other => panic!("custom: {other:?}"),
        }
        // Unknown status: the tool shows up, still waiting.
        assert_eq!(tools[2].2, ToolStatus::Created);
        assert_eq!(tools[2].3, "custom2");
    }

    #[tokio::test]
    async fn titles_stand_in_for_tools_without_content() {
        let run = run(&[
            tool(
                "c_1",
                "custom",
                json!({ "status": "running", "input": {}, "title": "Doing a thing" }),
            ),
            // A blank title does not erase the earlier one.
            tool(
                "c_1",
                "custom",
                json!({ "status": "completed", "input": {}, "title": " ", "output": "ok" }),
            ),
        ])
        .await;
        let (_, _, status, content) = only_tool(&run);
        assert_eq!(status, ToolStatus::Success);
        assert_eq!(content, "Doing a thing");
    }

    #[tokio::test]
    async fn question_tool_renders_as_a_question_card() {
        let run = run(&[
            tool(
                "c_q",
                "question",
                json!({ "status": "running", "input": { "questions": [{
                    "header": "Db", "question": "Which db?", "multiple": true,
                    "options": [{ "label": "Postgres", "description": " " }, { "label": " " }]
                }]}}),
            ),
            tool(
                "c_q2",
                "vibe_kanban_ask_user_question",
                json!({ "status": "completed", "input": { "questions": [] }, "output": "answered" }),
            ),
        ])
        .await;
        let tools: Vec<_> = run
            .of_type("tool_use")
            .into_iter()
            .map(tool_parts)
            .collect();
        match &tools[0].1 {
            ActionType::UserQuestion { questions } => {
                assert_eq!(questions.len(), 1);
                assert_eq!(questions[0].header, "Db");
                assert!(questions[0].multi_select);
                // Blank labels are dropped, blank descriptions become None.
                assert_eq!(questions[0].options.len(), 1);
                assert_eq!(questions[0].options[0].description, None);
            }
            other => panic!("question: {other:?}"),
        }
        // No parseable questions: a plain tool row with its output.
        match &tools[1].1 {
            ActionType::Tool {
                result, arguments, ..
            } => {
                assert_eq!(arguments, &Some(json!({ "questions": [] })));
                assert_eq!(
                    result.as_ref().map(|r| r.value.clone()),
                    Some(json!("answered"))
                );
            }
            other => panic!("ask_user_question: {other:?}"),
        }
    }

    #[tokio::test]
    async fn permission_without_a_tool_is_a_system_message() {
        let run = run(&[
            permission(None, "external_directory", &["/etc/*"], json!({})),
            // An empty call id has nothing to attach to.
            permission(Some("  "), "edit", &[], json!({})),
        ])
        .await;
        assert_eq!(
            summary(&run),
            vec![(
                "system_message".into(),
                "OpenCode permission requested: external_directory".into()
            )]
        );
    }

    #[tokio::test]
    async fn permission_metadata_fills_in_an_edit_awaiting_approval() {
        let short = "--- a\n+++ b\n@@ -1 +1 @@\n-x\n+y\n";
        let long = "--- a\n+++ b\n@@ -1,2 +1,2 @@\n-x\n-z\n+y\n+w\n";
        let run = run(&[
            tool("c_e", "edit", json!({ "status": "running", "input": {} })),
            permission(
                Some("c_e"),
                "edit",
                &["src/*.rs"],
                json!({ "filepath": "/tmp/wt/src/a.rs", "diff": short }),
            ),
            // A longer diff (fuller context) replaces it; a shorter one does not.
            permission(Some("c_e"), "edit", &[], json!({ "diff": long })),
            permission(Some("c_e"), "edit", &[], json!({ "diff": short })),
        ])
        .await;
        let (name, action, status, content) = only_tool(&run);
        assert_eq!(name, "edit");
        assert_eq!(status, ToolStatus::Created);
        assert_eq!(content, "src/a.rs");
        match action {
            ActionType::FileEdit { path, changes } => {
                assert_eq!(path, "src/a.rs");
                match &changes[..] {
                    [FileChange::Edit { unified_diff, .. }] => {
                        assert!(unified_diff.contains("+w"), "{unified_diff}")
                    }
                    other => panic!("{other:?}"),
                }
            }
            other => panic!("{other:?}"),
        }
    }

    #[tokio::test]
    async fn permission_before_the_tool_part_names_the_tool() {
        let run = run(&[
            // No file path in the metadata: a literal pattern is used, globs are not.
            permission(
                Some("c_p"),
                "edit",
                &["  ", "src/*.rs", "src/main.rs"],
                json!(null),
            ),
            permission(
                Some("c_b"),
                "bash",
                &[],
                json!({ "command": "rm -rf target" }),
            ),
        ])
        .await;
        let tools: Vec<_> = run
            .of_type("tool_use")
            .into_iter()
            .map(tool_parts)
            .collect();
        assert_eq!(tools[0].0, "edit");
        assert!(matches!(&tools[0].1, ActionType::FileEdit { path, .. } if path == "src/main.rs"));
        assert_eq!(tools[1].0, "bash");
        assert!(matches!(tools[1].1, ActionType::CommandRun { .. }));
    }

    #[tokio::test]
    async fn permission_metadata_is_kept_for_unrecognised_tools() {
        let run = run(&[
            permission(
                Some("c_x"),
                "doom_loop",
                &[],
                json!({ "tool": "read", "count": 3 }),
            ),
            permission(Some("c_x"), "doom_loop", &[], json!({ "tool": "other" })),
        ])
        .await;
        let (name, action, ..) = only_tool(&run);
        assert_eq!(name, "doom_loop");
        assert!(matches!(action, ActionType::Tool { .. }));
        // The repeat updates the same row.
        assert_eq!(run.versions[&0].len(), 2);
    }

    #[tokio::test]
    async fn denial_marks_the_tool_and_records_feedback() {
        let run = run(&[
            tool("c_bash", "bash", json!({ "status": "running", "input": { "command": "rm -rf /" } })),
            approval("c_bash", json!({ "status": "denied", "reason": "  too dangerous  " })),
            // A later part update keeps the denial.
            tool("c_bash", "bash", json!({ "status": "error", "input": { "command": "rm -rf /" }, "error": "rejected" })),
            approval("c_unknown", json!({ "status": "denied" })),
        ])
        .await;

        let kinds = summary(&run);
        assert_eq!(kinds[1], ("user_feedback".into(), "too dangerous".into()));
        assert_eq!(
            kinds[2],
            (
                "user_feedback".into(),
                "User denied this tool use request".into()
            )
        );
        assert!(matches!(
            &run.entries[1].entry_type,
            NormalizedEntryType::UserFeedback { denied_tool } if denied_tool == "bash"
        ));
        assert!(matches!(
            &run.entries[2].entry_type,
            NormalizedEntryType::UserFeedback { denied_tool } if denied_tool == "tool"
        ));
        let (_, _, status, _) = tool_parts(&run.entries[0]);
        assert_eq!(
            status,
            ToolStatus::Denied {
                reason: Some("  too dangerous  ".into())
            }
        );
    }

    #[tokio::test]
    async fn approval_that_arrives_first_applies_when_the_tool_appears() {
        let run = run(&[
            approval("c_late", json!({ "status": "timed_out" })),
            tool(
                "c_late",
                "webfetch",
                json!({ "status": "pending", "input": { "url": "https://x.test" } }),
            ),
            approval("c_ok", json!({ "status": "approved" })),
            tool(
                "c_ok",
                "read",
                json!({ "status": "completed", "input": { "filePath": "/elsewhere/f" } }),
            ),
        ])
        .await;
        let tools: Vec<_> = run
            .of_type("tool_use")
            .into_iter()
            .map(tool_parts)
            .collect();
        assert_eq!(tools[0].2, ToolStatus::TimedOut);
        assert_eq!(tools[1].2, ToolStatus::Success);
        // Paths outside the worktree stay absolute.
        assert!(matches!(&tools[1].1, ActionType::FileRead { path } if path == "/elsewhere/f"));
        assert!(run.of_type("user_feedback").is_empty());
    }

    #[tokio::test]
    async fn approval_after_the_tool_updates_it_in_place() {
        let run = run(&[
            tool(
                "c_t",
                "bash",
                json!({ "status": "running", "input": { "command": "ls" } }),
            ),
            approval("c_t", json!({ "status": "timed_out" })),
        ])
        .await;
        assert_eq!(run.versions[&0].len(), 2);
        assert_eq!(only_tool(&run).2, ToolStatus::TimedOut);
    }

    /// The executor tells OpenCode "User denied this tool use request" when the
    /// reason is blank (sdk.rs); the transcript must record the same text
    /// rather than an empty feedback row.
    #[tokio::test]
    async fn blank_denial_reason_uses_the_default_feedback() {
        let run = run(&[approval(
            "c",
            json!({ "status": "denied", "reason": "   " }),
        )])
        .await;
        assert_eq!(run.entries[0].content, "User denied this tool use request");
    }

    /// Tool parts without a call id are skipped; otherwise they would all be
    /// merged into a single entry keyed by "".
    #[tokio::test]
    async fn tool_parts_without_a_call_id_are_skipped() {
        let run = run(&[
            tool(
                "",
                "read",
                json!({ "status": "completed", "input": { "filePath": "/tmp/wt/a" } }),
            ),
            tool(
                "",
                "bash",
                json!({ "status": "completed", "input": { "command": "ls" } }),
            ),
        ])
        .await;
        assert!(run.of_type("tool_use").is_empty(), "{:?}", run.entries);
    }

    #[test]
    fn diff_and_path_extraction_from_metadata() {
        assert_eq!(
            extract_diff_from_metadata(&json!({ "diff": "d" })),
            Some("d")
        );
        assert_eq!(
            extract_diff_from_metadata(&json!({ "results": [{ "diff": "1" }, { "diff": "2" }] })),
            Some("2")
        );
        assert_eq!(extract_diff_from_metadata(&json!({ "results": [] })), None);
        assert_eq!(extract_diff_from_metadata(&json!(null)), None);

        for key in ["filePath", "filepath", "path", "file"] {
            assert_eq!(
                extract_file_path_from_permission_metadata(&json!({ key: " /a/b " })),
                Some("/a/b"),
                "{key}"
            );
        }
        assert_eq!(
            extract_file_path_from_permission_metadata(&json!({ "filePath": "  " })),
            None
        );
        assert_eq!(extract_file_path_from_permission_metadata(&json!({})), None);
    }

    #[test]
    fn todo_fingerprint_ignores_order() {
        let todo = |id: &str, status: &str| SdkTodo {
            id: id.into(),
            content: format!("c{id}"),
            status: status.into(),
            priority: "high".into(),
        };
        let a = fingerprint_todos(&[todo("1", "pending"), todo("2", "done")]);
        let b = fingerprint_todos(&[todo("2", "done"), todo("1", "pending")]);
        assert_eq!(a, b);
        assert_ne!(
            a,
            fingerprint_todos(&[todo("1", "done"), todo("2", "done")])
        );
    }

    #[test]
    fn question_tool_names() {
        assert!(is_question_tool("question"));
        assert!(is_question_tool("vibe_kanban_ask_user_question"));
        assert!(!is_question_tool("questions"));
        assert!(!is_question_tool("bash"));
    }

    // -----------------------------------------------------------------------
    // Real sessions: `fixtures/{tools,follow_up,rate_limited,auth_failed}.jsonl`
    // were recorded from OpenCode 1.18.15 by `crate::recording` (re-record when
    // the pin moves). `session.jsonl` above is hand-written.
    // -----------------------------------------------------------------------

    fn recorded(name: &str) -> Vec<&'static str> {
        let text = match name {
            "tools" => include_str!("fixtures/tools.jsonl"),
            "follow_up" => include_str!("fixtures/follow_up.jsonl"),
            "rate_limited" => include_str!("fixtures/rate_limited.jsonl"),
            "auth_failed" => include_str!("fixtures/auth_failed.jsonl"),
            _ => unreachable!(),
        };
        text.lines().collect()
    }

    fn kinds_without_token_usage(run: &NormalizedRun) -> Vec<String> {
        run.entries
            .iter()
            .map(entry_kind)
            .filter(|k| k != "token_usage_info")
            .collect()
    }

    /// Every tool the prompt asked for, in order, each a single entry that
    /// ends successful, with the shape the UI renders.
    #[tokio::test]
    async fn a_real_session_shows_each_tool_once_with_its_details() {
        let run = run(&recorded("tools")).await;
        assert_eq!(run.session_ids.len(), 1);
        assert!(run.session_ids[0].starts_with("ses_"));

        let tools: Vec<(String, String)> = run
            .of_type("tool_use")
            .into_iter()
            .map(|e| (tool_parts(e).0, e.content.clone()))
            .collect();
        let names: Vec<&str> = tools.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(
            names,
            [
                "todowrite",
                "read",
                "grep",
                "glob",
                "edit",
                "write",
                "bash",
                "bash",
                "todowrite"
            ]
        );
        for entry in run.of_type("tool_use") {
            assert_eq!(
                tool_parts(entry).2,
                ToolStatus::Success,
                "{}",
                entry.content
            );
        }

        let tool = |i: usize| tool_parts(run.of_type("tool_use")[i]).1;
        assert!(matches!(tool(1), ActionType::FileRead { path } if path == "src/calc.py"));
        assert!(matches!(tool(2), ActionType::Search { query } if query == "def "));
        match tool(4) {
            ActionType::FileEdit { path, changes } => {
                assert_eq!(path, "src/calc.py");
                let [FileChange::Edit { unified_diff, .. }] = changes.as_slice() else {
                    panic!("one edit expected, got {changes:?}");
                };
                assert!(unified_diff.contains("+def mul(a, b):"), "{unified_diff}");
            }
            other => panic!("expected an edit, got {other:?}"),
        }
        match tool(5) {
            ActionType::FileEdit { path, changes } => {
                assert_eq!(path, "NOTES.md");
                assert!(
                    matches!(changes.as_slice(), [FileChange::Write { content }] if content.trim() == "recorded")
                );
            }
            other => panic!("expected a write, got {other:?}"),
        }
        let command = |i: usize| match tool(i) {
            ActionType::CommandRun {
                result: Some(result),
                ..
            } => result,
            other => panic!("expected a finished command, got {other:?}"),
        };
        let ok = command(6);
        assert!(matches!(
            ok.exit_status,
            Some(CommandExitStatus::ExitCode { code: 0 })
        ));
        assert_eq!(ok.output.as_deref(), Some("42\n"));
        let failed = command(7);
        assert!(matches!(
            failed.exit_status,
            Some(CommandExitStatus::ExitCode { code: 2 })
        ));
        assert!(failed.output.unwrap().contains("No such file or directory"));

        match tool(8) {
            ActionType::TodoManagement { todos, .. } => {
                assert!(todos.len() >= 8, "{todos:?}");
                assert!(todos.iter().all(|t| t.status == "completed"), "{todos:?}");
            }
            other => panic!("expected todos, got {other:?}"),
        }

        let replies = run.of_type("assistant_message");
        assert!(
            replies.last().unwrap().content.contains("mul"),
            "{:?}",
            replies.last().unwrap().content
        );
    }

    /// A real session must not report OpenCode's routine events as unknown:
    /// that notice is for protocol drift, and once it fires on every run
    /// nobody reads it.
    #[tokio::test]
    async fn real_sessions_raise_no_unknown_event_notice() {
        for name in ["tools", "follow_up", "rate_limited", "auth_failed"] {
            let run = run(&recorded(name)).await;
            for entry in run.of_type("system_message") {
                assert!(
                    !entry.content.contains("unknown event type"),
                    "{name}: {}",
                    entry.content
                );
            }
        }
    }

    /// OpenCode streams reasoning as `message.part.delta` with `field: "text"`;
    /// only the part id says it is reasoning. It must show as thinking, never
    /// also as the agent's reply.
    #[tokio::test]
    async fn streamed_reasoning_is_thinking_not_a_reply() {
        for name in ["follow_up", "rate_limited"] {
            let run = run(&recorded(name)).await;
            let thinking = run.of_type("thinking");
            assert_eq!(thinking.len(), 1, "{name}");
            for reply in run.of_type("assistant_message") {
                assert_ne!(reply.content, thinking[0].content, "{name}");
            }
        }
        let run = run(&recorded("follow_up")).await;
        assert_eq!(
            kinds_without_token_usage(&run),
            [
                "system_message",
                "thinking",
                "tool_use",
                "assistant_message"
            ]
        );
    }

    /// Each step repeats its `message.updated`, so the token count arrives
    /// twice; it is shown once per change.
    #[tokio::test]
    async fn repeated_token_counts_are_shown_once() {
        let run = run(&recorded("tools")).await;
        let counts: Vec<&str> = run
            .of_type("token_usage_info")
            .into_iter()
            .map(|e| e.content.as_str())
            .collect();
        let mut deduped = counts.clone();
        deduped.dedup();
        assert_eq!(counts, deduped);
        assert!(counts.len() >= 2);
    }

    /// A provider over quota: OpenCode retries with backoff and LR shows each
    /// attempt. (The final I/O error is the recorder killing the run.)
    #[tokio::test]
    async fn a_real_rate_limit_shows_each_retry() {
        let run = run(&recorded("rate_limited")).await;
        let retries: Vec<&str> = run
            .of_type("system_message")
            .into_iter()
            .map(|e| e.content.as_str())
            .filter(|c| c.starts_with("OpenCode retry"))
            .collect();
        assert_eq!(retries.len(), 7, "{retries:#?}");
        assert!(
            retries
                .iter()
                .all(|r| r.contains("exceeded your current quota"))
        );
        // Work done between the two bursts is still shown.
        assert_eq!(run.of_type("tool_use").len(), 1);
    }

    /// A provider login that can no longer be refreshed ends the session with
    /// OpenCode's own error, shown as an error.
    #[tokio::test]
    async fn a_real_failed_login_is_an_error() {
        let run = run(&recorded("auth_failed")).await;
        let errors = run.of_type("error_message");
        assert!(!errors.is_empty());
        assert!(
            errors[0]
                .content
                .contains("Invalid or unknown refresh token"),
            "{}",
            errors[0].content
        );
        assert!(run.of_type("assistant_message").is_empty());
        assert!(run.of_type("tool_use").is_empty());
    }
}
