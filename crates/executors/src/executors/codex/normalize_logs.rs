use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock},
};

use codex_app_server_protocol::{
    JSONRPCNotification, JSONRPCResponse, NewConversationResponse, ServerNotification,
};
use codex_mcp_types::ContentBlock;
use codex_protocol::{
    openai_models::ReasoningEffort,
    plan_tool::{StepStatus, UpdatePlanArgs},
    protocol::{
        AgentMessageDeltaEvent, AgentMessageEvent, AgentReasoningDeltaEvent, AgentReasoningEvent,
        AgentReasoningSectionBreakEvent, ApplyPatchApprovalRequestEvent, BackgroundEventEvent,
        ErrorEvent, EventMsg, ExecApprovalRequestEvent, ExecCommandBeginEvent, ExecCommandEndEvent,
        ExecCommandOutputDeltaEvent, ExecOutputStream, FileChange as CodexProtoFileChange,
        McpInvocation, McpToolCallBeginEvent, McpToolCallEndEvent, PatchApplyBeginEvent,
        PatchApplyEndEvent, StreamErrorEvent, ViewImageToolCallEvent, WarningEvent,
        WebSearchBeginEvent, WebSearchEndEvent,
    },
};
use futures::StreamExt;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use workspace_utils::{
    approvals::ApprovalStatus, diff::normalize_unified_diff, msg_store::MsgStore,
    path::make_path_relative,
};

use crate::{
    approvals::ToolCallMetadata,
    executors::codex::session::SessionHandler,
    logs::{
        ActionType, CommandExitStatus, CommandRunResult, FileChange, NormalizedEntry,
        NormalizedEntryError, NormalizedEntryType, TodoItem, ToolResult, ToolResultValueType,
        ToolStatus,
        stderr_processor::{stderr_log_processor, stdout_lines_with_inline_stderr},
        utils::{
            ConversationPatch, EntryIndexProvider,
            patch::{add_normalized_entry, replace_normalized_entry, upsert_normalized_entry},
        },
    },
};

trait ToNormalizedEntry {
    fn to_normalized_entry(&self) -> NormalizedEntry;
}

trait ToNormalizedEntryOpt {
    fn to_normalized_entry_opt(&self) -> Option<NormalizedEntry>;
}

#[derive(Debug, Deserialize)]
struct CodexNotificationParams {
    #[serde(rename = "msg")]
    msg: EventMsg,
}

#[derive(Default)]
struct StreamingText {
    index: usize,
    content: String,
}

#[derive(Default)]
struct CommandState {
    index: Option<usize>,
    command: String,
    stdout: String,
    stderr: String,
    formatted_output: Option<String>,
    status: ToolStatus,
    exit_code: Option<i32>,
    awaiting_approval: bool,
    call_id: String,
}

impl ToNormalizedEntry for CommandState {
    fn to_normalized_entry(&self) -> NormalizedEntry {
        let content = self.command.to_string();

        NormalizedEntry {
            timestamp: None,
            entry_type: NormalizedEntryType::ToolUse {
                tool_name: "bash".to_string(),
                action_type: ActionType::CommandRun {
                    command: self.command.clone(),
                    result: Some(CommandRunResult {
                        exit_status: self
                            .exit_code
                            .map(|code| CommandExitStatus::ExitCode { code }),
                        output: if self.formatted_output.is_some() {
                            self.formatted_output.clone()
                        } else {
                            build_command_output(Some(&self.stdout), Some(&self.stderr))
                        },
                    }),
                },
                status: self.status.clone(),
            },
            content,
            metadata: serde_json::to_value(ToolCallMetadata {
                tool_call_id: self.call_id.clone(),
            })
            .ok(),
        }
    }
}

struct McpToolState {
    index: Option<usize>,
    invocation: McpInvocation,
    result: Option<ToolResult>,
    status: ToolStatus,
}

impl ToNormalizedEntry for McpToolState {
    fn to_normalized_entry(&self) -> NormalizedEntry {
        let tool_name = format!("mcp:{}:{}", self.invocation.server, self.invocation.tool);
        NormalizedEntry {
            timestamp: None,
            entry_type: NormalizedEntryType::ToolUse {
                tool_name: tool_name.clone(),
                action_type: ActionType::Tool {
                    tool_name,
                    arguments: self.invocation.arguments.clone(),
                    result: self.result.clone(),
                },
                status: self.status.clone(),
            },
            content: self.invocation.tool.clone(),
            metadata: None,
        }
    }
}

#[derive(Default)]
struct WebSearchState {
    index: Option<usize>,
    query: Option<String>,
    status: ToolStatus,
}

impl WebSearchState {
    fn new() -> Self {
        Default::default()
    }
}

impl ToNormalizedEntry for WebSearchState {
    fn to_normalized_entry(&self) -> NormalizedEntry {
        NormalizedEntry {
            timestamp: None,
            entry_type: NormalizedEntryType::ToolUse {
                tool_name: "web_search".to_string(),
                action_type: ActionType::WebFetch {
                    url: self.query.clone().unwrap_or_else(|| "...".to_string()),
                },
                status: self.status.clone(),
            },
            content: self
                .query
                .clone()
                .unwrap_or_else(|| "Web search".to_string()),
            metadata: None,
        }
    }
}

#[derive(Default)]
struct PatchState {
    entries: Vec<PatchEntry>,
}

struct PatchEntry {
    index: Option<usize>,
    path: String,
    changes: Vec<FileChange>,
    status: ToolStatus,
    awaiting_approval: bool,
    call_id: String,
}

impl ToNormalizedEntry for PatchEntry {
    fn to_normalized_entry(&self) -> NormalizedEntry {
        let content = self.path.clone();

        NormalizedEntry {
            timestamp: None,
            entry_type: NormalizedEntryType::ToolUse {
                tool_name: "edit".to_string(),
                action_type: ActionType::FileEdit {
                    path: self.path.clone(),
                    changes: self.changes.clone(),
                },
                status: self.status.clone(),
            },
            content,
            metadata: serde_json::to_value(ToolCallMetadata {
                tool_call_id: self.call_id.clone(),
            })
            .ok(),
        }
    }
}

struct LogState {
    entry_index: EntryIndexProvider,
    assistant: Option<StreamingText>,
    thinking: Option<StreamingText>,
    commands: HashMap<String, CommandState>,
    mcp_tools: HashMap<String, McpToolState>,
    patches: HashMap<String, PatchState>,
    web_searches: HashMap<String, WebSearchState>,
}

enum StreamingTextKind {
    Assistant,
    Thinking,
}

impl LogState {
    fn new(entry_index: EntryIndexProvider) -> Self {
        Self {
            entry_index,
            assistant: None,
            thinking: None,
            commands: HashMap::new(),
            mcp_tools: HashMap::new(),
            patches: HashMap::new(),
            web_searches: HashMap::new(),
        }
    }

    fn streaming_text_update(
        &mut self,
        content: String,
        type_: StreamingTextKind,
        mode: UpdateMode,
    ) -> (NormalizedEntry, usize, bool) {
        let index_provider = &self.entry_index;
        let entry = match type_ {
            StreamingTextKind::Assistant => &mut self.assistant,
            StreamingTextKind::Thinking => &mut self.thinking,
        };
        let is_new = entry.is_none();
        let (content, index) = if entry.is_none() {
            let index = index_provider.next();
            *entry = Some(StreamingText { index, content });
            (&entry.as_ref().unwrap().content, index)
        } else {
            let streaming_state = entry.as_mut().unwrap();
            match mode {
                UpdateMode::Append => streaming_state.content.push_str(&content),
                UpdateMode::Set => streaming_state.content = content,
            }
            (&streaming_state.content, streaming_state.index)
        };
        let normalized_entry = NormalizedEntry {
            timestamp: None,
            entry_type: match type_ {
                StreamingTextKind::Assistant => NormalizedEntryType::AssistantMessage,
                StreamingTextKind::Thinking => NormalizedEntryType::Thinking,
            },
            content: content.clone(),
            metadata: None,
        };
        (normalized_entry, index, is_new)
    }

    fn streaming_text_append(
        &mut self,
        content: String,
        type_: StreamingTextKind,
    ) -> (NormalizedEntry, usize, bool) {
        self.streaming_text_update(content, type_, UpdateMode::Append)
    }

    fn streaming_text_set(
        &mut self,
        content: String,
        type_: StreamingTextKind,
    ) -> (NormalizedEntry, usize, bool) {
        self.streaming_text_update(content, type_, UpdateMode::Set)
    }

    fn assistant_message_append(&mut self, content: String) -> (NormalizedEntry, usize, bool) {
        self.streaming_text_append(content, StreamingTextKind::Assistant)
    }

    fn thinking_append(&mut self, content: String) -> (NormalizedEntry, usize, bool) {
        self.streaming_text_append(content, StreamingTextKind::Thinking)
    }

