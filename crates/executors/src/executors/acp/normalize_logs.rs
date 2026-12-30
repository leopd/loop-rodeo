use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock},
};

use agent_client_protocol::{self as acp, SessionNotification};
use futures::StreamExt;
use regex::Regex;
use serde::Deserialize;
use workspace_utils::{approvals::ApprovalStatus, msg_store::MsgStore};

pub use super::AcpAgentHarness;
use super::AcpEvent;
use crate::{
    approvals::ToolCallMetadata,
    logs::{
        ActionType, FileChange, NormalizedEntry, NormalizedEntryError, NormalizedEntryType,
        TodoItem, ToolResult, ToolResultValueType, ToolStatus as LogToolStatus,
        stderr_processor::{stderr_log_processor, stdout_lines_with_inline_stderr},
        utils::{ConversationPatch, EntryIndexProvider},
    },
};

pub fn normalize_logs(msg_store: Arc<MsgStore>, worktree_path: &Path) {
    // stderr normalization
    let entry_index = EntryIndexProvider::start_from(&msg_store);

    // stdout normalization (main loop)
    let worktree_path = worktree_path.to_path_buf();
    // Type aliases to simplify complex state types and appease clippy
    tokio::spawn(async move {
        type ToolStates = std::collections::HashMap<String, PartialToolCallData>;

        let mut stored_session_id = false;
        let mut streaming: StreamingState = StreamingState::default();
        let mut tool_states: ToolStates = HashMap::new();

        let mut stdout_lines = stdout_lines_with_inline_stderr(
            msg_store.clone(),
            stderr_log_processor(entry_index.clone()),
        );
        while let Some(Ok(line)) = stdout_lines.next().await {
            if let Some(parsed) = AcpEventParser::parse_line(&line) {
                tracing::trace!("Parsed ACP line: {:?}", parsed);
                match parsed {
                    AcpEvent::SessionStart(id) => {
                        if !stored_session_id {
                            msg_store.push_session_id(id);
                            stored_session_id = true;
                        }
                    }
                    AcpEvent::Error(msg) => {
                        let idx = entry_index.next();
                        let entry = NormalizedEntry {
                            timestamp: None,
                            entry_type: NormalizedEntryType::ErrorMessage {
                                error_type: NormalizedEntryError::Other,
                            },
                            content: msg,
                            metadata: None,
                        };
                        msg_store.push_patch(ConversationPatch::add_normalized_entry(idx, entry));
                    }
                    AcpEvent::Done(_) => {
                        streaming.assistant_text = None;
                        streaming.thinking_text = None;
                    }
                    AcpEvent::Message(content) => {
                        streaming.thinking_text = None;
                        if let agent_client_protocol::ContentBlock::Text(text) = content {
                            let is_new = streaming.assistant_text.is_none();
                            if is_new {
                                if text.text == "\n" {
                                    continue;
                                }
                                let idx = entry_index.next();
                                streaming.assistant_text = Some(StreamingText {
                                    index: idx,
                                    content: String::new(),
                                });
                            }
                            if let Some(ref mut s) = streaming.assistant_text {
                                s.content.push_str(&text.text);
                                let entry = NormalizedEntry {
                                    timestamp: None,
                                    entry_type: NormalizedEntryType::AssistantMessage,
                                    content: s.content.clone(),
                                    metadata: None,
                                };
                                let patch = if is_new {
                                    ConversationPatch::add_normalized_entry(s.index, entry)
                                } else {
                                    ConversationPatch::replace(s.index, entry)
                                };
                                msg_store.push_patch(patch);
                            }
                        }
                    }
                    AcpEvent::Thought(content) => {
                        streaming.assistant_text = None;
                        if let agent_client_protocol::ContentBlock::Text(text) = content {
                            let is_new = streaming.thinking_text.is_none();
                            if is_new {
                                let idx = entry_index.next();
                                streaming.thinking_text = Some(StreamingText {
                                    index: idx,
                                    content: String::new(),
                                });
                            }
                            if let Some(ref mut s) = streaming.thinking_text {
                                s.content.push_str(&text.text);
                                let entry = NormalizedEntry {
                                    timestamp: None,
                                    entry_type: NormalizedEntryType::Thinking,
                                    content: s.content.clone(),
                                    metadata: None,
                                };
                                let patch = if is_new {
                                    ConversationPatch::add_normalized_entry(s.index, entry)
                                } else {
                                    ConversationPatch::replace(s.index, entry)
                                };
                                msg_store.push_patch(patch);
                            }
                        }
                    }
                    AcpEvent::Plan(plan) => {
                        streaming.assistant_text = None;
                        streaming.thinking_text = None;
                        let todos: Vec<TodoItem> = plan
                            .entries
                            .iter()
                            .map(|e| TodoItem {
                                content: e.content.clone(),
                                status: serde_json::to_value(&e.status)
                                    .ok()
                                    .and_then(|v| v.as_str().map(|s| s.to_string()))
                                    .unwrap_or_else(|| "unknown".to_string()),
                                priority: serde_json::to_value(&e.priority)
                                    .ok()
                                    .and_then(|v| v.as_str().map(|s| s.to_string())),
                            })
                            .collect();

                        let idx = entry_index.next();
                        let entry = NormalizedEntry {
                            timestamp: None,
                            entry_type: NormalizedEntryType::ToolUse {
                                tool_name: "plan".to_string(),
                                action_type: ActionType::TodoManagement {
                                    todos,
                                    operation: "update".to_string(),
                                },
                                status: LogToolStatus::Success,
                            },
                            content: "Plan updated".to_string(),
                            metadata: None,
                        };
                        msg_store.push_patch(ConversationPatch::add_normalized_entry(idx, entry));
                    }
                    AcpEvent::AvailableCommands(cmds) => {
                        let mut body = String::from("Available commands:\n");
                        for c in &cmds {
                            body.push_str(&format!("- {}\n", c.name));
                        }
                        let idx = entry_index.next();
                        let entry = NormalizedEntry {
                            timestamp: None,
                            entry_type: NormalizedEntryType::SystemMessage,
                            content: body,
                            metadata: None,
                        };
                        msg_store.push_patch(ConversationPatch::add_normalized_entry(idx, entry));
                    }
                    AcpEvent::CurrentMode(mode_id) => {
                        let idx = entry_index.next();
                        let entry = NormalizedEntry {
                            timestamp: None,
                            entry_type: NormalizedEntryType::SystemMessage,
                            content: format!("Current mode: {}", mode_id.0),
                            metadata: None,
                        };
                        msg_store.push_patch(ConversationPatch::add_normalized_entry(idx, entry));
                    }
                    AcpEvent::RequestPermission(perm) => {
                        if let Ok(tc) = agent_client_protocol::ToolCall::try_from(perm.tool_call) {
                            handle_tool_call(
                                &tc,
                                &worktree_path,
                                &mut streaming,
                                &mut tool_states,
                                &entry_index,
                                &msg_store,
                            );
                        }
                    }
                    AcpEvent::ToolCall(tc) => handle_tool_call(
                        &tc,
                        &worktree_path,
                        &mut streaming,
                        &mut tool_states,
                        &entry_index,
                        &msg_store,
                    ),
                    AcpEvent::ToolUpdate(update) => {
                        let mut update = update;
                        if update.fields.title.is_none() {
                            update.fields.title = tool_states
                                .get(&update.tool_call_id.0.to_string())
                                .map(|s| s.title.clone())
                                .or_else(|| Some("".to_string()));
                        }
                        tracing::trace!("Got tool call update: {:?}", update);
                        if let Ok(tc) = agent_client_protocol::ToolCall::try_from(update.clone()) {
                            handle_tool_call(
                                &tc,
                                &worktree_path,
                                &mut streaming,
                                &mut tool_states,
                                &entry_index,
                                &msg_store,
                            );
                        } else {
                            tracing::debug!("Failed to convert tool call update to ToolCall");
                        }
                    }
                    AcpEvent::ApprovalResponse(resp) => {
                        tracing::trace!("Received approval response: {:?}", resp);
                        if let ApprovalStatus::Denied { reason } = resp.status {
                            let tool_name = tool_states
                                .get(&resp.tool_call_id)
                                .map(|t| {
                                    extract_tool_name_from_id(t.id.0.as_ref())
                                        .unwrap_or_else(|| t.title.clone())
                                })
                                .unwrap_or_default();
                            let idx = entry_index.next();
                            let entry = NormalizedEntry {
                                timestamp: None,
                                entry_type: NormalizedEntryType::UserFeedback {
                                    denied_tool: tool_name,
                                },
                                content: reason
                                    .clone()
                                    .unwrap_or_else(|| {
                                        "User denied this tool use request".to_string()
                                    })
                                    .trim()
                                    .to_string(),
                                metadata: None,
                            };
                            msg_store
                                .push_patch(ConversationPatch::add_normalized_entry(idx, entry));
                        }
                    }
                    AcpEvent::User(_) | AcpEvent::Other(_) => (),
                }
            }
        }

        fn handle_tool_call(
            tc: &agent_client_protocol::ToolCall,
            worktree_path: &Path,
            streaming: &mut StreamingState,
            tool_states: &mut ToolStates,
            entry_index: &EntryIndexProvider,
            msg_store: &Arc<MsgStore>,
        ) {
            streaming.assistant_text = None;
            streaming.thinking_text = None;
            let id = tc.tool_call_id.0.to_string();
            let is_new = !tool_states.contains_key(&id);
            let tool_data = tool_states.entry(id).or_default();
            tool_data.extend(tc, worktree_path);
            if is_new {
                tool_data.index = entry_index.next();
            }
            let action = map_to_action_type(tool_data, worktree_path);
            let entry = NormalizedEntry {
                timestamp: None,
                entry_type: NormalizedEntryType::ToolUse {
                    tool_name: tool_data.title.clone(),
                    action_type: action,
                    status: convert_tool_status(&tool_data.status),
                },
                content: get_tool_content(tool_data),
                metadata: serde_json::to_value(ToolCallMetadata {
                    tool_call_id: tool_data.id.0.to_string(),
                })
                .ok(),
            };
            let patch = if is_new {
                ConversationPatch::add_normalized_entry(tool_data.index, entry)
            } else {
                ConversationPatch::replace(tool_data.index, entry)
            };
            msg_store.push_patch(patch);
        }

        fn map_to_action_type(tc: &PartialToolCallData, worktree_path: &Path) -> ActionType {
            match tc.kind {
                agent_client_protocol::ToolKind::Read => {
                    // Special-case: read_many_files style titles parsed via helper
                    if tc.id.0.starts_with("read_many_files") {
                        let result = collect_text_content(&tc.content).map(|text| ToolResult {
                            r#type: ToolResultValueType::Markdown,
                            value: serde_json::Value::String(text),
                        });
                        return ActionType::Tool {
                            tool_name: "read_many_files".to_string(),
                            arguments: Some(serde_json::Value::String(tc.title.clone())),
                            result,
                        };
                    }
                    ActionType::FileRead {
                        path: tc
                            .path
                            .clone()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .to_string(),
                    }
                }
                agent_client_protocol::ToolKind::Edit => {
                    let changes = extract_file_changes(tc, worktree_path);
                    ActionType::FileEdit {
                        path: tc
                            .path
                            .clone()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .to_string(),
                        changes,
                    }
                }
                agent_client_protocol::ToolKind::Execute => {
                    let command = AcpEventParser::parse_execute_command(tc);
                    // Prefer structured raw_output, else fallback to aggregated text content
                    let completed =
                        matches!(tc.status, agent_client_protocol::ToolCallStatus::Completed);
                    tracing::trace!(
                        "Mapping execute tool call, completed: {}, command: {}",
                        completed,
                        command
                    );
                    // Antigravity reports the real exit code in `rawOutput`
                    // and marks a failed command `completed`.
                    let raw_exit_code = tc
                        .raw_output
                        .as_ref()
                        .and_then(|o| o.get("exit_code"))
                        .and_then(serde_json::Value::as_i64)
                        .and_then(|c| i32::try_from(c).ok());
                    let tc_exit_status = match tc.status {
                        _ if raw_exit_code.is_some() && completed => raw_exit_code
                            .map(|code| crate::logs::CommandExitStatus::ExitCode { code }),
                        agent_client_protocol::ToolCallStatus::Completed => {
                            Some(crate::logs::CommandExitStatus::Success { success: true })
                        }
                        agent_client_protocol::ToolCallStatus::Failed => {
                            Some(crate::logs::CommandExitStatus::Success { success: false })
                        }
                        _ => None,
                    };

                    let result = if let Some(text) = collect_text_content(&tc.content) {
                        Some(crate::logs::CommandRunResult {
                            exit_status: tc_exit_status,
                            output: Some(text),
                        })
                    } else {
                        Some(crate::logs::CommandRunResult {
                            exit_status: tc_exit_status,
                            output: None,
                        })
                    };
                    ActionType::CommandRun { command, result }
                }
                agent_client_protocol::ToolKind::Delete => ActionType::FileEdit {
                    path: tc
                        .path
                        .clone()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .to_string(),
                    changes: vec![FileChange::Delete],
                },
                agent_client_protocol::ToolKind::Search => {
                    let query = tc
                        .raw_input
                        .as_ref()
                        .and_then(|v| serde_json::from_value::<SearchArgs>(v.clone()).ok())
                        .map(|a| a.query)
                        .unwrap_or_else(|| tc.title.clone());
                    ActionType::Search { query }
                }
                agent_client_protocol::ToolKind::Fetch => {
                    let mut url = tc
                        .raw_input
                        .as_ref()
                        .and_then(|v| serde_json::from_value::<FetchArgs>(v.clone()).ok())
                        .map(|a| a.url)
                        .unwrap_or_default();
                    if url.is_empty() {
                        // Fallback: try to extract first URL from the title
                        if let Some(extracted) = extract_url_from_text(&tc.title) {
                            url = extracted;
                        }
                    }
                    ActionType::WebFetch { url }
                }
                agent_client_protocol::ToolKind::Think => {
                    let tool_name = extract_tool_name_from_id(tc.id.0.as_ref())
                        .unwrap_or_else(|| tc.title.clone());
                    // For think/save_memory, surface both title and aggregated text content as arguments
                    let text = collect_text_content(&tc.content);
                    let arguments = Some(match &text {
                        Some(t) => serde_json::json!({ "title": tc.title, "content": t }),
                        None => serde_json::json!({ "title": tc.title }),
                    });
                    let result = if let Some(output) = &tc.raw_output {
                        Some(ToolResult {
                            r#type: ToolResultValueType::Json,
                            value: output.clone(),
                        })
                    } else {
                        collect_text_content(&tc.content).map(|text| ToolResult {
                            r#type: ToolResultValueType::Markdown,
                            value: serde_json::Value::String(text),
                        })
                    };
                    ActionType::Tool {
                        tool_name,
                        arguments,
                        result,
                    }
                }
                agent_client_protocol::ToolKind::SwitchMode => ActionType::Other {
                    description: "switch_mode".to_string(),
                },
                agent_client_protocol::ToolKind::Other
                | agent_client_protocol::ToolKind::Move
                | _ => {
                    if let Some(todos) = update_steps_todos(tc) {
                        return ActionType::TodoManagement {
                            todos,
                            operation: "write".to_string(),
                        };
                    }
                    // Derive a friendlier tool name from the id if it looks like name-<digits>
                    let tool_name = extract_tool_name_from_id(tc.id.0.as_ref())
                        .unwrap_or_else(|| tc.title.clone());

                    // Some tools embed JSON args into the title instead of raw_input
                    let arguments = if let Some(raw) = &tc.raw_input {
                        Some(raw.clone())
                    } else if tc.title.trim_start().starts_with('{') {
                        // Title contains JSON arguments for the tool
                        serde_json::from_str::<serde_json::Value>(&tc.title).ok()
                    } else {
                        None
                    };
                    // Extract result: prefer raw_output (structured), else text content as Markdown
                    let result = if let Some(output) = &tc.raw_output {
                        Some(ToolResult {
                            r#type: ToolResultValueType::Json,
                            value: output.clone(),
                        })
                    } else {
                        collect_text_content(&tc.content).map(|text| ToolResult {
                            r#type: ToolResultValueType::Markdown,
                            value: serde_json::Value::String(text),
                        })
                    };
                    ActionType::Tool {
                        tool_name,
                        arguments,
                        result,
                    }
                }
            }
        }

        fn extract_file_changes(tc: &PartialToolCallData, worktree_path: &Path) -> Vec<FileChange> {
            let mut changes = Vec::new();
            for c in &tc.content {
                if let agent_client_protocol::ToolCallContent::Diff(diff) = c {
                    let path = diff.path.to_string_lossy().to_string();
                    let rel = if !path.is_empty() {
                        workspace_utils::path::make_path_relative(
                            &path,
                            &worktree_path.to_string_lossy(),
                        )
                    } else {
                        tc.path
                            .clone()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .to_string()
                    };
                    let old_text = diff.old_text.as_deref().unwrap_or("");
                    if old_text.is_empty() {
                        changes.push(FileChange::Write {
                            content: diff.new_text.clone(),
                        });
                    } else {
                        let unified = workspace_utils::diff::create_unified_diff(
                            &rel,
                            old_text,
                            &diff.new_text,
                        );
                        changes.push(FileChange::Edit {
                            unified_diff: unified,
                            has_line_numbers: false,
                        });
                    }
                }
            }
            if changes.is_empty()
                && let Some(raw) = &tc.raw_input
                && let Ok(edit_input) = serde_json::from_value::<EditInput>(raw.clone())
            {
                if let Some(diff) = edit_input.diff {
                    changes.push(FileChange::Edit {
                        unified_diff: workspace_utils::diff::normalize_unified_diff(
                            &edit_input.file_path,
                            &diff,
                        ),
                        has_line_numbers: true,
                    });
                } else if let Some(old) = edit_input.old_string
                    && let Some(new) = edit_input.new_string
                {
                    changes.push(FileChange::Edit {
                        unified_diff: workspace_utils::diff::create_unified_diff(
                            &edit_input.file_path,
                            &old,
                            &new,
                        ),
                        has_line_numbers: false,
                    });
                }
            }
            changes
        }

        fn get_tool_content(tc: &PartialToolCallData) -> String {
            match tc.kind {
                agent_client_protocol::ToolKind::Execute => {
                    AcpEventParser::parse_execute_command(tc)
                }
                agent_client_protocol::ToolKind::Think => "Saving memory".to_string(),
                agent_client_protocol::ToolKind::Other if update_steps_todos(tc).is_some() => {
                    "Updated to-do list".to_string()
                }
                agent_client_protocol::ToolKind::Other => {
                    let tool_name = extract_tool_name_from_id(tc.id.0.as_ref())
                        .unwrap_or_else(|| "tool".to_string());
                    if tc.title.is_empty() {
                        tool_name
                    } else {
                        format!("{}: {}", tool_name, tc.title)
                    }
                }
                agent_client_protocol::ToolKind::Read => {
                    if tc.id.0.starts_with("read_many_files") {
                        "Read files".to_string()
                    } else {
                        tc.path
                            .as_ref()
                            .map(|p| p.display().to_string())
                            .unwrap_or_else(|| tc.title.clone())
                    }
                }
                _ => tc.title.clone(),
            }
        }

        fn extract_tool_name_from_id(id: &str) -> Option<String> {
            if let Some(idx) = id.rfind('-') {
                let (head, tail) = id.split_at(idx);
                if tail
                    .trim_start_matches('-')
                    .chars()
                    .all(|c| c.is_ascii_digit())
                {
                    return Some(head.to_string());
                }
            }
            None
        }

        fn extract_url_from_text(text: &str) -> Option<String> {
            // Simple URL extractor
            static URL_RE: LazyLock<Regex> =
                LazyLock::new(|| Regex::new(r#"https?://[^\s"')]+"#).expect("valid regex"));
            URL_RE.find(text).map(|m| m.as_str().to_string())
        }

        fn collect_text_content(
            content: &[agent_client_protocol::ToolCallContent],
        ) -> Option<String> {
            let mut out = String::new();
            for c in content {
                if let agent_client_protocol::ToolCallContent::Content(inner) = c
                    && let agent_client_protocol::ContentBlock::Text(t) = &inner.content
                {
                    out.push_str(&t.text);
                    if !out.ends_with('\n') {
                        out.push('\n');
                    }
                }
            }
            if out.is_empty() { None } else { Some(out) }
        }

        fn convert_tool_status(status: &agent_client_protocol::ToolCallStatus) -> LogToolStatus {
            match status {
                agent_client_protocol::ToolCallStatus::Pending
                | agent_client_protocol::ToolCallStatus::InProgress => LogToolStatus::Created,
                agent_client_protocol::ToolCallStatus::Completed => LogToolStatus::Success,
                agent_client_protocol::ToolCallStatus::Failed => LogToolStatus::Failed,
                _ => {
                    tracing::debug!("Unknown tool call status: {:?}", status);
                    LogToolStatus::Created
                }
            }
        }
    });
}

struct PartialToolCallData {
    index: usize,
    id: agent_client_protocol::ToolCallId,
    kind: agent_client_protocol::ToolKind,
    title: String,
    status: agent_client_protocol::ToolCallStatus,
    path: Option<PathBuf>,
    content: Vec<agent_client_protocol::ToolCallContent>,
    raw_input: Option<serde_json::Value>,
    raw_output: Option<serde_json::Value>,
}

impl PartialToolCallData {
    fn extend(&mut self, tc: &agent_client_protocol::ToolCall, worktree_path: &Path) {
        self.id = tc.tool_call_id.clone();
        if tc.kind != Default::default() {
            self.kind = tc.kind;
        }
        if !tc.title.is_empty() {
            self.title = tc.title.clone();
        }
        if tc.status != Default::default() {
            self.status = tc.status;
        }
        if !tc.locations.is_empty() {
            self.path = tc.locations.first().map(|l| {
                PathBuf::from(workspace_utils::path::make_path_relative(
                    &l.path.to_string_lossy(),
                    &worktree_path.to_string_lossy(),
                ))
            });
        }
        if !tc.content.is_empty() {
            self.content = tc.content.clone();
        }
        if tc.raw_input.is_some() {
            self.raw_input = tc.raw_input.clone();
        }
        if tc.raw_output.is_some() {
            self.raw_output = tc.raw_output.clone();
        }
    }
}

impl Default for PartialToolCallData {
    fn default() -> Self {
        Self {
            id: agent_client_protocol::ToolCallId::new(""),
            index: 0,
            kind: agent_client_protocol::ToolKind::default(),
            title: String::new(),
            status: Default::default(),
            path: None,
            content: Vec::new(),
            raw_input: None,
            raw_output: None,
        }
    }
}

struct AcpEventParser;

impl AcpEventParser {
    /// Parse a line that may contain an ACP event
    pub fn parse_line(line: &str) -> Option<AcpEvent> {
        let trimmed = line.trim();

        if let Ok(acp_event) = serde_json::from_str::<AcpEvent>(trimmed) {
            return Some(acp_event);
        }

        tracing::debug!("Failed to parse ACP raw log {trimmed}");

        None
    }

    /// Parse command from tool title (for execute tools)
    pub fn parse_execute_command(tc: &PartialToolCallData) -> String {
        if let Some(command) = tc.raw_input.as_ref().and_then(|value| {
            value.as_object().and_then(|o| {
                // Antigravity's run_command calls it `CommandLine`.
                o.get("command")
                    .or_else(|| o.get("CommandLine"))
                    .and_then(|v| v.as_str())
            })
        }) {
            return command.to_string();
        }
        // Titles look like `cmd [current working directory /x] (description)`
        // or `cmd (description)`.
        let title = &tc.title;
        let command = match title.find(" [current working directory ") {
            Some(i) => &title[..i],
            None => strip_trailing_description(title),
        };
        command.trim().to_string()
    }
}

/// Antigravity keeps its to-do list with an `update_steps` tool (kind `other`)
/// instead of ACP `plan` updates: `rawInput.steps` is the whole list, each
/// step a `title` and a `status` of `pending`, `in_progress` or `done`.
fn update_steps_todos(tc: &PartialToolCallData) -> Option<Vec<TodoItem>> {
    if !tc.title.ends_with("update_steps") {
        return None;
    }
    #[derive(Deserialize)]
    struct Step {
        title: String,
        status: String,
    }
    #[derive(Deserialize)]
    struct Steps {
        steps: Vec<Step>,
    }
    let Steps { steps } = serde_json::from_value(tc.raw_input.clone()?).ok()?;
    Some(
        steps
            .into_iter()
            .map(|step| TodoItem {
                content: step.title,
                status: match step.status.as_str() {
                    "done" => "completed".to_string(),
                    _ => step.status,
                },
                priority: None,
            })
            .collect(),
    )
}

/// `cmd (description)` -> `cmd`. Only a parenthesised group that ends the
/// title and follows a space counts (parentheses inside it are matched), so a
/// command that merely ends in `)`, like `echo $(date)` or `(cd x && make)`,
/// is left alone.
fn strip_trailing_description(title: &str) -> &str {
    let trimmed = title.trim_end();
    if !trimmed.ends_with(')') {
        return trimmed;
    }
    let mut depth = 0usize;
    for (i, c) in trimmed.char_indices().rev() {
        match c {
            ')' => depth += 1,
            '(' => {
                depth -= 1;
                if depth == 0 {
                    return match trimmed[..i].strip_suffix(' ') {
                        Some(command) if !command.trim().is_empty() => command,
                        _ => trimmed,
                    };
                }
            }
            _ => {}
        }
    }
    trimmed
}

/// Result of parsing a line
#[derive(Debug, Clone)]
#[allow(clippy::large_enum_variant)]
pub enum ParsedLine {
    SessionId(String),
    Event(AcpEvent),
    Error(String),
    Done,
}

impl TryFrom<SessionNotification> for AcpEvent {
    type Error = ();

    fn try_from(notification: SessionNotification) -> Result<Self, ()> {
        let event = match notification.update {
            acp::SessionUpdate::AgentMessageChunk(chunk) => AcpEvent::Message(chunk.content),
            acp::SessionUpdate::AgentThoughtChunk(chunk) => AcpEvent::Thought(chunk.content),
            acp::SessionUpdate::ToolCall(tc) => AcpEvent::ToolCall(tc),
            acp::SessionUpdate::ToolCallUpdate(update) => AcpEvent::ToolUpdate(update),
            acp::SessionUpdate::Plan(plan) => AcpEvent::Plan(plan),
            acp::SessionUpdate::AvailableCommandsUpdate(update) => {
                AcpEvent::AvailableCommands(update.available_commands)
            }
            acp::SessionUpdate::CurrentModeUpdate(update) => {
                AcpEvent::CurrentMode(update.current_mode_id)
            }
            _ => return Err(()),
        };
        Ok(event)
    }
}

#[derive(Debug, Clone, Deserialize)]
struct SearchArgs {
    query: String,
}

#[derive(Debug, Clone, Deserialize)]
struct FetchArgs {
    url: String,
}

#[derive(Debug, Clone, Default)]
struct StreamingState {
    assistant_text: Option<StreamingText>,
    thinking_text: Option<StreamingText>,
}

#[derive(Debug, Clone)]
struct StreamingText {
    index: usize,
    content: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct EditInput {
    file_path: String,
    #[serde(default)]
    diff: Option<String>,
    #[serde(default)]
    old_string: Option<String>,
    #[serde(default)]
    new_string: Option<String>,
}

#[cfg(test)]
mod tests {
    //! Fixtures are the `AcpEvent` JSON lines LR's ACP harness writes to the
    //! log for Gemini, Qwen and Copilot (see `acp/harness.rs`). They are
    //! synthetic, built from the `agent_client_protocol` serde shapes; tool
    //! ids follow Gemini's `<tool_name>-<timestamp>` convention.

    use serde_json::{Value, json};

    use super::*;
    use crate::logs::{
        CommandExitStatus,
        utils::test_support::{NormalizedRun, entry_kind, run_normalizer},
    };

    const WT: &str = "/tmp/wt";

    async fn run(events: &[Value]) -> NormalizedRun {
        let lines: Vec<String> = events.iter().map(Value::to_string).collect();
        run_normalizer(&lines, |store| normalize_logs(store, Path::new(WT))).await
    }

    fn text(t: &str) -> Value {
        json!({ "type": "text", "text": t })
    }

    fn text_content(t: &str) -> Value {
        json!({ "type": "content", "content": text(t) })
    }

    fn tool_call(id: &str, kind: &str, title: &str, extra: Value) -> Value {
        let mut tc = json!({ "toolCallId": id, "title": title, "kind": kind, "status": "pending" });
        for (k, v) in extra.as_object().unwrap() {
            tc[k] = v.clone();
        }
        json!({ "ToolCall": tc })
    }

    fn tool_update(id: &str, fields: Value) -> Value {
        let mut update = json!({ "toolCallId": id });
        for (k, v) in fields.as_object().unwrap() {
            update[k] = v.clone();
        }
        json!({ "ToolUpdate": update })
    }

    fn tool_use(entry: &NormalizedEntry) -> (&str, &ActionType, &LogToolStatus) {
        match &entry.entry_type {
            NormalizedEntryType::ToolUse {
                tool_name,
                action_type,
                status,
            } => (tool_name, action_type, status),
            other => panic!("expected a tool use, got {other:?}"),
        }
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
    async fn message_and_thought_chunks_stream_into_entries() {
        let run = run(&[
            json!({ "SessionStart": "sess-1" }),
            json!({ "SessionStart": "sess-2" }),
            json!({ "User": "fix the bug" }),
            json!({ "Thought": text("Let me ") }),
            json!({ "Thought": text("look.") }),
            json!({ "Message": text("\n") }),
            json!({ "Message": text("Found ") }),
            json!({ "Message": text("it.") }),
            json!({ "Done": "end_turn" }),
            json!({ "Message": text("Next turn") }),
        ])
        .await;

        assert_eq!(run.session_ids, vec!["sess-1".to_string()]);
        let got: Vec<_> = run
            .entries
            .iter()
            .map(|e| (entry_kind(e), e.content.as_str()))
            .collect();
        assert_eq!(
            got,
            vec![
                ("thinking".to_string(), "Let me look."),
                ("assistant_message".to_string(), "Found it."),
                ("assistant_message".to_string(), "Next turn"),
            ]
        );
    }

    #[tokio::test]
    async fn interleaved_thoughts_and_messages_start_new_entries() {
        let run = run(&[
            json!({ "Message": text("one") }),
            json!({ "Thought": text("hmm") }),
            json!({ "Message": text("two") }),
            tool_call("glob-1", "search", "*.rs", json!({})),
            json!({ "Message": text("three") }),
        ])
        .await;
        let contents: Vec<_> = run.entries.iter().map(|e| e.content.as_str()).collect();
        assert_eq!(contents, vec!["one", "hmm", "two", "*.rs", "three"]);
    }

    #[tokio::test]
    async fn read_tool_goes_from_created_to_success_with_relative_path() {
        let run = run(&[
            tool_call(
                "read_file-1717000000000",
                "read",
                "src/main.rs",
                json!({ "locations": [{ "path": format!("{WT}/src/main.rs") }] }),
            ),
            tool_update(
                "read_file-1717000000000",
                json!({ "status": "completed", "content": [text_content("fn main() {}")] }),
            ),
        ])
        .await;

        assert_eq!(run.entries.len(), 1);
        let statuses: Vec<_> = run.versions[&0]
            .iter()
            .map(|e| matches!(tool_use(e).2, LogToolStatus::Success))
            .collect();
        assert_eq!(statuses, vec![false, true]);

        let entry = &run.entries[0];
        let (name, action, _) = tool_use(entry);
        assert_eq!(
            name, "src/main.rs",
            "the title is kept when the update has none"
        );
        assert!(matches!(action, ActionType::FileRead { path } if path == "src/main.rs"));
        assert_eq!(entry.content, "src/main.rs");
        assert_eq!(
            tool_call_id(entry).as_deref(),
            Some("read_file-1717000000000")
        );
    }

    #[tokio::test]
    async fn read_many_files_is_a_generic_tool_with_text_result() {
        let run = run(&[
            tool_call("read_many_files-1", "read", "Will read src/**", json!({})),
            tool_update(
                "read_many_files-1",
                json!({ "status": "completed", "content": [text_content("a"), text_content("b\n")] }),
            ),
        ])
        .await;
        let entry = &run.entries[0];
        assert_eq!(entry.content, "Read files");
        let ActionType::Tool {
            tool_name,
            arguments,
            result,
        } = tool_use(entry).1
        else {
            panic!("expected generic tool");
        };
        assert_eq!(tool_name, "read_many_files");
        assert_eq!(arguments, &Some(json!("Will read src/**")));
        assert_eq!(result.as_ref().unwrap().value, json!("a\nb\n"));
    }

    #[tokio::test]
    async fn execute_tool_command_output_and_exit_status() {
        let run = run(&[
            tool_call(
                "run_shell_command-1",
                "execute",
                "cargo test [current working directory /tmp/wt]",
                json!({}),
            ),
            tool_update("run_shell_command-1", json!({ "status": "in_progress" })),
            tool_update(
                "run_shell_command-1",
                json!({ "status": "failed", "content": [text_content("1 test failed")] }),
            ),
            tool_call(
                "run_shell_command-2",
                "execute",
                "ignored title",
                json!({ "rawInput": { "command": "ls -la" }, "status": "completed" }),
            ),
        ])
        .await;
        assert_eq!(run.entries.len(), 2);

        let (_, action, status) = tool_use(&run.entries[0]);
        assert!(matches!(status, LogToolStatus::Failed));
        assert_eq!(run.entries[0].content, "cargo test");
        let ActionType::CommandRun { command, result } = action else {
            panic!("expected command");
        };
        assert_eq!(command, "cargo test");
        let result = result.as_ref().unwrap();
        assert_eq!(result.output.as_deref(), Some("1 test failed\n"));
        assert!(matches!(
            result.exit_status,
            Some(CommandExitStatus::Success { success: false })
        ));
        // While running there is no exit status yet.
        let ActionType::CommandRun { result, .. } = tool_use(&run.versions[&0][1]).1 else {
            panic!("expected command");
        };
        assert!(result.as_ref().unwrap().exit_status.is_none());

        let (_, action, status) = tool_use(&run.entries[1]);
        assert!(matches!(status, LogToolStatus::Success));
        assert!(matches!(
            action,
            ActionType::CommandRun { command, result: Some(r) }
                if command == "ls -la"
                    && matches!(r.exit_status, Some(CommandExitStatus::Success { success: true }))
        ));
    }

    /// Gemini-style titles put a description in parentheses after the command.
    #[tokio::test]
    async fn execute_title_description_is_stripped() {
        let run = run(&[tool_call(
            "run_shell_command-1",
            "execute",
            "npm test (Run the unit tests)",
            json!({}),
        )])
        .await;
        assert_eq!(run.entries[0].content, "npm test");
    }

    #[test]
    fn trailing_description_is_stripped_only_when_it_is_one() {
        for (title, command) in [
            ("npm test (Run the unit tests)", "npm test"),
            ("make (build it (fast))", "make"),
            ("ls -la", "ls -la"),
            ("echo $(date)", "echo $(date)"),
            ("(cd web && make)", "(cd web && make)"),
            ("git log (", "git log ("),
            ("(only a description)", "(only a description)"),
            ("npm test (unbalanced", "npm test (unbalanced"),
        ] {
            assert_eq!(strip_trailing_description(title), command, "{title}");
        }
    }

    #[tokio::test]
    async fn edit_tool_changes_from_diff_content_and_raw_input() {
        let run = run(&[
            tool_call(
                "replace-1",
                "edit",
                "a.rs",
                json!({
                    "locations": [{ "path": format!("{WT}/a.rs") }],
                    "content": [{ "type": "diff", "path": format!("{WT}/a.rs"), "oldText": "old\n", "newText": "new\n" }]
                }),
            ),
            tool_call(
                "write_file-2",
                "edit",
                "b.rs",
                json!({
                    "locations": [{ "path": format!("{WT}/b.rs") }],
                    "content": [{ "type": "diff", "path": format!("{WT}/b.rs"), "oldText": null, "newText": "fresh\n" }]
                }),
            ),
            tool_call(
                "edit-3",
                "edit",
                "c.rs",
                json!({ "rawInput": { "filePath": "c.rs", "oldString": "x", "newString": "y" } }),
            ),
            tool_call(
                "edit-4",
                "edit",
                "d.rs",
                json!({ "rawInput": { "filePath": "d.rs", "diff": "@@ -1 +1 @@\n-p\n+q\n" } }),
            ),
        ])
        .await;
        assert_eq!(run.entries.len(), 4);
        let changes = |i: usize| match tool_use(&run.entries[i]).1 {
            ActionType::FileEdit { path, changes } => (path.clone(), changes.clone()),
            other => panic!("expected file edit, got {other:?}"),
        };

        let (path, c) = changes(0);
        assert_eq!(path, "a.rs");
        assert!(matches!(
            c.as_slice(),
            [FileChange::Edit { unified_diff, has_line_numbers: false }]
                if unified_diff.contains("-old") && unified_diff.contains("+new")
        ));

        let (path, c) = changes(1);
        assert_eq!(path, "b.rs");
        assert!(matches!(c.as_slice(), [FileChange::Write { content }] if content == "fresh\n"));

        let (_, c) = changes(2);
        assert!(matches!(
            c.as_slice(),
            [FileChange::Edit { unified_diff, has_line_numbers: false }]
                if unified_diff.contains("-x") && unified_diff.contains("+y")
        ));

        let (_, c) = changes(3);
        assert!(matches!(
            c.as_slice(),
            [FileChange::Edit { unified_diff, has_line_numbers: true }] if unified_diff.contains("+q")
        ));
    }

    #[tokio::test]
    async fn delete_search_fetch_and_switch_mode() {
        let run = run(&[
            tool_call(
                "delete-1",
                "delete",
                "old.txt",
                json!({ "locations": [{ "path": format!("{WT}/old.txt") }] }),
            ),
            tool_call(
                "search_file_content-2",
                "search",
                "'TODO' in src",
                json!({ "rawInput": { "query": "TODO" } }),
            ),
            tool_call("glob-3", "search", "**/*.rs", json!({})),
            tool_call(
                "web_fetch-4",
                "fetch",
                "Fetch",
                json!({ "rawInput": { "url": "https://a.example/x" } }),
            ),
            tool_call(
                "web_fetch-5",
                "fetch",
                "Fetching \"https://b.example/y\" now",
                json!({}),
            ),
            tool_call("exit_plan_mode-6", "switch_mode", "Ready", json!({})),
        ])
        .await;
        assert_eq!(run.entries.len(), 6);
        assert!(matches!(
            tool_use(&run.entries[0]).1,
            ActionType::FileEdit { path, changes }
                if path == "old.txt" && matches!(changes.as_slice(), [FileChange::Delete])
        ));
        assert!(
            matches!(tool_use(&run.entries[1]).1, ActionType::Search { query } if query == "TODO")
        );
        assert!(
            matches!(tool_use(&run.entries[2]).1, ActionType::Search { query } if query == "**/*.rs")
        );
        assert!(matches!(
            tool_use(&run.entries[3]).1,
            ActionType::WebFetch { url } if url == "https://a.example/x"
        ));
        assert!(matches!(
            tool_use(&run.entries[4]).1,
            ActionType::WebFetch { url } if url == "https://b.example/y"
        ));
        assert!(matches!(
            tool_use(&run.entries[5]).1,
            ActionType::Other { description } if description == "switch_mode"
        ));
    }

    #[tokio::test]
    async fn think_and_other_tools_are_generic() {
        let run = run(&[
            tool_call(
                "save_memory-1",
                "think",
                "Remember the port",
                json!({ "content": [text_content("port is 3000")] }),
            ),
            tool_call(
                "mcp_vibe_kanban_list_tasks-1717",
                "other",
                "list_tasks",
                json!({ "rawInput": { "project_id": "p1" } }),
            ),
            tool_update(
                "mcp_vibe_kanban_list_tasks-1717",
                json!({ "status": "completed", "rawOutput": { "tasks": [] } }),
            ),
            tool_call("custom_call", "other", "{\"a\": 1}", json!({})),
        ])
        .await;
        assert_eq!(run.entries.len(), 3);

        assert_eq!(run.entries[0].content, "Saving memory");
        let ActionType::Tool {
            tool_name,
            arguments,
            result,
        } = tool_use(&run.entries[0]).1
        else {
            panic!("expected generic tool");
        };
        assert_eq!(tool_name, "save_memory");
        assert_eq!(
            arguments,
            &Some(json!({ "title": "Remember the port", "content": "port is 3000\n" }))
        );
        assert!(matches!(
            result.as_ref().unwrap().r#type,
            ToolResultValueType::Markdown
        ));

        let entry = &run.entries[1];
        assert_eq!(entry.content, "mcp_vibe_kanban_list_tasks: list_tasks");
        let (_, action, status) = tool_use(entry);
        assert!(matches!(status, LogToolStatus::Success));
        let ActionType::Tool {
            tool_name,
            arguments,
            result,
        } = action
        else {
            panic!("expected generic tool");
        };
        assert_eq!(tool_name, "mcp_vibe_kanban_list_tasks");
        assert_eq!(arguments, &Some(json!({ "project_id": "p1" })));
        let result = result.as_ref().unwrap();
        assert!(matches!(result.r#type, ToolResultValueType::Json));
        assert_eq!(result.value, json!({ "tasks": [] }));

        // No `name-<digits>` id: fall back to the title, and parse JSON titles as arguments.
        let entry = &run.entries[2];
        assert_eq!(entry.content, "tool: {\"a\": 1}");
        let ActionType::Tool {
            tool_name,
            arguments,
            ..
        } = tool_use(entry).1
        else {
            panic!("expected generic tool");
        };
        assert_eq!(tool_name, "{\"a\": 1}");
        assert_eq!(arguments, &Some(json!({ "a": 1 })));
    }

    #[tokio::test]
    async fn permission_request_and_denial() {
        let run = run(&[
            json!({ "RequestPermission": {
                "sessionId": "sess-1",
                "toolCall": {
                    "toolCallId": "run_shell_command-9",
                    "title": "rm -rf build",
                    "kind": "execute",
                    "status": "pending"
                },
                "options": [{ "optionId": "allow", "name": "Allow", "kind": "allow_once" }]
            } }),
            json!({ "ApprovalResponse": {
                "tool_call_id": "run_shell_command-9",
                "status": { "status": "denied", "reason": "  too risky " }
            } }),
            json!({ "ApprovalResponse": {
                "tool_call_id": "run_shell_command-9",
                "status": { "status": "approved" }
            } }),
        ])
        .await;
        assert_eq!(run.entries.len(), 2, "{:#?}", run.entries);
        assert_eq!(run.entries[0].content, "rm -rf build");
        assert_eq!(
            tool_call_id(&run.entries[0]).as_deref(),
            Some("run_shell_command-9")
        );
        assert!(matches!(
            &run.entries[1].entry_type,
            NormalizedEntryType::UserFeedback { denied_tool } if denied_tool == "run_shell_command"
        ));
        assert_eq!(run.entries[1].content, "too risky");
    }

    #[tokio::test]
    async fn plan_commands_mode_and_errors() {
        let run = run(&[
            json!({ "Plan": { "entries": [
                { "content": "Write test", "priority": "high", "status": "completed" },
                { "content": "Fix bug", "priority": "low", "status": "in_progress" }
            ] } }),
            json!({ "AvailableCommands": [
                { "name": "init", "description": "Create GEMINI.md", "input": null },
                { "name": "compress", "description": "Compress context", "input": null }
            ] }),
            json!({ "CurrentMode": "plan" }),
            json!({ "Error": "quota exceeded" }),
        ])
        .await;
        let got: Vec<_> = run
            .entries
            .iter()
            .map(|e| (entry_kind(e), e.content.as_str()))
            .collect();
        assert_eq!(
            got,
            vec![
                ("tool_use".to_string(), "Plan updated"),
                (
                    "system_message".to_string(),
                    "Available commands:\n- init\n- compress\n"
                ),
                ("system_message".to_string(), "Current mode: plan"),
                ("error_message".to_string(), "quota exceeded"),
            ]
        );
        let ActionType::TodoManagement { todos, .. } = tool_use(&run.entries[0]).1 else {
            panic!("expected todos");
        };
        let todos: Vec<_> = todos
            .iter()
            .map(|t| (t.content.as_str(), t.status.as_str(), t.priority.as_deref()))
            .collect();
        assert_eq!(
            todos,
            vec![
                ("Write test", "completed", Some("high")),
                ("Fix bug", "in_progress", Some("low")),
            ]
        );
    }

    #[tokio::test]
    async fn malformed_lines_are_skipped() {
        let lines = [
            "plain text".to_string(),
            "{}".to_string(),
            r#"{"Message":{"type":"text""#.to_string(),
            r#"{"NoSuchEvent":1}"#.to_string(),
            json!({ "Message": text("ok") }).to_string(),
        ];
        let run = run_normalizer(&lines, |store| normalize_logs(store, Path::new(WT))).await;
        assert_eq!(run.entries.len(), 1);
        assert_eq!(run.entries[0].content, "ok");
    }

    #[test]
    fn acp_event_round_trips_through_its_log_line() {
        // The harness writes `AcpEvent::to_string()`; the parser must read it back.
        let event =
            AcpEvent::ToolCall(acp::ToolCall::new("read_file-1", "a.rs").kind(acp::ToolKind::Read));
        let parsed = AcpEventParser::parse_line(&format!("  {event}  ")).expect("parses");
        assert!(matches!(
            parsed,
            AcpEvent::ToolCall(tc) if tc.title == "a.rs" && tc.kind == acp::ToolKind::Read
        ));
        assert!(AcpEventParser::parse_line("nope").is_none());
    }
}
