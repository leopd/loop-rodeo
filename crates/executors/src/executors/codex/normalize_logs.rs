//! Turns the Codex app-server's v2 notifications (`item/*`, `turn/*`) into
//! LR conversation entries.
//!
//! The log holds the JSON lines Codex writes, plus lines LR writes itself:
//! [`Error`], [`Approval`] and [`StaticReply`]. Entries are keyed by Codex's
//! item id: an item is created on `item/started`, grows with its deltas and is
//! settled on `item/completed`.

use std::{collections::HashMap, path::Path, sync::Arc};

use futures::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use workspace_utils::{
    approvals::ApprovalStatus, diff::normalize_unified_diff, msg_store::MsgStore,
    path::make_path_relative,
};

use super::protocol::{
    DeltaNotification, ErrorNotification, FileUpdateChange, ItemNotification, ItemStatus,
    JSONRPCMessage, JSONRPCNotification, JSONRPCRequest, McpToolCallError, McpToolCallResult,
    PatchChangeKind, PlanStepStatus, PlanUpdatedNotification, ThreadItem, ThreadResponse,
    TokenUsageNotification, TurnCompletedNotification, TurnStatus, UserInputParams,
    WarningNotification, notification, server_request,
};
use crate::{
    approvals::ToolCallMetadata,
    executors::codex::client::question_specs,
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

fn entry(entry_type: NormalizedEntryType, content: impl Into<String>) -> NormalizedEntry {
    NormalizedEntry {
        timestamp: None,
        entry_type,
        content: content.into(),
        metadata: None,
    }
}

fn tool_metadata(item_id: &str) -> Option<Value> {
    serde_json::to_value(ToolCallMetadata {
        tool_call_id: item_id.to_string(),
    })
    .ok()
}

fn error_entry(content: impl Into<String>) -> NormalizedEntry {
    entry(
        NormalizedEntryType::ErrorMessage {
            error_type: NormalizedEntryError::Other,
        },
        content,
    )
}

/// Streamed text (an agent message or reasoning) for one item.
struct TextState {
    index: Option<usize>,
    kind: TextKind,
    /// Reasoning summaries, shown in preference to raw reasoning.
    text: String,
    raw: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TextKind {
    Assistant,
    Thinking,
}

impl TextState {
    fn new(kind: TextKind) -> Self {
        Self {
            index: None,
            kind,
            text: String::new(),
            raw: String::new(),
        }
    }

    fn shown(&self) -> &str {
        if self.text.trim().is_empty() {
            &self.raw
        } else {
            &self.text
        }
    }

    /// Add or update the entry. Text that is still empty is not shown.
    fn publish(&mut self, msg_store: &Arc<MsgStore>, entry_index: &EntryIndexProvider) {
        if self.shown().trim().is_empty() {
            return;
        }
        let normalized = entry(
            match self.kind {
                TextKind::Assistant => NormalizedEntryType::AssistantMessage,
                TextKind::Thinking => NormalizedEntryType::Thinking,
            },
            self.shown().to_string(),
        );
        match self.index {
            Some(index) => upsert_normalized_entry(msg_store, index, normalized, false),
            None => self.index = Some(add_normalized_entry(msg_store, entry_index, normalized)),
        }
    }
}

struct CommandState {
    index: usize,
    item_id: String,
    command: String,
    output: String,
    exit_code: Option<i32>,
    status: ToolStatus,
}

impl ToNormalizedEntry for CommandState {
    fn to_normalized_entry(&self) -> NormalizedEntry {
        let output = self.output.trim();
        NormalizedEntry {
            metadata: tool_metadata(&self.item_id),
            ..entry(
                NormalizedEntryType::ToolUse {
                    tool_name: "bash".to_string(),
                    action_type: ActionType::CommandRun {
                        command: self.command.clone(),
                        result: Some(CommandRunResult {
                            exit_status: self
                                .exit_code
                                .map(|code| CommandExitStatus::ExitCode { code }),
                            output: (!output.is_empty()).then(|| output.to_string()),
                        }),
                    },
                    status: self.status.clone(),
                },
                self.command.clone(),
            )
        }
    }
}

struct PatchEntry {
    index: usize,
    item_id: String,
    path: String,
    changes: Vec<FileChange>,
    status: ToolStatus,
}

impl ToNormalizedEntry for PatchEntry {
    fn to_normalized_entry(&self) -> NormalizedEntry {
        NormalizedEntry {
            metadata: tool_metadata(&self.item_id),
            ..entry(
                NormalizedEntryType::ToolUse {
                    tool_name: "edit".to_string(),
                    action_type: ActionType::FileEdit {
                        path: self.path.clone(),
                        changes: self.changes.clone(),
                    },
                    status: self.status.clone(),
                },
                self.path.clone(),
            )
        }
    }
}

struct McpToolState {
    index: usize,
    server: String,
    tool: String,
    arguments: Value,
    result: Option<ToolResult>,
    status: ToolStatus,
}

impl ToNormalizedEntry for McpToolState {
    fn to_normalized_entry(&self) -> NormalizedEntry {
        let tool_name = format!("mcp:{}:{}", self.server, self.tool);
        entry(
            NormalizedEntryType::ToolUse {
                tool_name: tool_name.clone(),
                action_type: ActionType::Tool {
                    tool_name,
                    arguments: Some(self.arguments.clone()),
                    result: self.result.clone(),
                },
                status: self.status.clone(),
            },
            self.tool.clone(),
        )
    }
}

struct WebSearchState {
    index: usize,
    query: String,
    status: ToolStatus,
}

impl ToNormalizedEntry for WebSearchState {
    fn to_normalized_entry(&self) -> NormalizedEntry {
        let query = self.query.trim();
        entry(
            NormalizedEntryType::ToolUse {
                tool_name: "web_search".to_string(),
                action_type: ActionType::WebFetch {
                    url: if query.is_empty() { "..." } else { query }.to_string(),
                },
                status: self.status.clone(),
            },
            if query.is_empty() {
                "Web search"
            } else {
                query
            },
        )
    }
}

struct LogState {
    msg_store: Arc<MsgStore>,
    entry_index: EntryIndexProvider,
    worktree_path: String,
    texts: HashMap<String, TextState>,
    commands: HashMap<String, CommandState>,
    patches: HashMap<String, Vec<PatchEntry>>,
    mcp_tools: HashMap<String, McpToolState>,
    web_searches: HashMap<String, WebSearchState>,
    /// The last error shown, so a failed turn doesn't repeat it.
    last_error: Option<String>,
    /// The last assistant message, so a review's result isn't shown twice.
    last_assistant: Option<String>,
}

pub fn normalize_logs(msg_store: Arc<MsgStore>, worktree_path: &Path) {
    let entry_index = EntryIndexProvider::start_from(&msg_store);
    let worktree_path = worktree_path.to_string_lossy().to_string();
    tokio::spawn(async move {
        let mut stdout_lines = stdout_lines_with_inline_stderr(
            msg_store.clone(),
            stderr_log_processor(entry_index.clone()),
        );
        let mut state = LogState {
            msg_store,
            entry_index,
            worktree_path,
            texts: HashMap::new(),
            commands: HashMap::new(),
            patches: HashMap::new(),
            mcp_tools: HashMap::new(),
            web_searches: HashMap::new(),
            last_error: None,
            last_assistant: None,
        };
        while let Some(Ok(line)) = stdout_lines.next().await {
            state.handle_line(&line);
        }
    });
}

impl LogState {
    fn add(&self, normalized: NormalizedEntry) -> usize {
        add_normalized_entry(&self.msg_store, &self.entry_index, normalized)
    }

    fn replace(&self, index: usize, normalized: NormalizedEntry) {
        replace_normalized_entry(&self.msg_store, index, normalized);
    }

    fn relative(&self, path: &str) -> String {
        make_path_relative(path, &self.worktree_path)
    }

    fn add_error(&mut self, message: String) {
        self.last_error = Some(message.clone());
        self.add(error_entry(message));
    }

    fn handle_line(&mut self, line: &str) {
        if let Ok(error) = serde_json::from_str::<Error>(line) {
            self.add(error.to_normalized_entry());
            return;
        }
        if let Ok(reply) = serde_json::from_str::<StaticReply>(line) {
            self.add(reply.to_normalized_entry());
            return;
        }
        if let Ok(approval) = serde_json::from_str::<Approval>(line) {
            if let Some(normalized) = approval.to_normalized_entry_opt() {
                self.add(normalized);
            }
            return;
        }
        match serde_json::from_str::<JSONRPCMessage>(line) {
            Ok(JSONRPCMessage::Response(response)) => {
                if let Ok(thread) = serde_json::from_value::<ThreadResponse>(response.result) {
                    self.on_thread(thread);
                }
            }
            Ok(JSONRPCMessage::Request(request)) => self.on_server_request(request),
            Ok(JSONRPCMessage::Notification(notification)) => self.on_notification(notification),
            Ok(JSONRPCMessage::Error(_)) | Err(_) => {}
        }
    }

    /// A thread was started or forked: this run's session, and its model.
    fn on_thread(&mut self, thread: ThreadResponse) {
        self.msg_store.push_session_id(thread.thread.id);
        let Some(model) = thread.model else {
            return;
        };
        let mut params = vec![format!("model: {model}")];
        if let Some(effort) = thread.reasoning_effort {
            params.push(format!("reasoning effort: {effort}"));
        }
        self.add(entry(NormalizedEntryType::SystemMessage, params.join("  ")));
    }

    /// Codex asking the user questions has no item of its own, so the question
    /// card is created here, under the id the answer is requested with.
    fn on_server_request(&mut self, request: JSONRPCRequest) {
        if request.method != server_request::USER_INPUT {
            return;
        }
        let Some(params) = request
            .params
            .and_then(|p| serde_json::from_value::<UserInputParams>(p).ok())
        else {
            return;
        };
        let questions = question_specs(&params.questions);
        let Some(first) = questions.first() else {
            return;
        };
        let content = first.question.clone();
        self.add(NormalizedEntry {
            metadata: tool_metadata(&params.item_id),
            ..entry(
                NormalizedEntryType::ToolUse {
                    tool_name: "question".to_string(),
                    action_type: ActionType::UserQuestion { questions },
                    status: ToolStatus::Created,
                },
                content,
            )
        });
    }

    fn on_notification(&mut self, notification: JSONRPCNotification) {
        let params = notification.params.unwrap_or(Value::Null);
        match notification.method.as_str() {
            notification::ITEM_STARTED => {
                if let Ok(n) = serde_json::from_value::<ItemNotification>(params) {
                    self.on_item(n.item, false);
                }
            }
            notification::ITEM_COMPLETED => {
                if let Ok(n) = serde_json::from_value::<ItemNotification>(params) {
                    self.on_item(n.item, true);
                }
            }
            notification::AGENT_MESSAGE_DELTA => {
                self.on_text_delta(params, TextKind::Assistant, false);
            }
            notification::REASONING_SUMMARY_DELTA => {
                self.on_text_delta(params, TextKind::Thinking, false);
            }
            notification::REASONING_TEXT_DELTA => {
                self.on_text_delta(params, TextKind::Thinking, true);
            }
            notification::REASONING_SUMMARY_PART_ADDED => {
                if let Some(item_id) = params.get("itemId").and_then(Value::as_str)
                    && let Some(text) = self.texts.get_mut(item_id)
                    && !text.text.is_empty()
                {
                    text.text.push_str("\n\n");
                }
            }
            notification::COMMAND_OUTPUT_DELTA => {
                if let Ok(delta) = serde_json::from_value::<DeltaNotification>(params)
                    && let Some(command) = self.commands.get_mut(&delta.item_id)
                {
                    command.output.push_str(&delta.delta);
                    let normalized = command.to_normalized_entry();
                    let index = command.index;
                    self.replace(index, normalized);
                }
            }
            notification::PLAN_UPDATED => {
                if let Ok(plan) = serde_json::from_value::<PlanUpdatedNotification>(params) {
                    self.on_plan(plan);
                }
            }
            notification::TOKEN_USAGE_UPDATED => {
                if let Ok(usage) = serde_json::from_value::<TokenUsageNotification>(params) {
                    let usage = usage.token_usage;
                    let window = usage.model_context_window.unwrap_or_default();
                    self.add(entry(
                        NormalizedEntryType::TokenUsageInfo(crate::logs::TokenUsageInfo {
                            total_tokens: usage.last.total_tokens as u32,
                            model_context_window: window as u32,
                        }),
                        format!(
                            "Tokens used: {} / Context window: {window}",
                            usage.last.total_tokens
                        ),
                    ));
                }
            }
            notification::ERROR => {
                if let Ok(error) = serde_json::from_value::<ErrorNotification>(params) {
                    let mut message = error.error.message;
                    if let Some(details) = error.error.additional_details.filter(|d| !d.is_empty())
                    {
                        message = format!("{message}\n{details}");
                    }
                    if error.will_retry {
                        self.add(error_entry(format!("Stream error (retrying): {message}")));
                    } else {
                        self.add_error(format!("Error: {message}"));
                    }
                }
            }
            notification::WARNING => {
                if let Ok(warning) = serde_json::from_value::<WarningNotification>(params) {
                    self.add(error_entry(warning.message));
                }
            }
            notification::TURN_COMPLETED => {
                if let Ok(completed) = serde_json::from_value::<TurnCompletedNotification>(params)
                    && completed.turn.status == Some(TurnStatus::Failed)
                    && let Some(error) = completed.turn.error
                {
                    let message = format!("Error: {}", error.message);
                    if self.last_error.as_deref() != Some(message.as_str()) {
                        self.add_error(message);
                    }
                }
            }
            _ => {}
        }
    }

    fn on_text_delta(&mut self, params: Value, kind: TextKind, raw: bool) {
        let Ok(delta) = serde_json::from_value::<DeltaNotification>(params) else {
            return;
        };
        let text = self
            .texts
            .entry(delta.item_id)
            .or_insert_with(|| TextState::new(kind));
        if raw {
            text.raw.push_str(&delta.delta);
        } else {
            text.text.push_str(&delta.delta);
        }
        text.publish(&self.msg_store, &self.entry_index);
    }

    /// Settle an item's text with its final version (empty text is never
    /// shown).
    fn settle_text(&mut self, item_id: &str, kind: TextKind, final_text: String) {
        let mut text = self
            .texts
            .remove(item_id)
            .unwrap_or_else(|| TextState::new(kind));
        if !final_text.trim().is_empty() {
            text.text = final_text;
        }
        text.publish(&self.msg_store, &self.entry_index);
        if kind == TextKind::Assistant && !text.shown().trim().is_empty() {
            self.last_assistant = Some(text.shown().trim().to_string());
        }
    }

    fn on_item(&mut self, item: ThreadItem, completed: bool) {
        match item {
            ThreadItem::AgentMessage { id, text } => {
                if completed {
                    self.settle_text(&id, TextKind::Assistant, text);
                }
            }
            ThreadItem::Reasoning {
                id,
                summary,
                content,
            } => {
                if completed {
                    let summary = summary.join("\n\n");
                    let text = if summary.trim().is_empty() {
                        content.join("\n\n")
                    } else {
                        summary
                    };
                    self.settle_text(&id, TextKind::Thinking, text);
                }
            }
            ThreadItem::Plan { text, .. } => {
                if completed && !text.trim().is_empty() {
                    self.add(entry(
                        NormalizedEntryType::ToolUse {
                            tool_name: "plan".to_string(),
                            action_type: ActionType::PlanPresentation { plan: text.clone() },
                            status: ToolStatus::Success,
                        },
                        text,
                    ));
                }
            }
            ThreadItem::CommandExecution {
                id,
                command,
                command_actions,
                status,
                aggregated_output,
                exit_code,
            } => {
                let display = display_command(&command, &command_actions);
                self.on_command(id, display, status, aggregated_output, exit_code, completed);
            }
            ThreadItem::FileChange {
                id,
                changes,
                status,
            } => self.on_file_change(id, changes, status, completed),
            ThreadItem::McpToolCall {
                id,
                server,
                tool,
                arguments,
                status,
                result,
                error,
            } => self.on_mcp_tool(
                id, server, tool, arguments, status, result, error, completed,
            ),
            ThreadItem::WebSearch { id, query } => {
                let status = if completed {
                    ToolStatus::Success
                } else {
                    ToolStatus::Created
                };
                match self.web_searches.remove(&id) {
                    Some(mut search) => {
                        if !query.trim().is_empty() {
                            search.query = query;
                        }
                        search.status = status;
                        self.replace(search.index, search.to_normalized_entry());
                        if !completed {
                            self.web_searches.insert(id, search);
                        }
                    }
                    None => {
                        let mut search = WebSearchState {
                            index: 0,
                            query,
                            status,
                        };
                        search.index = self.add(search.to_normalized_entry());
                        if !completed {
                            self.web_searches.insert(id, search);
                        }
                    }
                }
            }
            ThreadItem::ImageView { path, .. } => {
                if completed {
                    let path = self.relative(&path);
                    self.add(entry(
                        NormalizedEntryType::ToolUse {
                            tool_name: "view_image".to_string(),
                            action_type: ActionType::FileRead { path: path.clone() },
                            status: ToolStatus::Success,
                        },
                        path,
                    ));
                }
            }
            ThreadItem::ExitedReviewMode { review, .. } => {
                // Codex also sends the review as an agent message; show it
                // here only if that didn't happen.
                if completed
                    && !review.trim().is_empty()
                    && self.last_assistant.as_deref() != Some(review.trim())
                {
                    self.add(entry(NormalizedEntryType::AssistantMessage, review));
                }
            }
            ThreadItem::ContextCompaction { .. } => {
                if completed {
                    self.add(entry(
                        NormalizedEntryType::SystemMessage,
                        "Context compacted",
                    ));
                }
            }
            ThreadItem::Unknown => {}
        }
    }

    fn on_command(
        &mut self,
        id: String,
        command: String,
        status: ItemStatus,
        aggregated_output: Option<String>,
        exit_code: Option<i32>,
        completed: bool,
    ) {
        let mut state = match self.commands.remove(&id) {
            Some(state) => state,
            None => {
                let mut state = CommandState {
                    index: 0,
                    item_id: id.clone(),
                    command,
                    output: String::new(),
                    exit_code: None,
                    status: ToolStatus::Created,
                };
                state.index = self.add(state.to_normalized_entry());
                state
            }
        };
        if completed {
            if let Some(output) = aggregated_output {
                state.output = output;
            }
            state.exit_code = exit_code;
            state.status = match status {
                ItemStatus::Completed if exit_code.unwrap_or(0) == 0 => ToolStatus::Success,
                ItemStatus::Declined => ToolStatus::Denied { reason: None },
                _ => ToolStatus::Failed,
            };
            self.replace(state.index, state.to_normalized_entry());
        } else {
            self.commands.insert(id, state);
        }
    }

    fn on_file_change(
        &mut self,
        id: String,
        changes: Vec<FileUpdateChange>,
        status: ItemStatus,
        completed: bool,
    ) {
        let entry_status = if !completed {
            ToolStatus::Created
        } else {
            match status {
                ItemStatus::Completed => ToolStatus::Success,
                ItemStatus::Declined => ToolStatus::Denied { reason: None },
                _ => ToolStatus::Failed,
            }
        };
        let files: Vec<(String, Vec<FileChange>)> = changes
            .iter()
            .filter_map(|change| self.normalize_file_change(change))
            .collect();

        let mut entries = self.patches.remove(&id).unwrap_or_default();
        // Update the entries already shown in place; add any new files and
        // drop files that are no longer part of the change.
        for (i, (path, file_changes)) in files.into_iter().enumerate() {
            match entries.get_mut(i) {
                Some(existing) => {
                    existing.path = path;
                    existing.changes = file_changes;
                    existing.status = entry_status.clone();
                    self.replace(existing.index, existing.to_normalized_entry());
                }
                None => {
                    let mut new_entry = PatchEntry {
                        index: 0,
                        item_id: id.clone(),
                        path,
                        changes: file_changes,
                        status: entry_status.clone(),
                    };
                    new_entry.index = self.add(new_entry.to_normalized_entry());
                    entries.push(new_entry);
                }
            }
        }
        let kept = changes.len().min(entries.len());
        for stale in entries.drain(kept..) {
            self.msg_store
                .push_patch(ConversationPatch::remove(stale.index));
        }
        if !completed {
            self.patches.insert(id, entries);
        }
    }

    fn normalize_file_change(
        &self,
        change: &FileUpdateChange,
    ) -> Option<(String, Vec<FileChange>)> {
        let path = self.relative(&change.path);
        let file_changes = match &change.kind {
            PatchChangeKind::Add => vec![FileChange::Write {
                content: change.diff.clone(),
            }],
            PatchChangeKind::Delete => vec![FileChange::Delete],
            PatchChangeKind::Update { move_path } => {
                let mut edits = Vec::new();
                if let Some(dest) = move_path {
                    edits.push(FileChange::Rename {
                        new_path: self.relative(dest),
                    });
                }
                if !change.diff.trim().is_empty() {
                    edits.push(FileChange::Edit {
                        unified_diff: normalize_unified_diff(&path, &change.diff),
                        has_line_numbers: true,
                    });
                }
                edits
            }
            PatchChangeKind::Unknown => return None,
        };
        Some((path, file_changes))
    }

    #[allow(clippy::too_many_arguments)]
    fn on_mcp_tool(
        &mut self,
        id: String,
        server: String,
        tool: String,
        arguments: Value,
        status: ItemStatus,
        result: Option<McpToolCallResult>,
        error: Option<McpToolCallError>,
        completed: bool,
    ) {
        let mut state = match self.mcp_tools.remove(&id) {
            Some(state) => state,
            None => {
                let mut state = McpToolState {
                    index: 0,
                    server,
                    tool,
                    arguments,
                    result: None,
                    status: ToolStatus::Created,
                };
                state.index = self.add(state.to_normalized_entry());
                state
            }
        };
        if !completed {
            self.mcp_tools.insert(id, state);
            return;
        }
        if let Some(error) = error {
            state.status = ToolStatus::Failed;
            state.result = Some(ToolResult {
                r#type: ToolResultValueType::Markdown,
                value: Value::String(error.message),
            });
        } else {
            state.status = if status == ItemStatus::Failed {
                ToolStatus::Failed
            } else {
                ToolStatus::Success
            };
            state.result = result.map(mcp_result);
        }
        self.replace(state.index, state.to_normalized_entry());
    }

    fn on_plan(&mut self, plan: PlanUpdatedNotification) {
        let todos: Vec<TodoItem> = plan
            .plan
            .iter()
            .map(|step| TodoItem {
                content: step.step.clone(),
                status: match step.status {
                    PlanStepStatus::Pending | PlanStepStatus::Unknown => "pending",
                    PlanStepStatus::InProgress => "in_progress",
                    PlanStepStatus::Completed => "completed",
                }
                .to_string(),
                priority: None,
            })
            .collect();
        let content = plan
            .explanation
            .map(|text| text.trim().to_string())
            .filter(|text| !text.is_empty())
            .unwrap_or_else(|| {
                if todos.is_empty() {
                    "Plan updated".to_string()
                } else {
                    format!("Plan updated ({} steps)", todos.len())
                }
            });
        self.add(entry(
            NormalizedEntryType::ToolUse {
                tool_name: "plan".to_string(),
                action_type: ActionType::TodoManagement {
                    todos,
                    operation: "update".to_string(),
                },
                status: ToolStatus::Success,
            },
            content,
        ));
    }
}

/// The command as the user would type it. Codex reports commands wrapped in a
/// login shell (`/bin/bash -lc "…"`); its parsed actions carry the script.
fn display_command(command: &str, actions: &[super::protocol::CommandAction]) -> String {
    if let [action] = actions
        && let Some(script) = action.command.as_deref().filter(|c| !c.trim().is_empty())
    {
        return script.to_string();
    }
    if let Some(words) = shlex::split(command)
        && let [shell, flag, script] = words.as_slice()
        && shell.ends_with("sh")
        && flag.starts_with('-')
        && flag.ends_with('c')
    {
        return script.clone();
    }
    command.to_string()
}

/// An MCP tool's result: text content as Markdown, anything else as JSON.
fn mcp_result(result: McpToolCallResult) -> ToolResult {
    let texts: Option<Vec<&str>> = result
        .content
        .iter()
        .map(|block| {
            (block.get("type").and_then(Value::as_str) == Some("text"))
                .then(|| block.get("text").and_then(Value::as_str))
                .flatten()
        })
        .collect();
    match texts {
        Some(texts) if !texts.is_empty() => ToolResult {
            r#type: ToolResultValueType::Markdown,
            value: Value::String(texts.join("\n")),
        },
        _ => ToolResult {
            r#type: ToolResultValueType::Json,
            value: result
                .structured_content
                .unwrap_or(Value::Array(result.content)),
        },
    }
}

/// A reply LR produces itself, without Codex (e.g. `/status`).
#[derive(Serialize, Deserialize, Debug)]
pub enum StaticReply {
    Message { message: String },
    Failure { message: String },
}

impl StaticReply {
    pub fn raw(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }
}

impl ToNormalizedEntry for StaticReply {
    fn to_normalized_entry(&self) -> NormalizedEntry {
        match self {
            StaticReply::Message { message } => {
                entry(NormalizedEntryType::AssistantMessage, message.clone())
            }
            StaticReply::Failure { message } => error_entry(message.clone()),
        }
    }
}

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
    //! `fixtures/*.jsonl` are real Codex 0.180 app-server sessions (LR's own
    //! requests removed, paths and account details scrubbed). The synthetic
    //! lines below follow the same shapes for what those runs did not cover.

    use serde_json::json;

    use super::*;
    use crate::logs::utils::test_support::{NormalizedRun, entry_kind, run_normalizer};

    const WT: &str = "/tmp/wt";

    async fn run<S: AsRef<str>>(lines: &[S]) -> NormalizedRun {
        run_normalizer(lines, |store| normalize_logs(store, Path::new(WT))).await
    }

    fn fixture(name: &str) -> Vec<String> {
        let text = match name {
            "command" => include_str!("fixtures/command_with_approval.jsonl"),
            "files" => include_str!("fixtures/file_changes_with_approval.jsonl"),
            _ => unreachable!(),
        };
        text.lines().map(str::to_string).collect()
    }

    fn notification(method: &str, params: Value) -> String {
        json!({ "method": method, "params": params }).to_string()
    }

    fn item(method: &str, item: Value) -> String {
        notification(
            method,
            json!({ "threadId": "t", "turnId": "u", "item": item }),
        )
    }

    fn started(value: Value) -> String {
        item("item/started", value)
    }

    fn completed(value: Value) -> String {
        item("item/completed", value)
    }

    fn delta(method: &str, item_id: &str, text: &str) -> String {
        notification(
            method,
            json!({ "threadId": "t", "turnId": "u", "itemId": item_id, "delta": text }),
        )
    }

    fn tool_status(entry: &NormalizedEntry) -> ToolStatus {
        match &entry.entry_type {
            NormalizedEntryType::ToolUse { status, .. } => status.clone(),
            other => panic!("not a tool use: {other:?}"),
        }
    }

    fn call_id(entry: &NormalizedEntry) -> String {
        serde_json::from_value::<ToolCallMetadata>(entry.metadata.clone().unwrap())
            .unwrap()
            .tool_call_id
    }

    #[tokio::test]
    async fn a_real_command_run_with_approval() {
        let run = run(&fixture("command")).await;
        assert_eq!(run.session_ids, ["01a2aeed-c28f-7452-9291-a4f3c2cf7477"]);

        let kinds: Vec<String> = run
            .entries
            .iter()
            .map(entry_kind)
            .filter(|k| k != "token_usage_info")
            .collect();
        assert_eq!(kinds, ["system_message", "tool_use", "assistant_message"]);
        assert_eq!(run.entries[0].content, "model: gpt-6-luna");

        let command = run.of_type("tool_use")[0];
        // Shown as typed, not wrapped in `/bin/bash -lc "…"`.
        assert_eq!(command.content, "printf 'hi' > hello.txt && cat hello.txt");
        assert_eq!(tool_status(command), ToolStatus::Success);
        assert_eq!(
            call_id(command),
            "exec-6bc28b29-8947-485a-b284-d117b9b1fbca"
        );
        let NormalizedEntryType::ToolUse {
            action_type: ActionType::CommandRun { result, .. },
            ..
        } = &command.entry_type
        else {
            panic!("not a command");
        };
        let result = result.as_ref().unwrap();
        assert_eq!(result.output.as_deref(), Some("hi"));
        assert!(matches!(
            result.exit_status,
            Some(CommandExitStatus::ExitCode { code: 0 })
        ));

        assert_eq!(run.of_type("assistant_message")[0].content, "done");
        let usage = run.of_type("token_usage_info");
        assert_eq!(usage.len(), 2);
        let NormalizedEntryType::TokenUsageInfo(info) = &usage[1].entry_type else {
            unreachable!()
        };
        assert!(info.total_tokens > 0 && info.model_context_window > 0);
    }

    #[tokio::test]
    async fn a_real_run_with_file_changes() {
        let run = run(&fixture("files")).await;
        let edits: Vec<(String, Vec<FileChange>, ToolStatus)> = run
            .entries
            .iter()
            .filter_map(|e| match &e.entry_type {
                NormalizedEntryType::ToolUse {
                    action_type: ActionType::FileEdit { path, changes },
                    status,
                    ..
                } => Some((path.clone(), changes.clone(), status.clone())),
                _ => None,
            })
            .collect();
        assert_eq!(edits.len(), 3, "{edits:?}");
        assert_eq!(edits[0].0, "hello.txt");
        assert!(matches!(edits[0].1[..], [FileChange::Delete]));
        assert_eq!(edits[1].0, "hello.txt");
        assert!(
            matches!(&edits[1].1[..], [FileChange::Write { content }] if content == "hello world\n")
        );
        assert_eq!(edits[2].0, "notes.md");
        assert!(edits.iter().all(|e| e.2 == ToolStatus::Success));

        // The second command exited 1.
        let statuses: Vec<ToolStatus> = run
            .entries
            .iter()
            .filter(|e| e.content != "hello.txt" && e.content != "notes.md")
            .filter(|e| matches!(e.entry_type, NormalizedEntryType::ToolUse { .. }))
            .map(tool_status)
            .collect();
        assert_eq!(statuses, [ToolStatus::Success, ToolStatus::Failed]);

        // The commentary and the final answer, each shown once, fully.
        let messages: Vec<&str> = run
            .of_type("assistant_message")
            .iter()
            .map(|e| e.content.as_str())
            .collect();
        assert_eq!(
            messages,
            [
                "I\u{2019}ll inspect the workspace instructions and current files, then make both edits with `apply_patch`.",
                "Updated `hello.txt` to \u{201c}hello world\u{201d} and added `notes.md` with one line."
            ]
        );
    }

    #[tokio::test]
    async fn streamed_text_settles_on_the_completed_item() {
        let run = run(&[
            started(json!({ "type": "reasoning", "id": "r1", "summary": [], "content": [] })),
            delta("item/reasoning/summaryTextDelta", "r1", "**Plan**"),
            notification("item/reasoning/summaryPartAdded", json!({ "itemId": "r1" })),
            delta("item/reasoning/summaryTextDelta", "r1", "look first"),
            completed(
                json!({ "type": "reasoning", "id": "r1", "summary": ["**Plan**", "look first"], "content": [] }),
            ),
            started(json!({ "type": "agentMessage", "id": "m1", "text": "" })),
            delta("item/agentMessage/delta", "m1", "Hel"),
            delta("item/agentMessage/delta", "m1", "lo"),
            completed(json!({ "type": "agentMessage", "id": "m1", "text": "Hello." })),
            // Empty items leave nothing behind.
            started(json!({ "type": "agentMessage", "id": "m2", "text": "" })),
            completed(json!({ "type": "agentMessage", "id": "m2", "text": "" })),
            completed(json!({ "type": "reasoning", "id": "r2", "summary": [], "content": [] })),
        ])
        .await;
        let got: Vec<(String, String)> = run
            .entries
            .iter()
            .map(|e| (entry_kind(e), e.content.clone()))
            .collect();
        assert_eq!(
            got,
            [
                ("thinking".into(), "**Plan**\n\nlook first".into()),
                ("assistant_message".into(), "Hello.".into()),
            ]
        );
        // The message streamed into one entry.
        let streamed: Vec<&str> = run.versions[&1]
            .iter()
            .map(|e| e.content.as_str())
            .collect();
        assert_eq!(streamed, ["Hel", "Hello", "Hello."]);
    }

    #[tokio::test]
    async fn raw_reasoning_is_shown_only_without_a_summary() {
        let run = run(&[
            delta("item/reasoning/textDelta", "r1", "raw thoughts"),
            completed(
                json!({ "type": "reasoning", "id": "r1", "summary": [], "content": ["raw thoughts"] }),
            ),
        ])
        .await;
        assert_eq!(run.of_type("thinking")[0].content, "raw thoughts");
    }

    #[tokio::test]
    async fn command_output_streams_and_declines_are_denied() {
        let cmd = |status: &str, exit: Value| {
            json!({ "type": "commandExecution", "id": "c1", "command": "/bin/zsh -lc 'ls -la'",
                    "commandActions": [], "status": status, "aggregatedOutput": null, "exitCode": exit })
        };
        let run = run(&[
            started(cmd("inProgress", Value::Null)),
            delta("item/commandExecution/outputDelta", "c1", "a\n"),
            delta("item/commandExecution/outputDelta", "c1", "b\n"),
            completed(cmd("completed", json!(0))),
            started(
                json!({ "type": "commandExecution", "id": "c2", "command": "rm -rf /",
                            "status": "inProgress" }),
            ),
            completed(
                json!({ "type": "commandExecution", "id": "c2", "command": "rm -rf /",
                              "status": "declined" }),
            ),
        ])
        .await;
        let first = &run.entries[0];
        assert_eq!(first.content, "ls -la");
        let NormalizedEntryType::ToolUse {
            action_type: ActionType::CommandRun { result, .. },
            ..
        } = &first.entry_type
        else {
            unreachable!()
        };
        assert_eq!(result.as_ref().unwrap().output.as_deref(), Some("a\nb"));
        assert_eq!(
            tool_status(&run.entries[1]),
            ToolStatus::Denied { reason: None }
        );
    }

    #[tokio::test]
    async fn file_updates_become_diffs_and_renames() {
        let change = json!({
            "type": "fileChange", "id": "p1", "status": "completed",
            "changes": [{
                "path": format!("{WT}/src/a.rs"),
                "kind": { "type": "update", "move_path": format!("{WT}/src/b.rs") },
                "diff": "@@ -1 +1 @@\n-old\n+new\n"
            }, {
                "path": format!("{WT}/gone.txt"), "kind": { "type": "delete" }, "diff": "x"
            }]
        });
        let run = run(&[completed(change)]).await;
        let NormalizedEntryType::ToolUse {
            action_type: ActionType::FileEdit { path, changes },
            ..
        } = &run.entries[0].entry_type
        else {
            unreachable!()
        };
        assert_eq!(path, "src/a.rs");
        assert!(matches!(&changes[0], FileChange::Rename { new_path } if new_path == "src/b.rs"));
        assert!(
            matches!(&changes[1], FileChange::Edit { unified_diff, .. } if unified_diff.contains("+new"))
        );
        assert_eq!(run.entries[1].content, "gone.txt");
    }

    #[tokio::test]
    async fn mcp_tool_calls_and_web_searches() {
        let mcp = |id: &str, status: &str, result: Value, error: Value| {
            json!({ "type": "mcpToolCall", "id": id, "server": "vibe_kanban", "tool": "list_tasks",
                    "arguments": { "project_id": "p" }, "status": status, "result": result, "error": error })
        };
        let run = run(&[
            started(mcp("m1", "inProgress", Value::Null, Value::Null)),
            completed(mcp(
                "m1",
                "completed",
                json!({ "content": [{ "type": "text", "text": "a" }, { "type": "text", "text": "b" }] }),
                Value::Null,
            )),
            completed(mcp("m2", "failed", Value::Null, json!({ "message": "boom" }))),
            started(json!({ "type": "webSearch", "id": "w1", "query": "" })),
            completed(json!({ "type": "webSearch", "id": "w1", "query": "rust 2026" })),
        ])
        .await;
        let tool = |i: usize| match &run.entries[i].entry_type {
            NormalizedEntryType::ToolUse {
                tool_name,
                action_type: ActionType::Tool { result, .. },
                status,
            } => (tool_name.clone(), result.clone().unwrap(), status.clone()),
            other => panic!("{other:?}"),
        };
        let (name, result, status) = tool(0);
        assert_eq!(name, "mcp:vibe_kanban:list_tasks");
        assert_eq!(result.value, json!("a\nb"));
        assert_eq!(status, ToolStatus::Success);
        let (_, result, status) = tool(1);
        assert_eq!(result.value, json!("boom"));
        assert_eq!(status, ToolStatus::Failed);

        assert_eq!(run.entries[2].content, "rust 2026");
        assert_eq!(tool_status(&run.entries[2]), ToolStatus::Success);
        assert_eq!(run.entries.len(), 3);
    }

    #[tokio::test]
    async fn plans_errors_and_failed_turns() {
        let run = run(&[
            notification(
                "turn/plan/updated",
                json!({ "explanation": null, "plan": [
                    { "step": "read", "status": "completed" },
                    { "step": "write", "status": "inProgress" }
                ]}),
            ),
            notification(
                "error",
                json!({ "error": { "message": "overloaded" }, "willRetry": true }),
            ),
            notification(
                "error",
                json!({ "error": { "message": "quota exceeded" }, "willRetry": false }),
            ),
            // Already reported by the error above: not repeated.
            notification(
                "turn/completed",
                json!({ "turn": { "id": "u", "status": "failed", "error": { "message": "quota exceeded" } } }),
            ),
            notification(
                "turn/completed",
                json!({ "turn": { "id": "v", "status": "failed", "error": { "message": "network down" } } }),
            ),
        ])
        .await;
        let NormalizedEntryType::ToolUse {
            action_type: ActionType::TodoManagement { todos, .. },
            ..
        } = &run.entries[0].entry_type
        else {
            unreachable!()
        };
        let statuses: Vec<&str> = todos.iter().map(|t| t.status.as_str()).collect();
        assert_eq!(statuses, ["completed", "in_progress"]);
        assert_eq!(run.entries[0].content, "Plan updated (2 steps)");

        let errors: Vec<&str> = run
            .of_type("error_message")
            .iter()
            .map(|e| e.content.as_str())
            .collect();
        assert_eq!(
            errors,
            [
                "Stream error (retrying): overloaded",
                "Error: quota exceeded",
                "Error: network down"
            ]
        );
    }

    #[tokio::test]
    async fn questions_get_a_card_under_the_item_id() {
        let request = json!({
            "id": 7,
            "method": "item/tool/requestUserInput",
            "params": { "threadId": "t", "turnId": "u", "itemId": "q1", "isBlocking": true,
                "questions": [{ "id": "db", "header": "Storage", "question": "Which database?",
                    "isOther": true, "isSecret": false,
                    "options": [{ "label": "Postgres", "description": "" }] }] }
        })
        .to_string();
        let run = run(&[request]).await;
        let question = &run.entries[0];
        assert_eq!(question.content, "Which database?");
        assert_eq!(call_id(question), "q1");
        let NormalizedEntryType::ToolUse {
            action_type: ActionType::UserQuestion { questions },
            status,
            ..
        } = &question.entry_type
        else {
            unreachable!()
        };
        assert_eq!(*status, ToolStatus::Created);
        assert_eq!(questions[0].header, "Storage");
        assert_eq!(questions[0].options[0].label, "Postgres");
    }

    #[tokio::test]
    async fn reviews_compaction_lr_lines_and_unknown_items() {
        let run = run(&[
            completed(json!({ "type": "agentMessage", "id": "m", "text": "No issues found." })),
            // The same review again, as Codex 0.180 sends it: not repeated.
            completed(
                json!({ "type": "exitedReviewMode", "id": "y", "review": "No issues found.\n" }),
            ),
            completed(json!({ "type": "exitedReviewMode", "id": "x", "review": "Looks good." })),
            completed(json!({ "type": "contextCompaction", "id": "c" })),
            completed(json!({ "type": "subAgentActivity", "id": "s", "whatever": 1 })),
            completed(json!({ "type": "userMessage", "id": "u", "content": [] })),
            Approval::approval_response(
                "c1".into(),
                "codex.exec_command".into(),
                ApprovalStatus::Denied {
                    reason: Some("use rg".into()),
                },
            )
            .raw(),
            Error::auth_required("log in".into()).raw(),
            "not json at all".to_string(),
        ])
        .await;
        let got: Vec<(String, String)> = run
            .entries
            .iter()
            .map(|e| (entry_kind(e), e.content.clone()))
            .collect();
        assert_eq!(
            got,
            [
                ("assistant_message".into(), "No issues found.".into()),
                ("assistant_message".into(), "Looks good.".into()),
                ("system_message".into(), "Context compacted".into()),
                ("user_feedback".into(), "use rg".into()),
                ("error_message".into(), "log in".into()),
            ]
        );
    }

    #[test]
    fn display_command_unwraps_shell_wrappers() {
        use super::super::protocol::CommandAction;
        let action = |c: &str| CommandAction {
            command: Some(c.to_string()),
        };
        assert_eq!(
            display_command(r#"/bin/bash -lc "ls""#, &[action("ls")]),
            "ls"
        );
        assert_eq!(
            display_command(r#"/bin/bash -lc "cd a && make""#, &[]),
            "cd a && make"
        );
        // Several parsed actions: fall back to unwrapping the script.
        assert_eq!(
            display_command("/bin/zsh -lc 'a | b'", &[action("a"), action("b")]),
            "a | b"
        );
        assert_eq!(display_command("git status", &[]), "git status");
    }
}