    fn assistant_message(&mut self, content: String) -> (NormalizedEntry, usize, bool) {
        self.streaming_text_set(content, StreamingTextKind::Assistant)
    }

    fn thinking(&mut self, content: String) -> (NormalizedEntry, usize, bool) {
        self.streaming_text_set(content, StreamingTextKind::Thinking)
    }
}

enum UpdateMode {
    Append,
    Set,
}

fn normalize_file_changes(
    worktree_path: &str,
    changes: &HashMap<PathBuf, CodexProtoFileChange>,
) -> Vec<(String, Vec<FileChange>)> {
    changes
        .iter()
        .map(|(path, change)| {
            let path_str = path.to_string_lossy();
            let relative = make_path_relative(path_str.as_ref(), worktree_path);
            let file_changes = match change {
                CodexProtoFileChange::Add { content } => vec![FileChange::Write {
                    content: content.clone(),
                }],
                CodexProtoFileChange::Delete { .. } => vec![FileChange::Delete],
                CodexProtoFileChange::Update {
                    unified_diff,
                    move_path,
                } => {
                    let mut edits = Vec::new();
                    if let Some(dest) = move_path {
                        let dest_rel =
                            make_path_relative(dest.to_string_lossy().as_ref(), worktree_path);
                        edits.push(FileChange::Rename { new_path: dest_rel });
                    }
                    let diff = normalize_unified_diff(&relative, unified_diff);
                    edits.push(FileChange::Edit {
                        unified_diff: diff,
                        has_line_numbers: true,
                    });
                    edits
                }
            };
            (relative, file_changes)
        })
        .collect()
}

fn format_todo_status(status: &StepStatus) -> String {
    match status {
        StepStatus::Pending => "pending",
        StepStatus::InProgress => "in_progress",
        StepStatus::Completed => "completed",
    }
    .to_string()
}

pub fn normalize_logs(msg_store: Arc<MsgStore>, worktree_path: &Path) {
    let entry_index = EntryIndexProvider::start_from(&msg_store);

    let worktree_path_str = worktree_path.to_string_lossy().to_string();
    tokio::spawn(async move {
        let mut state = LogState::new(entry_index.clone());
        let mut stdout_lines = stdout_lines_with_inline_stderr(
            msg_store.clone(),
            stderr_log_processor(entry_index.clone()),
        );

        while let Some(Ok(line)) = stdout_lines.next().await {
            if let Ok(error) = serde_json::from_str::<Error>(&line) {
                add_normalized_entry(&msg_store, &entry_index, error.to_normalized_entry());
                continue;
            }

            if let Ok(approval) = serde_json::from_str::<Approval>(&line) {
                if let Some(entry) = approval.to_normalized_entry_opt() {
                    add_normalized_entry(&msg_store, &entry_index, entry);
                }
                continue;
            }

            if let Ok(response) = serde_json::from_str::<JSONRPCResponse>(&line) {
                handle_jsonrpc_response(response, &msg_store, &entry_index);
                continue;
            }

            if let Ok(server_notification) = serde_json::from_str::<ServerNotification>(&line) {
                if let ServerNotification::SessionConfigured(session_configured) =
                    server_notification
                {
                    msg_store.push_session_id(session_configured.session_id.to_string());
                    handle_model_params(
                        session_configured.model,
                        session_configured.reasoning_effort,
                        &msg_store,
                        &entry_index,
                    );
                };
                continue;
            } else if let Some(session_id) = line
                .strip_prefix(r#"{"method":"sessionConfigured","params":{"sessionId":""#)
                .and_then(|suffix| SESSION_ID.captures(suffix).and_then(|caps| caps.get(1)))
            {
                // Best-effort extraction of session ID from logs in case the JSON parsing fails.
                // This could happen if the line is truncated due to size limits because it includes the full session history.
                msg_store.push_session_id(session_id.as_str().to_string());
                continue;
            }

            let notification: JSONRPCNotification = match serde_json::from_str(&line) {
                Ok(value) => value,
                Err(_) => continue,
            };

            if !notification.method.starts_with("codex/event") {
                continue;
            }

            let Some(params) = notification
                .params
                .and_then(|p| serde_json::from_value::<CodexNotificationParams>(p).ok())
            else {
                continue;
            };

            let event = params.msg;
            match event {
                EventMsg::SessionConfigured(payload) => {
                    msg_store.push_session_id(payload.session_id.to_string());
                    handle_model_params(
                        payload.model,
                        payload.reasoning_effort,
                        &msg_store,
                        &entry_index,
                    );
                }
                EventMsg::AgentMessageDelta(AgentMessageDeltaEvent { delta }) => {
                    state.thinking = None;
                    let (entry, index, is_new) = state.assistant_message_append(delta);
                    upsert_normalized_entry(&msg_store, index, entry, is_new);
                }
                EventMsg::AgentReasoningDelta(AgentReasoningDeltaEvent { delta }) => {
                    state.assistant = None;
                    let (entry, index, is_new) = state.thinking_append(delta);
                    upsert_normalized_entry(&msg_store, index, entry, is_new);
                }
                EventMsg::AgentMessage(AgentMessageEvent { message }) => {
                    state.thinking = None;
                    let (entry, index, is_new) = state.assistant_message(message);
                    upsert_normalized_entry(&msg_store, index, entry, is_new);
                    state.assistant = None;
                }
                EventMsg::AgentReasoning(AgentReasoningEvent { text }) => {
                    state.assistant = None;
                    let (entry, index, is_new) = state.thinking(text);
                    upsert_normalized_entry(&msg_store, index, entry, is_new);
                    state.thinking = None;
                }
                EventMsg::AgentReasoningSectionBreak(AgentReasoningSectionBreakEvent {
                    item_id: _,
                    summary_index: _,
                }) => {
                    state.assistant = None;
                    state.thinking = None;
                }
                EventMsg::ExecApprovalRequest(ExecApprovalRequestEvent {
                    call_id,
                    turn_id: _,
                    command,
                    cwd: _,
                    reason,
                    parsed_cmd: _,
                    proposed_execpolicy_amendment: _,
                }) => {
                    state.assistant = None;
                    state.thinking = None;

                    let command_text = if command.is_empty() {
                        reason
                            .filter(|r| !r.is_empty())
                            .unwrap_or_else(|| "command execution".to_string())
                    } else {
                        command.join(" ")
                    };

                    let command_state = state.commands.entry(call_id.clone()).or_default();

                    if command_state.command.is_empty() {
                        command_state.command = command_text;
                    }
                    command_state.awaiting_approval = true;
                    if let Some(index) = command_state.index {
                        replace_normalized_entry(
                            &msg_store,
                            index,
                            command_state.to_normalized_entry(),
                        );
                    } else {
                        let index = add_normalized_entry(
                            &msg_store,
                            &entry_index,
                            command_state.to_normalized_entry(),
                        );
                        command_state.index = Some(index);
                    }
                }
                EventMsg::ApplyPatchApprovalRequest(ApplyPatchApprovalRequestEvent {
                    call_id,
                    turn_id: _,
                    changes,
                    reason: _,
                    grant_root: _,
                }) => {
                    state.assistant = None;
                    state.thinking = None;

                    let normalized = normalize_file_changes(&worktree_path_str, &changes);
                    let patch_state = state.patches.entry(call_id.clone()).or_default();

                    // Update existing entries in place to keep them in MsgStore
                    let normalized_len = normalized.len();
                    let mut iter = normalized.into_iter();
                    for entry in &mut patch_state.entries {
                        if let Some((path, file_changes)) = iter.next() {
                            entry.path = path;
                            entry.changes = file_changes;
                            entry.awaiting_approval = true;
                            if let Some(index) = entry.index {
                                replace_normalized_entry(
                                    &msg_store,
                                    index,
                                    entry.to_normalized_entry(),
                                );
                            } else {
                                let index = add_normalized_entry(
                                    &msg_store,
                                    &entry_index,
                                    entry.to_normalized_entry(),
                                );
                                entry.index = Some(index);
                            }
                        }
                    }

                    // Remove stale entries if new changes have fewer files
                    if normalized_len < patch_state.entries.len() {
                        for entry in patch_state.entries.drain(normalized_len..) {
                            if let Some(index) = entry.index {
                                msg_store.push_patch(ConversationPatch::remove(index));
                            }
                        }
                    }

                    // Add new entries if changes have more files
                    for (path, file_changes) in iter {
                        let mut entry = PatchEntry {
                            index: None,
                            path,
                            changes: file_changes,
                            status: ToolStatus::Created,
                            awaiting_approval: true,
                            call_id: call_id.clone(),
                        };
                        let index = add_normalized_entry(
                            &msg_store,
                            &entry_index,
                            entry.to_normalized_entry(),
                        );
                        entry.index = Some(index);
                        patch_state.entries.push(entry);
                    }
                }
                EventMsg::ExecCommandBegin(ExecCommandBeginEvent {
                    call_id,
                    turn_id: _,
                    command,
                    cwd: _,
                    parsed_cmd: _,
                    source: _,
                    interaction_input: _,
                    process_id: _,
                }) => {
                    state.assistant = None;
                    state.thinking = None;
                    let command_text = command.join(" ");
                    if command_text.is_empty() {
                        continue;
                    }
                    state.commands.insert(
                        call_id.clone(),
                        CommandState {
                            index: None,
                            command: command_text,
                            stdout: String::new(),
                            stderr: String::new(),
                            formatted_output: None,
                            status: ToolStatus::Created,
                            exit_code: None,
                            awaiting_approval: false,
                            call_id: call_id.clone(),
                        },
                    );
                    let command_state = state.commands.get_mut(&call_id).unwrap();
                    let index = add_normalized_entry(
                        &msg_store,
                        &entry_index,
                        command_state.to_normalized_entry(),
                    );
                    command_state.index = Some(index)
                }
                EventMsg::ExecCommandOutputDelta(ExecCommandOutputDeltaEvent {
                    call_id,
                    stream,
                    chunk,
                }) => {
                    if let Some(command_state) = state.commands.get_mut(&call_id) {
                        let chunk = String::from_utf8_lossy(&chunk);
                        if chunk.is_empty() {
                            continue;
                        }
                        match stream {
                            ExecOutputStream::Stdout => command_state.stdout.push_str(&chunk),
                            ExecOutputStream::Stderr => command_state.stderr.push_str(&chunk),
                        }
                        let Some(index) = command_state.index else {
                            tracing::error!("missing entry index for existing command state");
                            continue;
                        };
                        replace_normalized_entry(
                            &msg_store,
                            index,
                            command_state.to_normalized_entry(),
                        );
                    }
                }
                EventMsg::ExecCommandEnd(ExecCommandEndEvent {
                    call_id,
                    turn_id: _,
                    command: _,
                    cwd: _,
                    parsed_cmd: _,
                    source: _,
                    interaction_input: _,
                    stdout: _,
                    stderr: _,
                    aggregated_output: _,
                    exit_code,
                    duration: _,
                    formatted_output,
                    process_id: _,
                }) => {
                    if let Some(mut command_state) = state.commands.remove(&call_id) {
                        command_state.formatted_output = Some(formatted_output);
                        command_state.exit_code = Some(exit_code);
                        command_state.awaiting_approval = false;
                        command_state.status = if exit_code == 0 {
                            ToolStatus::Success
                        } else {
                            ToolStatus::Failed
                        };
                        let Some(index) = command_state.index else {
                            tracing::error!("missing entry index for existing command state");
                            continue;
                        };
                        replace_normalized_entry(
                            &msg_store,
                            index,
                            command_state.to_normalized_entry(),
                        );
                    }
                }
                EventMsg::BackgroundEvent(BackgroundEventEvent { message }) => {
                    add_normalized_entry(
                        &msg_store,
                        &entry_index,
                        NormalizedEntry {
                            timestamp: None,
                            entry_type: NormalizedEntryType::SystemMessage,
                            content: format!("Background event: {message}"),
                            metadata: None,
                        },
                    );
                }
                EventMsg::StreamError(StreamErrorEvent {
                    message,
                    codex_error_info,
                    ..
                }) => {
                    add_normalized_entry(
                        &msg_store,
                        &entry_index,
                        NormalizedEntry {
                            timestamp: None,
                            entry_type: NormalizedEntryType::ErrorMessage {
                                error_type: NormalizedEntryError::Other,
                            },
                            content: format!("Stream error: {message} {codex_error_info:?}"),
                            metadata: None,
                        },
                    );
                }
                EventMsg::McpToolCallBegin(McpToolCallBeginEvent {
                    call_id,
                    invocation,
                }) => {
                    state.assistant = None;
                    state.thinking = None;
                    state.mcp_tools.insert(
                        call_id.clone(),
                        McpToolState {
                            index: None,
                            invocation,
                            result: None,
                            status: ToolStatus::Created,
                        },
                    );
                    let mcp_tool_state = state.mcp_tools.get_mut(&call_id).unwrap();
                    let index = add_normalized_entry(
                        &msg_store,
                        &entry_index,
                        mcp_tool_state.to_normalized_entry(),
                    );
                    mcp_tool_state.index = Some(index);
                }
                EventMsg::McpToolCallEnd(McpToolCallEndEvent {
                    call_id, result, ..
                }) => {
                    if let Some(mut mcp_tool_state) = state.mcp_tools.remove(&call_id) {
                        match result {
                            Ok(value) => {
                                mcp_tool_state.status = if value.is_error.unwrap_or(false) {
                                    ToolStatus::Failed
                                } else {
                                    ToolStatus::Success
                                };
                                if value
                                    .content
                                    .iter()
                                    .all(|block| matches!(block, ContentBlock::TextContent(_)))
                                {
                                    mcp_tool_state.result = Some(ToolResult {
                                        r#type: ToolResultValueType::Markdown,
                                        value: Value::String(
                                            value
                                                .content
                                                .iter()
                                                .map(|block| {
                                                    if let ContentBlock::TextContent(content) =
                                                        block
                                                    {
                                                        content.text.clone()
                                                    } else {
                                                        unreachable!()
                                                    }
                                                })
                                                .collect::<Vec<String>>()
                                                .join("\n"),
                                        ),
                                    });
                                } else {
                                    mcp_tool_state.result = Some(ToolResult {
                                        r#type: ToolResultValueType::Json,
                                        value: value.structured_content.unwrap_or_else(|| {
                                            serde_json::to_value(value.content).unwrap_or_default()
                                        }),
                                    });
                                }
                            }
                            Err(err) => {
                                mcp_tool_state.status = ToolStatus::Failed;
                                mcp_tool_state.result = Some(ToolResult {
                                    r#type: ToolResultValueType::Markdown,
                                    value: Value::String(err),
                                });
                            }
                        };
                        let Some(index) = mcp_tool_state.index else {
                            tracing::error!("missing entry index for existing mcp tool state");
                            continue;
                        };
                        replace_normalized_entry(
                            &msg_store,
                            index,
                            mcp_tool_state.to_normalized_entry(),
                        );
                    }
                }
                EventMsg::PatchApplyBegin(PatchApplyBeginEvent {
                    call_id, changes, ..
                }) => {
                    state.assistant = None;
                    state.thinking = None;
                    let normalized = normalize_file_changes(&worktree_path_str, &changes);
                    if let Some(patch_state) = state.patches.get_mut(&call_id) {
                        let mut iter = normalized.into_iter();
                        for entry in &mut patch_state.entries {
                            if let Some((path, file_changes)) = iter.next() {
                                entry.path = path;
                                entry.changes = file_changes;
                            }
                            entry.status = ToolStatus::Created;
                            entry.awaiting_approval = false;
                            if let Some(index) = entry.index {
                                replace_normalized_entry(
                                    &msg_store,
                                    index,
                                    entry.to_normalized_entry(),
                                );
                            } else {
                                let index = add_normalized_entry(
                                    &msg_store,
                                    &entry_index,
                                    entry.to_normalized_entry(),
                                );
                                entry.index = Some(index);
                            }
                        }
                        for (path, file_changes) in iter {
                            let mut entry = PatchEntry {
                                index: None,
                                path,
                                changes: file_changes,
                                status: ToolStatus::Created,
                                awaiting_approval: false,
                                call_id: call_id.clone(),
                            };
                            let index = add_normalized_entry(
                                &msg_store,
                                &entry_index,
                                entry.to_normalized_entry(),
                            );
                            entry.index = Some(index);
                            patch_state.entries.push(entry);
                        }
                    } else {
                        let mut patch_state = PatchState::default();
                        for (path, file_changes) in normalized {
                            patch_state.entries.push(PatchEntry {
                                index: None,
                                path,
                                changes: file_changes,
                                status: ToolStatus::Created,
                                awaiting_approval: false,
                                call_id: call_id.clone(),
                            });
                            let patch_entry = patch_state.entries.last_mut().unwrap();
                            let index = add_normalized_entry(
                                &msg_store,
                                &entry_index,
                                patch_entry.to_normalized_entry(),
                            );
                            patch_entry.index = Some(index);
                        }
                        state.patches.insert(call_id, patch_state);
                    }
                }
                EventMsg::PatchApplyEnd(PatchApplyEndEvent {
                    call_id,
                    stdout: _,
                    stderr: _,
                    success,
                    ..
                }) => {
                    if let Some(patch_state) = state.patches.remove(&call_id) {
                        let status = if success {
                            ToolStatus::Success
                        } else {
                            ToolStatus::Failed
                        };
                        for mut entry in patch_state.entries {
                            entry.status = status.clone();
                            let Some(index) = entry.index else {
                                tracing::error!("missing entry index for existing patch entry");
                                continue;
                            };
                            replace_normalized_entry(
                                &msg_store,
                                index,
                                entry.to_normalized_entry(),
                            );
                        }
                    }
                }
                EventMsg::WebSearchBegin(WebSearchBeginEvent { call_id }) => {
                    state.assistant = None;
                    state.thinking = None;
                    state
                        .web_searches
                        .insert(call_id.clone(), WebSearchState::new());
                    let web_search_state = state.web_searches.get_mut(&call_id).unwrap();
                    let normalized_entry = web_search_state.to_normalized_entry();
                    let index = add_normalized_entry(&msg_store, &entry_index, normalized_entry);
                    web_search_state.index = Some(index);
                }
                EventMsg::WebSearchEnd(WebSearchEndEvent { call_id, query }) => {
                    state.assistant = None;
                    state.thinking = None;
                    if let Some(mut entry) = state.web_searches.remove(&call_id) {
                        entry.status = ToolStatus::Success;
                        entry.query = Some(query.clone());
                        let normalized_entry = entry.to_normalized_entry();
                        let Some(index) = entry.index else {
                            tracing::error!("missing entry index for existing websearch entry");
                            continue;
                        };
                        replace_normalized_entry(&msg_store, index, normalized_entry);
                    }
                }
                EventMsg::ViewImageToolCall(ViewImageToolCallEvent { call_id: _, path }) => {
                    state.assistant = None;
                    state.thinking = None;
                    let path_str = path.to_string_lossy().to_string();
                    let relative_path = make_path_relative(&path_str, &worktree_path_str);
                    add_normalized_entry(
                        &msg_store,
                        &entry_index,
                        NormalizedEntry {
                            timestamp: None,
                            entry_type: NormalizedEntryType::ToolUse {
                                tool_name: "view_image".to_string(),
                                action_type: ActionType::FileRead {
                                    path: relative_path.clone(),
                                },
                                status: ToolStatus::Success,
                            },
                            content: relative_path.to_string(),
                            metadata: None,
                        },
                    );
                }
                EventMsg::PlanUpdate(UpdatePlanArgs { plan, explanation }) => {
                    let todos: Vec<TodoItem> = plan
                        .iter()
                        .map(|item| TodoItem {
                            content: item.step.clone(),
                            status: format_todo_status(&item.status),
                            priority: None,
                        })
                        .collect();
                    let explanation = explanation
                        .as_ref()
                        .map(|text| text.trim())
                        .filter(|text| !text.is_empty())
                        .map(|text| text.to_string());
                    let content = explanation.clone().unwrap_or_else(|| {
                        if todos.is_empty() {
                            "Plan updated".to_string()
                        } else {
                            format!("Plan updated ({} steps)", todos.len())
                        }
                    });

                    add_normalized_entry(
                        &msg_store,
                        &entry_index,
                        NormalizedEntry {
                            timestamp: None,
                            entry_type: NormalizedEntryType::ToolUse {
                                tool_name: "plan".to_string(),
                                action_type: ActionType::TodoManagement {
                                    todos,
                                    operation: "update".to_string(),
                                },
                                status: ToolStatus::Success,
                            },
                            content,
                            metadata: None,
                        },
                    );
                }
                EventMsg::Warning(WarningEvent { message }) => {
                    add_normalized_entry(
                        &msg_store,
                        &entry_index,
                        NormalizedEntry {
                            timestamp: None,
                            entry_type: NormalizedEntryType::ErrorMessage {
                                error_type: NormalizedEntryError::Other,
                            },
                            content: message,
                            metadata: None,
                        },
                    );
                }
                EventMsg::Error(ErrorEvent {
                    message,
                    codex_error_info,
                }) => {
                    add_normalized_entry(
                        &msg_store,
                        &entry_index,
                        NormalizedEntry {
                            timestamp: None,
                            entry_type: NormalizedEntryType::ErrorMessage {
                                error_type: NormalizedEntryError::Other,
                            },
                            content: format!("Error: {message} {codex_error_info:?}"),
                            metadata: None,
                        },
                    );
                }
                EventMsg::TokenCount(payload) => {
                    if let Some(info) = payload.info {
                        add_normalized_entry(
                            &msg_store,
                            &entry_index,
                            NormalizedEntry {
                                timestamp: None,
                                entry_type: NormalizedEntryType::TokenUsageInfo(
                                    crate::logs::TokenUsageInfo {
                                        total_tokens: info.last_token_usage.total_tokens as u32,
                                        model_context_window: info
                                            .model_context_window
                                            .unwrap_or_default()
                                            as u32,
                                    },
                                ),
                                content: format!(
                                    "Tokens used: {} / Context window: {}",
                                    info.last_token_usage.total_tokens,
                                    info.model_context_window.unwrap_or_default()
                                ),
                                metadata: None,
                            },
                        );
                    }
                }
                EventMsg::ContextCompacted(..) => {
                    add_normalized_entry(
                        &msg_store,
                        &entry_index,
                        NormalizedEntry {
                            timestamp: None,
                            entry_type: NormalizedEntryType::SystemMessage,
                            content: "Context compacted".to_string(),
                            metadata: None,
                        },
                    );
                }
                EventMsg::AgentReasoningRawContent(..)
                | EventMsg::AgentReasoningRawContentDelta(..)
                | EventMsg::ThreadRolledBack(..)
                | EventMsg::TurnStarted(..)
                | EventMsg::UserMessage(..)
                | EventMsg::TurnDiff(..)
                | EventMsg::GetHistoryEntryResponse(..)
                | EventMsg::McpListToolsResponse(..)
                | EventMsg::McpStartupComplete(..)
                | EventMsg::McpStartupUpdate(..)
                | EventMsg::DeprecationNotice(..)
                | EventMsg::UndoCompleted(..)
                | EventMsg::UndoStarted(..)
                | EventMsg::RawResponseItem(..)
                | EventMsg::ItemStarted(..)
                | EventMsg::ItemCompleted(..)
                | EventMsg::AgentMessageContentDelta(..)
                | EventMsg::ReasoningContentDelta(..)
                | EventMsg::ReasoningRawContentDelta(..)
                | EventMsg::ListCustomPromptsResponse(..)
                | EventMsg::ListSkillsResponse(..)
                | EventMsg::SkillsUpdateAvailable
                | EventMsg::TurnAborted(..)
                | EventMsg::ShutdownComplete
                | EventMsg::EnteredReviewMode(..)
                | EventMsg::ExitedReviewMode(..)
                | EventMsg::TerminalInteraction(..)
                | EventMsg::ElicitationRequest(..)
                | EventMsg::TurnComplete(..)
                | EventMsg::CollabAgentSpawnBegin(..)
                | EventMsg::CollabAgentSpawnEnd(..)
                | EventMsg::CollabAgentInteractionBegin(..)
                | EventMsg::CollabAgentInteractionEnd(..)
                | EventMsg::CollabWaitingBegin(..)
                | EventMsg::CollabWaitingEnd(..)
                | EventMsg::CollabCloseBegin(..)
                | EventMsg::CollabCloseEnd(..) => {}
            }
        }
    });
}

fn handle_jsonrpc_response(
    response: JSONRPCResponse,
    msg_store: &Arc<MsgStore>,
    entry_index: &EntryIndexProvider,
) {
    let Ok(response) = serde_json::from_value::<NewConversationResponse>(response.result.clone())
    else {
        return;
    };

    match SessionHandler::extract_session_id_from_rollout_path(response.rollout_path) {
        Ok(session_id) => msg_store.push_session_id(session_id),
        Err(err) => tracing::error!("failed to extract session id: {err}"),
    }

    handle_model_params(
        response.model,
        response.reasoning_effort,
        msg_store,
        entry_index,
    );
}

fn handle_model_params(
    model: String,
    reasoning_effort: Option<ReasoningEffort>,
    msg_store: &Arc<MsgStore>,
    entry_index: &EntryIndexProvider,
) {
    let mut params = vec![];
    params.push(format!("model: {model}"));
    if let Some(reasoning_effort) = reasoning_effort {
        params.push(format!("reasoning effort: {reasoning_effort}"));
    }

    add_normalized_entry(
        msg_store,
        entry_index,
        NormalizedEntry {
            timestamp: None,
            entry_type: NormalizedEntryType::SystemMessage,
            content: params.join("  ").to_string(),
            metadata: None,
        },
    );
}

fn build_command_output(stdout: Option<&str>, stderr: Option<&str>) -> Option<String> {
    let mut sections = Vec::new();
    if let Some(out) = stdout {
        let cleaned = out.trim();
        if !cleaned.is_empty() {
            sections.push(format!("stdout:\n{cleaned}"));
        }
    }
    if let Some(err) = stderr {
        let cleaned = err.trim();
        if !cleaned.is_empty() {
            sections.push(format!("stderr:\n{cleaned}"));
        }
    }

    if sections.is_empty() {
        None
    } else {
        Some(sections.join("\n\n"))
    }
}

static SESSION_ID: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"^([0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12})"#)
        .expect("valid regex")
});

#[derive(Serialize, Deserialize, Debug)]
pub enum Error {
    LaunchError { error: String },
    AuthRequired { error: String },
}

impl Error {
    pub fn launch_error(error: String) -> Self {
        Self::LaunchError { error }
    }
    pub fn auth_required(error: String) -> Self {
        Self::AuthRequired { error }
    }

    pub fn raw(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }
}

impl ToNormalizedEntry for Error {
    fn to_normalized_entry(&self) -> NormalizedEntry {
        match self {
            Error::LaunchError { error } => NormalizedEntry {
                timestamp: None,
                entry_type: NormalizedEntryType::ErrorMessage {
                    error_type: NormalizedEntryError::Other,
                },
                content: error.clone(),
                metadata: None,
            },
            Error::AuthRequired { error } => NormalizedEntry {
                timestamp: None,
                entry_type: NormalizedEntryType::ErrorMessage {
                    error_type: NormalizedEntryError::SetupRequired,
                },
                content: error.clone(),
                metadata: None,
            },
        }
    }
}

#[derive(Serialize, Deserialize, Debug)]
pub enum Approval {
    ApprovalResponse {
        call_id: String,
        tool_name: String,
        approval_status: ApprovalStatus,
    },
}

impl Approval {
    pub fn approval_response(
        call_id: String,
        tool_name: String,
        approval_status: ApprovalStatus,
    ) -> Self {
        Self::ApprovalResponse {
            call_id,
            tool_name,
            approval_status,
        }
    }

    pub fn raw(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    pub fn display_tool_name(&self) -> String {
        let Self::ApprovalResponse { tool_name, .. } = self;
        match tool_name.as_str() {
            "codex.exec_command" => "Exec Command".to_string(),
            "codex.apply_patch" => "Edit".to_string(),
            other => other.to_string(),
        }
    }
}

impl ToNormalizedEntryOpt for Approval {
    fn to_normalized_entry_opt(&self) -> Option<NormalizedEntry> {
        let Self::ApprovalResponse {
            call_id: _,
            tool_name: _,
            approval_status,
        } = self;
        let tool_name = self.display_tool_name();

        match approval_status {
            ApprovalStatus::Pending => None,
            ApprovalStatus::Approved => None,
            ApprovalStatus::Denied { reason } => Some(NormalizedEntry {
                timestamp: None,
                entry_type: NormalizedEntryType::UserFeedback {
                    denied_tool: tool_name.clone(),
                },
                content: reason
                    .clone()
                    .unwrap_or_else(|| "User denied this tool use request".to_string())
                    .trim()
                    .to_string(),
                metadata: None,
            }),
            ApprovalStatus::Answered { .. } => {
                approval_status.answer_text().map(|answer| NormalizedEntry {
                    timestamp: None,
                    entry_type: NormalizedEntryType::UserFeedback {
                        denied_tool: tool_name.clone(),
                    },
                    content: answer,
                    metadata: None,
                })
            }
            ApprovalStatus::TimedOut => Some(NormalizedEntry {
                timestamp: None,
                entry_type: NormalizedEntryType::ErrorMessage {
                    error_type: NormalizedEntryError::Other,
                },
                content: format!("Approval timed out for tool {tool_name}"),
                metadata: None,
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    //! Fixtures are the JSON lines the Codex app server writes to stdout
    //! (`codex/event/*` notifications, JSON-RPC responses) plus the lines VK
    //! itself writes into the same log (`Error`, `Approval`). They are
    //! synthetic, shaped after `codex_protocol`'s serde types.

    use serde_json::json;

    use super::*;
    use crate::logs::{
        CommandExitStatus,
        utils::test_support::{NormalizedRun, entry_kind, run_normalizer},
    };

    const WT: &str = "/tmp/wt";

    async fn run(lines: &[String]) -> NormalizedRun {
        run_normalizer(lines, |store| normalize_logs(store, Path::new(WT))).await
    }

    /// A `codex/event/<type>` notification carrying `msg`, as the app server
    /// sends it.
    fn ev(msg: Value) -> String {
        let kind = msg["type"].as_str().unwrap_or_default().to_string();
        json!({ "method": format!("codex/event/{kind}"), "params": { "msg": msg } }).to_string()
    }

    fn duration() -> Value {
        json!({ "secs": 0, "nanos": 5_000_000 })
    }

    fn exec_begin(call_id: &str, command: &[&str]) -> String {
        ev(json!({
            "type": "exec_command_begin",
            "call_id": call_id,
            "turn_id": "t1",
            "command": command,
            "cwd": WT,
            "parsed_cmd": [],
        }))
    }

    fn exec_end(call_id: &str, exit_code: i32, formatted_output: &str) -> String {
        ev(json!({
            "type": "exec_command_end",
            "call_id": call_id,
            "turn_id": "t1",
            "command": ["bash", "-lc", "ls"],
            "cwd": WT,
            "parsed_cmd": [],
            "stdout": "",
            "stderr": "",
            "aggregated_output": formatted_output,
            "exit_code": exit_code,
            "duration": duration(),
            "formatted_output": formatted_output,
        }))
    }

    fn mcp_begin(call_id: &str) -> String {
        ev(json!({
            "type": "mcp_tool_call_begin",
            "call_id": call_id,
            "invocation": {
                "server": "vibe_kanban",
                "tool": "list_tasks",
                "arguments": { "project_id": "p1" }
            }
        }))
    }

    fn mcp_end(call_id: &str, result: Value) -> String {
        ev(json!({
            "type": "mcp_tool_call_end",
            "call_id": call_id,
            "invocation": {
                "server": "vibe_kanban",
                "tool": "list_tasks",
                "arguments": { "project_id": "p1" }
            },
            "duration": duration(),
            "result": result,
        }))
    }

    fn tool_use(entry: &NormalizedEntry) -> (&str, &ActionType, &ToolStatus) {
        match &entry.entry_type {
            NormalizedEntryType::ToolUse {
                tool_name,
                action_type,
                status,
            } => (tool_name, action_type, status),
            other => panic!("expected a tool use, got {other:?}"),
        }
    }

    fn status_name(status: &ToolStatus) -> String {
        serde_json::to_value(status).unwrap()["status"]
            .as_str()
            .unwrap()
            .to_string()
    }

    fn tool_call_id(entry: &NormalizedEntry) -> Option<String> {
        entry
            .metadata
            .as_ref()
            .and_then(|m| m.get("tool_call_id"))
            .and_then(Value::as_str)
            .map(str::to_string)
    }

    #[tokio::test]
    async fn streamed_message_deltas_build_one_assistant_entry() {
        let run = run(&[
            ev(json!({ "type": "agent_message_delta", "delta": "Hel" })),
            ev(json!({ "type": "agent_message_delta", "delta": "lo" })),
            ev(json!({ "type": "agent_message", "message": "Hello!" })),
            ev(json!({ "type": "agent_message_delta", "delta": "Second" })),
        ])
        .await;

        let contents: Vec<_> = run.entries.iter().map(|e| e.content.as_str()).collect();
        assert_eq!(contents, vec!["Hello!", "Second"]);
        assert!(
            run.entries
                .iter()
                .all(|e| matches!(e.entry_type, NormalizedEntryType::AssistantMessage))
        );
        // The first entry grew through the deltas before the final message set it.
        let first: Vec<_> = run.versions[&0]
            .iter()
            .map(|e| e.content.as_str())
            .collect();
        assert_eq!(first, vec!["Hel", "Hello", "Hello!"]);
    }

    #[tokio::test]
    async fn reasoning_becomes_thinking_and_is_split_by_section_breaks() {
        let run = run(&[
            ev(json!({ "type": "agent_reasoning_delta", "delta": "Look at " })),
            ev(json!({ "type": "agent_reasoning_delta", "delta": "the code" })),
            ev(json!({ "type": "agent_reasoning_section_break", "item_id": "", "summary_index": 0 })),
            ev(json!({ "type": "agent_reasoning", "text": "Then fix it" })),
            ev(json!({ "type": "agent_message_delta", "delta": "Done" })),
        ])
        .await;

        let kinds: Vec<_> = run
            .entries
            .iter()
            .map(|e| (entry_kind(e), e.content.as_str()))
            .collect();
        assert_eq!(
            kinds,
            vec![
                ("thinking".to_string(), "Look at the code"),
                ("thinking".to_string(), "Then fix it"),
                ("assistant_message".to_string(), "Done"),
            ]
        );
    }

    #[tokio::test]
    async fn exec_command_goes_from_created_to_success_with_output() {
        let run = run(&[
            exec_begin("call_1", &["bash", "-lc", "echo hi"]),
            ev(json!({
                "type": "exec_command_output_delta",
                "call_id": "call_1",
                "stream": "stdout",
                "chunk": "aGkK", // base64("hi\n")
            })),
            ev(json!({
                "type": "exec_command_output_delta",
                "call_id": "call_1",
                "stream": "stderr",
                "chunk": "d2Fybgo=", // base64("warn\n")
            })),
            exec_end("call_1", 0, "hi\nwarn"),
        ])
        .await;

        assert_eq!(run.entries.len(), 1);
        let versions = &run.versions[&0];
        let statuses: Vec<_> = versions
            .iter()
            .map(|e| status_name(tool_use(e).2))
            .collect();
        assert_eq!(statuses, vec!["created", "created", "created", "success"]);

        // Live output is assembled from the deltas while running...
        let ActionType::CommandRun { result, .. } = tool_use(&versions[2]).1 else {
            panic!("expected command run");
        };
        assert_eq!(
            result.as_ref().unwrap().output.as_deref(),
            Some("stdout:\nhi\n\nstderr:\nwarn")
        );

        // ...and replaced by Codex's formatted output when it ends.
        let last = &run.entries[0];
        let (tool_name, action, _) = tool_use(last);
        assert_eq!(tool_name, "bash");
        assert_eq!(last.content, "bash -lc echo hi");
        assert_eq!(tool_call_id(last).as_deref(), Some("call_1"));
        let ActionType::CommandRun { command, result } = action else {
            panic!("expected command run, got {action:?}");
        };
        assert_eq!(command, "bash -lc echo hi");
        let result = result.as_ref().unwrap();
        assert_eq!(result.output.as_deref(), Some("hi\nwarn"));
        assert!(matches!(
            result.exit_status,
            Some(CommandExitStatus::ExitCode { code: 0 })
        ));
    }

    #[tokio::test]
    async fn exec_command_with_nonzero_exit_fails() {
        let run = run(&[exec_begin("call_1", &["false"]), exec_end("call_1", 2, "")]).await;
        let (_, action, status) = tool_use(&run.entries[0]);
        assert!(matches!(status, ToolStatus::Failed));
        let ActionType::CommandRun { result, .. } = action else {
            panic!("expected command run");
        };
        assert!(matches!(
            result.as_ref().unwrap().exit_status,
            Some(CommandExitStatus::ExitCode { code: 2 })
        ));
    }

    #[tokio::test]
    async fn exec_end_without_begin_and_empty_command_are_ignored() {
        let run = run(&[exec_end("nope", 0, "x"), exec_begin("call_2", &[])]).await;
        assert!(run.entries.is_empty(), "{:?}", run.entries);
    }

    #[tokio::test]
    async fn exec_approval_request_adds_an_awaiting_command_entry() {
        let run = run(&[ev(json!({
            "type": "exec_approval_request",
            "call_id": "call_9",
            "turn_id": "t1",
            "command": ["rm", "-rf", "build"],
            "cwd": WT,
            "reason": "needs write access",
            "parsed_cmd": [],
        }))])
        .await;
        assert_eq!(run.entries.len(), 1);
        let entry = &run.entries[0];
        assert_eq!(entry.content, "rm -rf build");
        assert!(matches!(tool_use(entry).2, ToolStatus::Created));
    }

    /// Suspected bug: the entry created for `exec_approval_request` comes from
    /// `CommandState::default()`, so its `tool_call_id` metadata is `""`. The
    /// approvals service (`find_matching_tool_use` in
    /// `crates/services/src/services/approvals.rs`) matches the pending
    /// approval to an entry by that id, so it cannot find this one.
    #[tokio::test]
    #[ignore = "suspected bug: approval entry has an empty tool_call_id"]
    async fn exec_approval_request_entry_carries_the_call_id() {
        let run = run(&[ev(json!({
            "type": "exec_approval_request",
            "call_id": "call_9",
            "turn_id": "t1",
            "command": ["rm", "-rf", "build"],
            "cwd": WT,
            "parsed_cmd": [],
        }))])
        .await;
        assert_eq!(tool_call_id(&run.entries[0]).as_deref(), Some("call_9"));
    }

    #[tokio::test]
    async fn exec_approval_request_without_command_uses_reason() {
        let run = run(&[ev(json!({
            "type": "exec_approval_request",
            "call_id": "call_9",
            "turn_id": "t1",
            "command": [],
            "cwd": WT,
            "reason": "network access",
            "parsed_cmd": [],
        }))])
        .await;
        assert_eq!(run.entries[0].content, "network access");
    }

    /// Suspected bug: when Codex asks for approval before running a command
    /// (`exec_approval_request` then `exec_command_begin` with the same
    /// `call_id`), `ExecCommandBegin` inserts a fresh `CommandState` instead of
    /// reusing the one the approval created, so the conversation shows the
    /// command twice and the first copy never leaves `created`.
    #[tokio::test]
    #[ignore = "suspected bug: approved commands are shown twice"]
    async fn approved_command_reuses_the_approval_entry() {
        let run = run(&[
            ev(json!({
                "type": "exec_approval_request",
                "call_id": "call_9",
                "turn_id": "t1",
                "command": ["cargo", "build"],
                "cwd": WT,
                "parsed_cmd": [],
            })),
            exec_begin("call_9", &["cargo", "build"]),
            exec_end("call_9", 0, "ok"),
        ])
        .await;
        assert_eq!(run.entries.len(), 1, "{:#?}", run.entries);
        assert!(matches!(tool_use(&run.entries[0]).2, ToolStatus::Success));
    }

    #[tokio::test]
    async fn mcp_tool_call_with_text_result_succeeds() {
        let run = run(&[
            mcp_begin("mcp_1"),
            mcp_end(
                "mcp_1",
                json!({ "Ok": { "content": [
                    { "type": "text", "text": "task A" },
                    { "type": "text", "text": "task B" }
                ] } }),
            ),
        ])
        .await;

        assert_eq!(run.entries.len(), 1);
        let statuses: Vec<_> = run.versions[&0]
            .iter()
            .map(|e| status_name(tool_use(e).2))
            .collect();
        assert_eq!(statuses, vec!["created", "success"]);

        let entry = &run.entries[0];
        assert_eq!(entry.content, "list_tasks");
        let (tool_name, action, _) = tool_use(entry);
        assert_eq!(tool_name, "mcp:vibe_kanban:list_tasks");
        let ActionType::Tool {
            arguments, result, ..
        } = action
        else {
            panic!("expected generic tool, got {action:?}");
        };
        assert_eq!(arguments, &Some(json!({ "project_id": "p1" })));
        let result = result.as_ref().unwrap();
        assert!(matches!(result.r#type, ToolResultValueType::Markdown));
        assert_eq!(result.value, json!("task A\ntask B"));
    }

    #[tokio::test]
    async fn mcp_tool_call_errors_fail() {
        let run = run(&[
            mcp_begin("a"),
            mcp_end(
                "a",
                json!({ "Ok": { "content": [{ "type": "text", "text": "boom" }], "isError": true } }),
            ),
            mcp_begin("b"),
            mcp_end("b", json!({ "Err": "server unavailable" })),
        ])
        .await;
        assert_eq!(run.entries.len(), 2);
        for entry in &run.entries {
            assert!(matches!(tool_use(entry).2, ToolStatus::Failed));
        }
        let ActionType::Tool { result, .. } = tool_use(&run.entries[1]).1 else {
            panic!("expected generic tool");
        };
        assert_eq!(result.as_ref().unwrap().value, json!("server unavailable"));
    }

    #[tokio::test]
    async fn mcp_tool_call_with_non_text_content_is_json() {
        let run = run(&[
            mcp_begin("a"),
            mcp_end(
                "a",
                json!({ "Ok": {
                    "content": [{ "type": "image", "data": "AAAA", "mimeType": "image/png" }],
                    "structuredContent": { "count": 2 }
                } }),
            ),
        ])
        .await;
        let ActionType::Tool { result, .. } = tool_use(&run.entries[0]).1 else {
            panic!("expected generic tool");
        };
        let result = result.as_ref().unwrap();
        assert!(matches!(result.r#type, ToolResultValueType::Json));
        assert_eq!(result.value, json!({ "count": 2 }));
    }

    #[tokio::test]
    async fn patch_apply_maps_each_file_and_its_change_kind() {
        let run = run(&[
            ev(json!({
                "type": "patch_apply_begin",
                "call_id": "patch_1",
                "turn_id": "t1",
                "auto_approved": true,
                "changes": {
                    format!("{WT}/src/new.rs"): { "type": "add", "content": "fn main() {}\n" },
                }
            })),
            ev(json!({
                "type": "patch_apply_end",
                "call_id": "patch_1",
                "turn_id": "t1",
                "stdout": "Success",
                "stderr": "",
                "success": true,
            })),
            ev(json!({
                "type": "patch_apply_begin",
                "call_id": "patch_2",
                "turn_id": "t1",
                "auto_approved": true,
                "changes": {
                    format!("{WT}/old.txt"): { "type": "delete", "content": "bye\n" },
                }
            })),
            ev(json!({
                "type": "patch_apply_begin",
                "call_id": "patch_3",
                "turn_id": "t1",
                "auto_approved": true,
                "changes": {
                    format!("{WT}/a.rs"): {
                        "type": "update",
                        "unified_diff": "@@ -1 +1 @@\n-a\n+b\n",
                        "move_path": format!("{WT}/b.rs"),
                    },
                }
            })),
            ev(json!({
                "type": "patch_apply_end",
                "call_id": "patch_3",
                "turn_id": "t1",
                "stdout": "",
                "stderr": "conflict",
                "success": false,
            })),
        ])
        .await;

        assert_eq!(run.entries.len(), 3);

        let (tool_name, action, status) = tool_use(&run.entries[0]);
        assert_eq!(tool_name, "edit");
        assert!(matches!(status, ToolStatus::Success));
        assert_eq!(run.entries[0].content, "src/new.rs");
        assert_eq!(tool_call_id(&run.entries[0]).as_deref(), Some("patch_1"));
        let ActionType::FileEdit { path, changes } = action else {
            panic!("expected file edit");
        };
        assert_eq!(path, "src/new.rs");
        assert!(matches!(
            changes.as_slice(),
            [FileChange::Write { content }] if content == "fn main() {}\n"
        ));

        // No patch_apply_end for patch_2: still in progress.
        let (_, action, status) = tool_use(&run.entries[1]);
        assert!(matches!(status, ToolStatus::Created));
        assert!(matches!(
            action,
            ActionType::FileEdit { path, changes }
                if path == "old.txt" && matches!(changes.as_slice(), [FileChange::Delete])
        ));

        let (_, action, status) = tool_use(&run.entries[2]);
        assert!(matches!(status, ToolStatus::Failed));
        let ActionType::FileEdit { path, changes } = action else {
            panic!("expected file edit");
        };
        assert_eq!(path, "a.rs");
        match changes.as_slice() {
            [
                FileChange::Rename { new_path },
                FileChange::Edit {
                    unified_diff,
                    has_line_numbers: true,
                },
            ] => {
                assert_eq!(new_path, "b.rs");
                assert!(unified_diff.contains("-a\n+b"), "{unified_diff}");
            }
            other => panic!("unexpected changes {other:?}"),
        }
    }

    #[tokio::test]
    async fn patch_approval_then_apply_reuses_the_same_entry() {
        let changes = json!({
            format!("{WT}/lib.rs"): { "type": "add", "content": "x" },
        });
        let run = run(&[
            ev(json!({
                "type": "apply_patch_approval_request",
                "call_id": "patch_1",
                "turn_id": "t1",
                "changes": changes,
            })),
            ev(json!({
                "type": "patch_apply_begin",
                "call_id": "patch_1",
                "turn_id": "t1",
                "auto_approved": false,
                "changes": changes,
            })),
            ev(json!({
                "type": "patch_apply_end",
                "call_id": "patch_1",
                "turn_id": "t1",
                "stdout": "",
                "stderr": "",
                "success": true,
            })),
        ])
        .await;
        assert_eq!(run.entries.len(), 1, "{:#?}", run.entries);
        assert_eq!(run.versions[&0].len(), 3);
        assert!(matches!(tool_use(&run.entries[0]).2, ToolStatus::Success));
    }

    #[tokio::test]
    async fn web_search_fills_in_query_on_end() {
        let run = run(&[
            ev(json!({ "type": "web_search_begin", "call_id": "ws_1" })),
            ev(json!({ "type": "web_search_end", "call_id": "ws_1", "query": "rust serde flatten" })),
        ])
        .await;
        assert_eq!(run.entries.len(), 1);
        let first = &run.versions[&0][0];
        assert_eq!(first.content, "Web search");
        assert!(matches!(tool_use(first).2, ToolStatus::Created));

        let entry = &run.entries[0];
        let (tool_name, action, status) = tool_use(entry);
        assert_eq!(tool_name, "web_search");
        assert!(matches!(status, ToolStatus::Success));
        assert!(matches!(action, ActionType::WebFetch { url } if url == "rust serde flatten"));
        assert_eq!(entry.content, "rust serde flatten");
    }

    #[tokio::test]
    async fn view_image_is_a_relative_file_read() {
        let run = run(&[ev(json!({
            "type": "view_image_tool_call",
            "call_id": "img",
            "path": format!("{WT}/docs/shot.png"),
        }))])
        .await;
        let (tool_name, action, status) = tool_use(&run.entries[0]);
        assert_eq!(tool_name, "view_image");
        assert!(matches!(status, ToolStatus::Success));
        assert!(matches!(action, ActionType::FileRead { path } if path == "docs/shot.png"));
    }

    #[tokio::test]
    async fn plan_update_becomes_todo_list() {
        let run = run(&[
            ev(json!({
                "type": "plan_update",
                "explanation": "  Fixing the parser  ",
                "plan": [
                    { "step": "Write test", "status": "completed" },
                    { "step": "Fix bug", "status": "in_progress" },
                    { "step": "Ship", "status": "pending" }
                ]
            })),
            ev(json!({
                "type": "plan_update",
                "plan": [{ "step": "Only step", "status": "pending" }]
            })),
            ev(json!({ "type": "plan_update", "explanation": "   ", "plan": [] })),
        ])
        .await;

        let contents: Vec<_> = run.entries.iter().map(|e| e.content.as_str()).collect();
        assert_eq!(
            contents,
            vec![
                "Fixing the parser",
                "Plan updated (1 steps)",
                "Plan updated"
            ]
        );
        let (tool_name, action, _) = tool_use(&run.entries[0]);
        assert_eq!(tool_name, "plan");
        let ActionType::TodoManagement { todos, operation } = action else {
            panic!("expected todo management");
        };
        assert_eq!(operation, "update");
        let todos: Vec<_> = todos
            .iter()
            .map(|t| (t.content.as_str(), t.status.as_str()))
            .collect();
        assert_eq!(
            todos,
            vec![
                ("Write test", "completed"),
                ("Fix bug", "in_progress"),
                ("Ship", "pending")
            ]
        );
    }

    #[tokio::test]
    async fn warnings_errors_and_background_events() {
        let run = run(&[
            ev(json!({ "type": "warning", "message": "slow down" })),
            ev(json!({ "type": "error", "message": "quota exceeded" })),
            ev(json!({ "type": "stream_error", "message": "reconnecting" })),
            ev(json!({ "type": "background_event", "message": "indexing" })),
            ev(json!({ "type": "context_compacted" })),
        ])
        .await;
        let got: Vec<_> = run
            .entries
            .iter()
            .map(|e| (entry_kind(e), e.content.clone()))
            .collect();
        assert_eq!(got.len(), 5, "{got:?}");
        assert_eq!(got[0], ("error_message".into(), "slow down".into()));
        assert_eq!(got[1].0, "error_message");
        assert!(
            got[1].1.starts_with("Error: quota exceeded"),
            "{}",
            got[1].1
        );
        assert_eq!(got[2].0, "error_message");
        assert!(got[2].1.starts_with("Stream error: reconnecting"));
        assert_eq!(
            got[3],
            ("system_message".into(), "Background event: indexing".into())
        );
        assert_eq!(
            got[4],
            ("system_message".into(), "Context compacted".into())
        );
    }

    #[tokio::test]
    async fn token_count_reports_last_turn_usage() {
        let usage = |total: i64| {
            json!({
                "input_tokens": total - 10,
                "cached_input_tokens": 0,
                "output_tokens": 10,
                "reasoning_output_tokens": 0,
                "total_tokens": total
            })
        };
        let run = run(&[
            ev(json!({ "type": "token_count", "info": null, "rate_limits": null })),
            ev(json!({
                "type": "token_count",
                "info": {
                    "total_token_usage": usage(90_000),
                    "last_token_usage": usage(12_345),
                    "model_context_window": 272_000
                },
                "rate_limits": null
            })),
        ])
        .await;
        assert_eq!(run.entries.len(), 1);
        let NormalizedEntryType::TokenUsageInfo(info) = &run.entries[0].entry_type else {
            panic!("expected token usage, got {:?}", run.entries[0]);
        };
        assert_eq!(info.total_tokens, 12_345);
        assert_eq!(info.model_context_window, 272_000);
    }

    #[tokio::test]
    async fn session_configured_event_records_session_and_model() {
        let session_id = "0199a213-81c0-7800-8aa1-bbab2a035a53";
        let run = run(&[ev(json!({
            "type": "session_configured",
            "session_id": session_id,
            "model": "gpt-5-codex",
            "model_provider_id": "openai",
            "approval_policy": "on-request",
            "sandbox_policy": { "type": "read-only" },
            "cwd": WT,
            "reasoning_effort": "high",
            "history_log_id": 0,
            "history_entry_count": 0,
            "rollout_path": "/tmp/rollout.jsonl"
        }))])
        .await;
        assert_eq!(run.session_ids, vec![session_id.to_string()]);
        assert_eq!(run.entries.len(), 1);
        assert_eq!(
            run.entries[0].content,
            "model: gpt-5-codex  reasoning effort: high"
        );
    }

    #[tokio::test]
    async fn session_configured_server_notification_records_session() {
        let session_id = "0199a213-81c0-7800-8aa1-bbab2a035a53";
        let run = run(&[json!({
            "method": "sessionConfigured",
            "params": {
                "sessionId": session_id,
                "model": "gpt-5",
                "reasoningEffort": null,
                "historyLogId": 1,
                "historyEntryCount": 2,
                "initialMessages": null,
                "rolloutPath": "/tmp/rollout.jsonl"
            }
        })
        .to_string()])
        .await;
        assert_eq!(run.session_ids, vec![session_id.to_string()]);
        assert_eq!(run.entries.len(), 1);
        assert_eq!(run.entries[0].content, "model: gpt-5");
    }

    #[tokio::test]
    async fn truncated_session_configured_line_still_yields_session_id() {
        let session_id = "0199a213-81c0-7800-8aa1-bbab2a035a53";
        // Cut off mid-way, as happens when the line holds a long history.
        let line = format!(
            r#"{{"method":"sessionConfigured","params":{{"sessionId":"{session_id}","model":"gpt-5","initialMessages":[{{"type":"user_mess"#
        );
        let run = run(&[
            line,
            r#"{"method":"sessionConfigured","params":{"sessionId":"not-a-uuid"#.to_string(),
        ])
        .await;
        assert_eq!(run.session_ids, vec![session_id.to_string()]);
        assert!(run.entries.is_empty());
    }

    #[tokio::test]
    async fn new_conversation_response_takes_session_id_from_rollout_path() {
        let run = run(&[json!({
            "id": 1,
            "result": {
                "conversationId": "0199a213-81c0-7800-8aa1-bbab2a035a53",
                "model": "gpt-5-codex",
                "reasoningEffort": "low",
                "rolloutPath": "/home/u/.codex/sessions/2025/10/01/rollout-2025-10-01T10-00-00-0199a213-81c0-7800-8aa1-bbab2a035a54.jsonl"
            }
        })
        .to_string()])
        .await;
        assert_eq!(
            run.session_ids,
            vec!["0199a213-81c0-7800-8aa1-bbab2a035a54".to_string()]
        );
        assert_eq!(
            run.entries[0].content,
            "model: gpt-5-codex  reasoning effort: low"
        );
    }

    #[tokio::test]
    async fn vk_written_errors_and_approvals() {
        let run = run(&[
            Error::launch_error("codex not found".into()).raw(),
            Error::auth_required("run codex login".into()).raw(),
            Approval::approval_response(
                "c1".into(),
                "codex.exec_command".into(),
                ApprovalStatus::Denied {
                    reason: Some("  not that one  ".into()),
                },
            )
            .raw(),
            Approval::approval_response(
                "c2".into(),
                "codex.apply_patch".into(),
                ApprovalStatus::Denied { reason: None },
            )
            .raw(),
            Approval::approval_response("c3".into(), "x".into(), ApprovalStatus::Approved).raw(),
            Approval::approval_response("c4".into(), "x".into(), ApprovalStatus::Pending).raw(),
            Approval::approval_response(
                "c5".into(),
                "custom_tool".into(),
                ApprovalStatus::TimedOut,
            )
            .raw(),
        ])
        .await;

        assert_eq!(run.entries.len(), 5, "{:#?}", run.entries);
        assert!(matches!(
            run.entries[0].entry_type,
            NormalizedEntryType::ErrorMessage {
                error_type: NormalizedEntryError::Other
            }
        ));
        assert_eq!(run.entries[0].content, "codex not found");
        assert!(matches!(
            run.entries[1].entry_type,
            NormalizedEntryType::ErrorMessage {
                error_type: NormalizedEntryError::SetupRequired
            }
        ));
        assert!(matches!(
            &run.entries[2].entry_type,
            NormalizedEntryType::UserFeedback { denied_tool } if denied_tool == "Exec Command"
        ));
        assert_eq!(run.entries[2].content, "not that one");
        assert!(matches!(
            &run.entries[3].entry_type,
            NormalizedEntryType::UserFeedback { denied_tool } if denied_tool == "Edit"
        ));
        assert_eq!(run.entries[3].content, "User denied this tool use request");
        assert_eq!(
            run.entries[4].content,
            "Approval timed out for tool custom_tool"
        );
    }

    #[tokio::test]
    async fn malformed_and_unknown_lines_are_skipped() {
        let run = run(&[
            "not json at all".to_string(),
            "{}".to_string(),
            r#"{"method":"codex/event/agent_message","params":{"msg":{"type":"agent_message""#
                .to_string(),
            json!({ "method": "account/updated", "params": {} }).to_string(),
            json!({ "method": "codex/event/x", "params": { "msg": { "type": "brand_new_event" } } })
                .to_string(),
            json!({ "method": "codex/event/x", "params": { "no_msg": true } }).to_string(),
            ev(json!({ "type": "turn_started", "model_context_window": 1000 })),
            ev(json!({ "type": "agent_message", "message": "still here" })),
        ])
        .await;
        assert_eq!(run.entries.len(), 1, "{:#?}", run.entries);
        assert_eq!(run.entries[0].content, "still here");
    }

    #[tokio::test]
    async fn stderr_is_normalized_inline_as_error() {
        let store = Arc::new(MsgStore::new());
        store.push_stdout(format!(
            "{}\n",
            ev(json!({ "type": "agent_message", "message": "before" }))
        ));
        store.push_stderr("\u{1b}[31mpanic: oh no\u{1b}[0m\n");
        store.push_finished();
        let run = crate::logs::utils::test_support::run_normalizer_on(store, |s| {
            normalize_logs(s, Path::new(WT))
        })
        .await;
        let got: Vec<_> = run
            .entries
            .iter()
            .map(|e| (entry_kind(e), e.content.trim().to_string()))
            .collect();
        assert_eq!(
            got,
            vec![
                ("assistant_message".into(), "before".into()),
                ("error_message".into(), "panic: oh no".into()),
            ]
        );
    }

    #[test]
    fn build_command_output_sections() {
        let cases: &[(Option<&str>, Option<&str>, Option<&str>)] = &[
            (None, None, None),
            (Some("  \n"), Some(""), None),
            (Some(" out \n"), None, Some("stdout:\nout")),
            (None, Some("err\n"), Some("stderr:\nerr")),
            (Some("o"), Some("e"), Some("stdout:\no\n\nstderr:\ne")),
        ];
        for (stdout, stderr, expected) in cases {
            assert_eq!(
                build_command_output(*stdout, *stderr).as_deref(),
                *expected,
                "stdout={stdout:?} stderr={stderr:?}"
            );
        }
    }

    #[test]
    fn todo_status_strings() {
        assert_eq!(format_todo_status(&StepStatus::Pending), "pending");
        assert_eq!(format_todo_status(&StepStatus::InProgress), "in_progress");
        assert_eq!(format_todo_status(&StepStatus::Completed), "completed");
    }

    #[test]
    fn approval_display_tool_names() {
        let name = |tool: &str| {
            Approval::approval_response("c".into(), tool.into(), ApprovalStatus::Approved)
                .display_tool_name()
        };
        assert_eq!(name("codex.exec_command"), "Exec Command");
        assert_eq!(name("codex.apply_patch"), "Edit");
        assert_eq!(name("mcp.foo"), "mcp.foo");
    }

    #[test]
    fn file_changes_outside_worktree_keep_absolute_path() {
        let mut changes = HashMap::new();
        changes.insert(
            PathBuf::from("/elsewhere/x.txt"),
            CodexProtoFileChange::Add {
                content: "x".into(),
            },
        );
        let normalized = normalize_file_changes(WT, &changes);
        assert_eq!(normalized.len(), 1);
        assert_eq!(normalized[0].0, "/elsewhere/x.txt");
    }
}
