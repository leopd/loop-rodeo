use std::{
    collections::{HashMap, VecDeque},
    path::Path,
    sync::Arc,
};

use futures::{StreamExt, future::ready};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use workspace_utils::{
    diff::normalize_unified_diff, msg_store::MsgStore, path::make_path_relative,
};

use crate::logs::{
    ActionType, CommandExitStatus, CommandRunResult, FileChange, NormalizedEntry,
    NormalizedEntryError, NormalizedEntryType, TodoItem, ToolResult, ToolStatus,
    plain_text_processor::PlainTextLogProcessor,
    stderr_processor::stdout_lines_with_inline_stderr,
    utils::{
        EntryIndexProvider,
        patch::{add_normalized_entry, replace_normalized_entry},
    },
};

pub fn normalize_logs(
    msg_store: Arc<MsgStore>,
    worktree_path: &Path,
    entry_index_provider: EntryIndexProvider,
) {
    let worktree_path = worktree_path.to_path_buf();
    tokio::spawn(async move {
        let mut state = ToolCallStates::new(entry_index_provider.clone());
        let mut session_id_extracted = false;
        let mut sent_completion = false;

        let worktree_path_str = worktree_path.to_string_lossy();

        let mut lines_stream = stdout_lines_with_inline_stderr(
            msg_store.clone(),
            droid_stderr_processor(entry_index_provider.clone()),
        )
        .filter_map(|res| ready(res.ok()));

        while let Some(line) = lines_stream.next().await {
            let trimmed = line.trim();
            let droid_json = match serde_json::from_str::<DroidJson>(trimmed) {
                Ok(droid_json) => droid_json,
                Err(_) => {
                    if let Ok(DroidErrorLog { error, .. }) =
                        serde_json::from_str::<DroidErrorLog>(trimmed)
                    {
                        let entry = NormalizedEntry {
                            timestamp: None,
                            entry_type: NormalizedEntryType::ErrorMessage {
                                error_type: NormalizedEntryError::Other,
                            },
                            content: error.message,
                            metadata: None,
                        };
                        add_normalized_entry(&msg_store, &entry_index_provider, entry);
                        continue;
                    }
                    // Handle non-JSON output as raw system message
                    if !trimmed.is_empty() {
                        let entry = NormalizedEntry {
                            timestamp: None,
                            entry_type: NormalizedEntryType::SystemMessage,
                            content: strip_ansi_escapes::strip_str(trimmed).to_string(),
                            metadata: None,
                        };

                        add_normalized_entry(&msg_store, &entry_index_provider, entry);
                    }
                    continue;
                }
            };

            // Extract session ID if not already done
            if !session_id_extracted && let Some(session_id) = droid_json.session_id() {
                msg_store.push_session_id(session_id.to_string());
                session_id_extracted = true;
            }

            // Normalize JSON logs
            match droid_json {
                DroidJson::System { model, .. } => {
                    if !state.model_reported
                        && let Some(model) = model
                    {
                        state.model_reported = true;
                        let entry = NormalizedEntry {
                            timestamp: None,
                            entry_type: NormalizedEntryType::SystemMessage,
                            content: format!("model: {model}"),
                            metadata: None,
                        };
                        add_normalized_entry(&msg_store, &entry_index_provider, entry);
                    }
                }

                DroidJson::Message { role, text, .. } => {
                    if role == "assistant" && sent_completion {
                        continue;
                    }

                    let entry_type = match role.as_str() {
                        "user" => NormalizedEntryType::UserMessage,
                        "assistant" => NormalizedEntryType::AssistantMessage,
                        _ => NormalizedEntryType::SystemMessage,
                    };

                    let entry = NormalizedEntry {
                        timestamp: None,
                        entry_type,
                        content: text.clone(),
                        metadata: None,
                    };

                    add_normalized_entry(&msg_store, &entry_index_provider, entry);
                }

                DroidJson::ToolCall {
                    id,
                    tool_name,
                    parameters: arguments,
                    ..
                } => {
                    let tool_json = serde_json::json!({
                        "toolName": tool_name,
                        "parameters": arguments
                    });

                    if let Ok(tool_data) = serde_json::from_value::<DroidToolData>(tool_json) {
                        match tool_data {
                            DroidToolData::Read { file_path }
                            | DroidToolData::LS {
                                directory_path: file_path,
                                ..
                            } => {
                                let path = make_path_relative(&file_path, &worktree_path_str);
                                let tool_state = FileReadState {
                                    index: None,
                                    path: path.clone(),
                                    status: ToolStatus::Created,
                                };
                                state.file_reads.insert(id.to_string(), tool_state);
                                state.pending_fifo.push_back(PendingToolCall::Read {
                                    tool_call_id: id.to_string(),
                                });
                                let tool_state = state.file_reads.get_mut(&id).unwrap();
                                let index = add_normalized_entry(
                                    &msg_store,
                                    &entry_index_provider,
                                    tool_state.to_normalized_entry(),
                                );
                                tool_state.index = Some(index);
                            }

                            DroidToolData::Grep {
                                path: file_path, ..
                            } => {
                                let path = file_path
                                    .as_ref()
                                    .map(|p| make_path_relative(p, &worktree_path_str))
                                    .unwrap_or_default();
                                let tool_state = FileReadState {
                                    index: None,
                                    path: path.clone(),
                                    status: ToolStatus::Created,
                                };
                                state.file_reads.insert(id.clone(), tool_state);
                                state.pending_fifo.push_back(PendingToolCall::Read {
                                    tool_call_id: id.clone(),
                                });
                                let tool_state = state.file_reads.get_mut(&id).unwrap();
                                let index = add_normalized_entry(
                                    &msg_store,
                                    &entry_index_provider,
                                    tool_state.to_normalized_entry(),
                                );
                                tool_state.index = Some(index);
                            }

                            DroidToolData::Glob { patterns, .. } => {
                                let query = patterns.join(", ");
                                let tool_state = SearchState {
                                    index: None,
                                    query: query.clone(),
                                    status: ToolStatus::Created,
                                };
                                state.searches.insert(id.clone(), tool_state);
                                state.pending_fifo.push_back(PendingToolCall::Search {
                                    tool_call_id: id.clone(),
                                });
                                let tool_state = state.searches.get_mut(&id).unwrap();
                                let index = add_normalized_entry(
                                    &msg_store,
                                    &entry_index_provider,
                                    tool_state.to_normalized_entry(),
                                );
                                tool_state.index = Some(index);
                            }

                            DroidToolData::Execute { command, .. } => {
                                let tool_state = CommandRunState {
                                    index: None,
                                    command: command.clone(),
                                    output: String::new(),
                                    status: ToolStatus::Created,
                                    exit_code: None,
                                };
                                state.command_runs.insert(id.clone(), tool_state);
                                state.pending_fifo.push_back(PendingToolCall::CommandRun {
                                    tool_call_id: id.clone(),
                                });
                                let tool_state = state.command_runs.get_mut(&id).unwrap();
                                let index = add_normalized_entry(
                                    &msg_store,
                                    &entry_index_provider,
                                    tool_state.to_normalized_entry(),
                                );
                                tool_state.index = Some(index);
                            }

                            DroidToolData::Edit {
                                file_path,
                                old_string,
                                new_string,
                            } => {
                                let path = make_path_relative(&file_path, &worktree_path_str);
                                let diff = workspace_utils::diff::create_unified_diff(
                                    &file_path,
                                    &old_string,
                                    &new_string,
                                );
                                let changes = vec![FileChange::Edit {
                                    unified_diff: diff,
                                    has_line_numbers: false,
                                }];

                                let tool_state = FileEditState {
                                    index: None,
                                    path: path.clone(),
                                    changes: changes.clone(),
                                    status: ToolStatus::Created,
                                };
                                state.file_edits.insert(id.clone(), tool_state);
                                state.pending_fifo.push_back(PendingToolCall::FileEdit {
                                    tool_call_id: id.clone(),
                                });
                                let tool_state = state.file_edits.get_mut(&id).unwrap();
                                let index = add_normalized_entry(
                                    &msg_store,
                                    &entry_index_provider,
                                    tool_state.to_normalized_entry(),
                                );
                                tool_state.index = Some(index);
                            }

                            DroidToolData::MultiEdit { file_path, edits } => {
                                let path = make_path_relative(&file_path, &worktree_path_str);
                                let changes: Vec<FileChange> = edits
                                    .iter()
                                    .filter_map(|edit| {
                                        if edit.old_string.is_some() || edit.new_string.is_some() {
                                            Some(FileChange::Edit {
                                                unified_diff:
                                                    workspace_utils::diff::create_unified_diff(
                                                        &file_path,
                                                        &edit
                                                            .old_string
                                                            .clone()
                                                            .unwrap_or_default(),
                                                        &edit
                                                            .new_string
                                                            .clone()
                                                            .unwrap_or_default(),
                                                    ),
                                                has_line_numbers: false,
                                            })
                                        } else {
                                            None
                                        }
                                    })
                                    .collect();

                                let tool_state = FileEditState {
                                    index: None,
                                    path: path.clone(),
                                    changes: changes.clone(),
                                    status: ToolStatus::Created,
                                };
                                state.file_edits.insert(id.clone(), tool_state);
                                state.pending_fifo.push_back(PendingToolCall::FileEdit {
                                    tool_call_id: id.clone(),
                                });
                                let tool_state = state.file_edits.get_mut(&id).unwrap();
                                let index = add_normalized_entry(
                                    &msg_store,
                                    &entry_index_provider,
                                    tool_state.to_normalized_entry(),
                                );
                                tool_state.index = Some(index);
                            }

                            DroidToolData::Create { file_path, content } => {
                                let path = make_path_relative(&file_path, &worktree_path_str);
                                let changes = vec![FileChange::Write { content }];

                                let tool_state = FileEditState {
                                    index: None,
                                    path: path.clone(),
                                    changes: changes.clone(),
                                    status: ToolStatus::Created,
                                };
                                state.file_edits.insert(id.clone(), tool_state);
                                state.pending_fifo.push_back(PendingToolCall::FileEdit {
                                    tool_call_id: id.clone(),
                                });

                                let tool_state = state.file_edits.get_mut(&id).unwrap();
                                let index = add_normalized_entry(
                                    &msg_store,
                                    &entry_index_provider,
                                    tool_state.to_normalized_entry(),
                                );
                                tool_state.index = Some(index);
                            }

                            DroidToolData::ApplyPatch { input } => {
                                let path = extract_path_from_patch(&input);
                                let path = make_path_relative(&path, &worktree_path_str);

                                // We get changes from tool result
                                let tool_state = FileEditState {
                                    index: None,
                                    path: path.clone(),
                                    changes: vec![],
                                    status: ToolStatus::Created,
                                };
                                state.file_edits.insert(id.clone(), tool_state);
                                state.pending_fifo.push_back(PendingToolCall::FileEdit {
                                    tool_call_id: id.clone(),
                                });

                                let tool_state = state.file_edits.get_mut(&id).unwrap();
                                let index = add_normalized_entry(
                                    &msg_store,
                                    &entry_index_provider,
                                    tool_state.to_normalized_entry(),
                                );
                                tool_state.index = Some(index);
                            }

                            DroidToolData::TodoWrite { todos } => {
                                let todo_items: Vec<TodoItem> = todos
                                    .into_iter()
                                    .map(|item| TodoItem {
                                        content: item.content,
                                        status: item.status,
                                        priority: item.priority,
                                    })
                                    .collect();

                                let tool_state = TodoManagementState {
                                    index: None,
                                    todos: todo_items.clone(),
                                    status: ToolStatus::Created,
                                };
                                state.todo_updates.insert(id.clone(), tool_state);
                                state.pending_fifo.push_back(PendingToolCall::Todo {
                                    tool_call_id: id.clone(),
                                });

                                let tool_state = state.todo_updates.get_mut(&id).unwrap();
                                let index = add_normalized_entry(
                                    &msg_store,
                                    &entry_index_provider,
                                    tool_state.to_normalized_entry(),
                                );
                                tool_state.index = Some(index);
                            }

                            DroidToolData::WebSearch { query, .. } => {
                                let tool_state = WebFetchState {
                                    index: None,
                                    url: query.clone(),
                                    status: ToolStatus::Created,
                                };
                                state.web_fetches.insert(id.clone(), tool_state);
                                state.pending_fifo.push_back(PendingToolCall::Fetch {
                                    tool_call_id: id.clone(),
                                });

                                let tool_state = state.web_fetches.get_mut(&id).unwrap();
                                let index = add_normalized_entry(
                                    &msg_store,
                                    &entry_index_provider,
                                    tool_state.to_normalized_entry(),
                                );
                                tool_state.index = Some(index);
                            }

                            DroidToolData::FetchUrl { url, .. } => {
                                let tool_state = WebFetchState {
                                    index: None,
                                    url: url.clone(),
                                    status: ToolStatus::Created,
                                };
                                state.web_fetches.insert(id.clone(), tool_state);
                                state.pending_fifo.push_back(PendingToolCall::Fetch {
                                    tool_call_id: id.clone(),
                                });

                                let tool_state = state.web_fetches.get_mut(&id).unwrap();
                                let index = add_normalized_entry(
                                    &msg_store,
                                    &entry_index_provider,
                                    tool_state.to_normalized_entry(),
                                );
                                tool_state.index = Some(index);
                            }

                            DroidToolData::ExitSpecMode { .. } => {
                                let tool_state = TodoManagementState {
                                    index: None,
                                    todos: vec![],
                                    status: ToolStatus::Created,
                                };
                                state.todo_updates.insert(id.clone(), tool_state);
                                state.pending_fifo.push_back(PendingToolCall::Todo {
                                    tool_call_id: id.clone(),
                                });
                                let tool_state = state.todo_updates.get_mut(&id).unwrap();
                                let index = add_normalized_entry(
                                    &msg_store,
                                    &entry_index_provider,
                                    tool_state.to_normalized_entry(),
                                );
                                tool_state.index = Some(index);
                            }

                            DroidToolData::SlackPostMessage { .. }
                            | DroidToolData::Unknown { .. } => {
                                let tool_state = GenericToolState {
                                    index: None,
                                    name: tool_name.to_string(),
                                    arguments: Some(arguments.clone()),
                                    result: None,
                                    status: ToolStatus::Created,
                                };
                                state.generic_tools.insert(id.clone(), tool_state);
                                state.pending_fifo.push_back(PendingToolCall::Generic {
                                    tool_call_id: id.clone(),
                                });

                                let tool_state = state.generic_tools.get_mut(&id).unwrap();
                                let index = add_normalized_entry(
                                    &msg_store,
                                    &entry_index_provider,
                                    tool_state.to_normalized_entry(),
                                );
                                tool_state.index = Some(index);
                            }
                        }
                    } else {
                        tracing::warn!("Failed to parse tool parameters for {}", tool_name);
                    }
                }

                DroidJson::ToolResult {
                    id: _,
                    is_error,
                    payload,
                    ..
                } => {
                    if let Some(pending_tool_call) = state.pending_fifo.pop_front() {
                        match pending_tool_call {
                            PendingToolCall::Read { tool_call_id } => {
                                if let Some(mut state) = state.file_reads.remove(&tool_call_id) {
                                    state.status = if is_error {
                                        ToolStatus::Failed
                                    } else {
                                        ToolStatus::Success
                                    };
                                    let entry = state.to_normalized_entry();
                                    replace_normalized_entry(
                                        &msg_store,
                                        state.index.unwrap(),
                                        entry,
                                    );
                                }
                            }
                            PendingToolCall::FileEdit { tool_call_id } => {
                                if let Some(mut state) = state.file_edits.remove(&tool_call_id) {
                                    state.status = if is_error {
                                        ToolStatus::Failed
                                    } else {
                                        ToolStatus::Success
                                    };

                                    // Parse patch results if ApplyPatch tool
                                    if let ToolResultPayload::Value { value } = payload
                                        && tool_call_id.contains("ApplyPatch")
                                    {
                                        let worktree_path_str = worktree_path.to_string_lossy();
                                        if let Some(parsed) =
                                            parse_apply_patch_result(&value, &worktree_path_str)
                                            && let ActionType::FileEdit { changes, .. } = parsed
                                        {
                                            state.changes = changes;
                                        }
                                    }

                                    let entry = state.to_normalized_entry();
                                    replace_normalized_entry(
                                        &msg_store,
                                        state.index.unwrap(),
                                        entry,
                                    );
                                }
                            }
                            PendingToolCall::CommandRun { tool_call_id } => {
                                if let Some(mut state) = state.command_runs.remove(&tool_call_id) {
                                    state.status = if is_error {
                                        ToolStatus::Failed
                                    } else {
                                        ToolStatus::Success
                                    };

                                    match payload {
                                        ToolResultPayload::Value { value } => {
                                            let output = if let Some(s) = value.as_str() {
                                                s.to_string()
                                            } else {
                                                serde_json::to_string_pretty(&value)
                                                    .unwrap_or_default()
                                            };

                                            let exit_code = output
                                                .lines()
                                                .find(|line| {
                                                    line.contains("[Process exited with code")
                                                })
                                                .and_then(|line| {
                                                    line.strip_prefix("[Process exited with code ")?
                                                        .strip_suffix("]")?
                                                        .parse::<i32>()
                                                        .ok()
                                                });

                                            state.output = output;
                                            state.exit_code = exit_code;
                                            if exit_code.is_some_and(|rc| rc != 0) {
                                                state.status = ToolStatus::Failed;
                                            }
                                        }
                                        ToolResultPayload::Error { error } => {
                                            state.output = error.message;
                                        }
                                    }

                                    let entry = state.to_normalized_entry();
                                    replace_normalized_entry(
                                        &msg_store,
                                        state.index.unwrap(),
                                        entry,
                                    );
                                }
                            }
                            PendingToolCall::Todo { tool_call_id } => {
                                if let Some(mut state) = state.todo_updates.remove(&tool_call_id) {
                                    state.status = if is_error {
                                        ToolStatus::Failed
                                    } else {
                                        ToolStatus::Success
                                    };
                                    let entry = state.to_normalized_entry();
                                    replace_normalized_entry(
                                        &msg_store,
                                        state.index.unwrap(),
                                        entry,
                                    );
                                }
                            }
                            PendingToolCall::Search { tool_call_id } => {
                                if let Some(mut state) = state.searches.remove(&tool_call_id) {
                                    state.status = if is_error {
                                        ToolStatus::Failed
                                    } else {
                                        ToolStatus::Success
                                    };
                                    let entry = state.to_normalized_entry();
                                    replace_normalized_entry(
                                        &msg_store,
                                        state.index.unwrap(),
                                        entry,
                                    );
                                }
                            }
                            PendingToolCall::Fetch { tool_call_id } => {
                                if let Some(mut state) = state.web_fetches.remove(&tool_call_id) {
                                    state.status = if is_error {
                                        ToolStatus::Failed
                                    } else {
                                        ToolStatus::Success
                                    };
                                    let entry = state.to_normalized_entry();
                                    replace_normalized_entry(
                                        &msg_store,
                                        state.index.unwrap(),
                                        entry,
                                    );
                                }
                            }
                            PendingToolCall::Generic { tool_call_id } => {
                                if let Some(mut state) = state.generic_tools.remove(&tool_call_id) {
                                    state.status = if is_error {
                                        ToolStatus::Failed
                                    } else {
                                        ToolStatus::Success
                                    };

                                    match payload {
                                        ToolResultPayload::Value { value } => {
                                            state.result = Some(value);
                                        }
                                        ToolResultPayload::Error { error } => {
                                            state.result = Some(error.message.into());
                                        }
                                    }

                                    let entry = state.to_normalized_entry();
                                    replace_normalized_entry(
                                        &msg_store,
                                        state.index.unwrap(),
                                        entry,
                                    );
                                }
                            }
                        }
                    }
                }

                DroidJson::Completion { final_text, .. } => {
                    let entry = NormalizedEntry {
                        timestamp: None,
                        entry_type: NormalizedEntryType::AssistantMessage,
                        content: final_text.clone(),
                        metadata: None,
                    };
                    add_normalized_entry(&msg_store, &entry_index_provider, entry);
                    sent_completion = true;
                }

                DroidJson::Error { message, .. } => {
                    let entry = NormalizedEntry {
                        timestamp: None,
                        entry_type: NormalizedEntryType::ErrorMessage {
                            error_type: NormalizedEntryError::Other,
                        },
                        content: message.clone(),
                        metadata: None,
                    };
                    add_normalized_entry(&msg_store, &state.entry_index, entry);
                }
            }
        }
    });
}

fn droid_stderr_processor(entry_index_provider: EntryIndexProvider) -> PlainTextLogProcessor {
    PlainTextLogProcessor::builder()
        .normalized_entry_producer(Box::new(|content: String| NormalizedEntry {
            timestamp: None,
            entry_type: NormalizedEntryType::ErrorMessage {
                error_type: NormalizedEntryError::Other,
            },
            content,
            metadata: None,
        }))
        .transform_lines(Box::new(|lines| {
            lines.iter_mut().for_each(|line| {
                *line = strip_ansi_escapes::strip_str(&line);
                // noisy, but seemingly harmless message happens when session is forked
                if line.starts_with("Error fetching session ") {
                    line.clear();
                }
            });
        }))
        .time_gap(std::time::Duration::from_secs(2))
        .index_provider(entry_index_provider)
        .build()
}

/// Extract path from ApplyPatch input format
fn extract_path_from_patch(input: &str) -> String {
    for line in input.lines() {
        if line.starts_with("*** Update File:") || line.starts_with("*** Add File:") {
            return line
                .split(':')
                .nth(1)
                .map(|s| s.trim().to_string())
                .unwrap_or_default();
        }
    }
    String::new()
}

/// Parse ApplyPatch result to extract file changes
fn parse_apply_patch_result(value: &Value, worktree_path: &str) -> Option<ActionType> {
    let parsed_value;
    let result_obj = if value.is_object() {
        value
    } else if let Some(s) = value.as_str() {
        match serde_json::from_str::<Value>(s) {
            Ok(v) => {
                parsed_value = v;
                &parsed_value
            }
            Err(e) => {
                tracing::warn!(
                    error = %e,
                    input = %s,
                    "Failed to parse apply_patch result string as JSON"
                );
                return None;
            }
        }
    } else {
        tracing::warn!(
            value_type = ?value,
            "apply_patch result is neither object nor string"
        );
        return None;
    };

    let file_path = result_obj
        .get("file_path")
        .or_else(|| result_obj.get("value").and_then(|v| v.get("file_path")))
        .and_then(|v: &Value| v.as_str())
        .map(|s| s.to_string())?;

    let diff = result_obj
        .get("diff")
        .or_else(|| result_obj.get("value").and_then(|v| v.get("diff")))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());

    let content = result_obj
        .get("content")
        .or_else(|| result_obj.get("value").and_then(|v| v.get("content")))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());

    let relative_path = make_path_relative(&file_path, worktree_path);

    let changes = if let Some(diff_text) = diff {
        vec![FileChange::Edit {
            unified_diff: normalize_unified_diff(&relative_path, &diff_text),
            has_line_numbers: true,
        }]
    } else if let Some(content_text) = content {
        vec![FileChange::Write {
            content: content_text,
        }]
    } else {
        vec![]
    };

    Some(ActionType::FileEdit {
        path: relative_path,
        changes,
    })
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
pub struct ToolError {
    #[serde(rename = "type")]
    pub kind: String,
    pub message: String,
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
#[serde(untagged)]
pub enum ToolResultPayload {
    Value { value: Value },
    Error { error: ToolError },
}

pub struct EditToolResult {}

#[derive(Deserialize, Serialize, Debug, Clone)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DroidJson {
    System {
        #[serde(default)]
        subtype: Option<String>,
        session_id: String,
        #[serde(default)]
        cwd: Option<String>,
        #[serde(default)]
        tools: Option<Vec<String>>,
        #[serde(default)]
        model: Option<String>,
    },
    Message {
        role: String,
        id: String,
        text: String,
        timestamp: u64,
        session_id: String,
    },
    ToolCall {
        id: String,
        #[serde(rename = "messageId")]
        message_id: String,
        #[serde(rename = "toolId")]
        tool_id: String,
        #[serde(rename = "toolName")]
        tool_name: String,
        parameters: Value,
        timestamp: u64,
        session_id: String,
    },
    ToolResult {
        #[serde(default)]
        id: Option<String>,
        #[serde(rename = "messageId")]
        message_id: String,
        #[serde(rename = "toolId")]
        tool_id: String,
        #[serde(rename = "isError")]
        is_error: bool,
        #[serde(flatten)]
        payload: ToolResultPayload,
        timestamp: u64,
        session_id: String,
    },
    Error {
        source: String,
        message: String,
        timestamp: u64,
    },
    Completion {
        #[serde(rename = "finalText")]
        final_text: String,
        #[serde(default, rename = "numTurns")]
        num_turns: Option<u32>,
        #[serde(default, rename = "durationMs")]
        duration_ms: Option<u64>,
        #[serde(default)]
        timestamp: Option<u64>,
        session_id: String,
    },
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
struct DroidErrorLog {
    pub level: String,
    pub error: DroidErrorDetail,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub tags: Option<serde_json::Value>,
    #[serde(default)]
    pub msg: Option<String>,
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
struct DroidErrorDetail {
    #[serde(default)]
    pub name: Option<String>,
    pub message: String,
    #[serde(default)]
    pub stack: Option<String>,
}

impl DroidJson {
    pub fn session_id(&self) -> Option<&str> {
        match self {
            DroidJson::System { .. } => None, // session might not have been initialized yet
            DroidJson::Message { session_id, .. } => Some(session_id),
            DroidJson::ToolCall { session_id, .. } => Some(session_id),
            DroidJson::ToolResult { session_id, .. } => Some(session_id),
            DroidJson::Completion { session_id, .. } => Some(session_id),
            DroidJson::Error { .. } => None,
        }
    }
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
#[serde(tag = "toolName", content = "parameters")]
pub enum DroidToolData {
    Read {
        #[serde(alias = "path")]
        file_path: String,
    },
    LS {
        directory_path: String,
        #[serde(default)]
        #[serde(rename = "ignorePatterns")]
        ignore_patterns: Option<Vec<String>>,
    },
    Glob {
        folder: String,
        patterns: Vec<String>,
        #[serde(default)]
        #[serde(rename = "excludePatterns")]
        exclude_patterns: Option<Vec<String>>,
    },
    Grep {
        pattern: String,
        #[serde(default)]
        path: Option<String>,
        #[serde(default)]
        #[serde(rename = "caseSensitive")]
        case_sensitive: Option<bool>,
    },
    Execute {
        command: String,
        #[serde(default)]
        timeout: Option<u64>,
        #[serde(default)]
        #[serde(rename = "riskLevel")]
        risk_level: Option<Value>,
    },
    Edit {
        #[serde(alias = "path")]
        file_path: String,
        #[serde(alias = "old_str")]
        old_string: String,
        #[serde(alias = "new_str")]
        new_string: String,
    },
    MultiEdit {
        #[serde(alias = "path")]
        file_path: String,
        #[serde(alias = "changes")]
        edits: Vec<DroidEditItem>,
    },
    Create {
        #[serde(alias = "path")]
        file_path: String,
        content: String,
    },
    ApplyPatch {
        input: String,
    },
    TodoWrite {
        todos: Vec<DroidTodoItem>,
    },
    WebSearch {
        query: String,
        #[serde(default)]
        max_results: Option<u32>,
    },
    FetchUrl {
        url: String,
        #[serde(default)]
        method: Option<String>,
    },
    ExitSpecMode {
        #[serde(default)]
        reason: Option<String>,
    },
    #[serde(rename = "slack_post_message")]
    SlackPostMessage {
        channel: String,
        text: String,
    },
    #[serde(untagged)]
    Unknown {
        #[serde(flatten)]
        data: std::collections::HashMap<String, Value>,
    },
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
pub struct DroidTodoItem {
    #[serde(default)]
    pub id: Option<String>,
    pub content: String,
    pub status: String,
    #[serde(default)]
    pub priority: Option<String>,
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
pub struct DroidEditItem {
    pub old_string: Option<String>,
    pub new_string: Option<String>,
}

trait ToNormalizedEntry {
    fn to_normalized_entry(&self) -> NormalizedEntry;
}

#[derive(Debug, Clone)]
struct FileReadState {
    index: Option<usize>,
    path: String,
    status: ToolStatus,
}

impl ToNormalizedEntry for FileReadState {
    fn to_normalized_entry(&self) -> NormalizedEntry {
        NormalizedEntry {
            timestamp: None,
            entry_type: NormalizedEntryType::ToolUse {
                tool_name: "read".to_string(),
                action_type: ActionType::FileRead {
                    path: self.path.clone(),
                },
                status: self.status.clone(),
            },
            content: self.path.clone(),
            metadata: None,
        }
    }
}

#[derive(Debug, Clone)]
struct FileEditState {
    index: Option<usize>,
    path: String,
    changes: Vec<FileChange>,
    status: ToolStatus,
}

impl ToNormalizedEntry for FileEditState {
    fn to_normalized_entry(&self) -> NormalizedEntry {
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
            content: self.path.clone(),
            metadata: None,
        }
    }
}

#[derive(Debug, Clone)]
struct CommandRunState {
    index: Option<usize>,
    command: String,
    output: String,
    status: ToolStatus,
    exit_code: Option<i32>,
}

impl ToNormalizedEntry for CommandRunState {
    fn to_normalized_entry(&self) -> NormalizedEntry {
        let result = if self.output.is_empty() && self.exit_code.is_none() {
            None
        } else {
            Some(CommandRunResult {
                exit_status: self
                    .exit_code
                    .map(|code| CommandExitStatus::ExitCode { code }),
                output: if self.output.is_empty() {
                    None
                } else {
                    Some(self.output.clone())
                },
            })
        };

        NormalizedEntry {
            timestamp: None,
            entry_type: NormalizedEntryType::ToolUse {
                tool_name: "bash".to_string(),
                action_type: ActionType::CommandRun {
                    command: self.command.clone(),
                    result,
                },
                status: self.status.clone(),
            },
            content: self.command.clone(),
            metadata: None,
        }
    }
}

#[derive(Debug, Clone)]
struct TodoManagementState {
    index: Option<usize>,
    todos: Vec<TodoItem>,
    status: ToolStatus,
}

impl ToNormalizedEntry for TodoManagementState {
    fn to_normalized_entry(&self) -> NormalizedEntry {
        let content = if self.todos.is_empty() {
            "TODO list updated".to_string()
        } else {
            format!("TODO list updated ({} items)", self.todos.len())
        };

        NormalizedEntry {
            timestamp: None,
            entry_type: NormalizedEntryType::ToolUse {
                tool_name: "todo".to_string(),
                action_type: ActionType::TodoManagement {
                    todos: self.todos.clone(),
                    operation: "update".to_string(),
                },
                status: self.status.clone(),
            },
            content,
            metadata: None,
        }
    }
}

#[derive(Debug, Clone)]
struct SearchState {
    index: Option<usize>,
    query: String,
    status: ToolStatus,
}

impl ToNormalizedEntry for SearchState {
    fn to_normalized_entry(&self) -> NormalizedEntry {
        NormalizedEntry {
            timestamp: None,
            entry_type: NormalizedEntryType::ToolUse {
                tool_name: "search".to_string(),
                action_type: ActionType::Search {
                    query: self.query.clone(),
                },
                status: self.status.clone(),
            },
            content: self.query.clone(),
            metadata: None,
        }
    }
}

#[derive(Debug, Clone)]
struct WebFetchState {
    index: Option<usize>,
    url: String,
    status: ToolStatus,
}

impl ToNormalizedEntry for WebFetchState {
    fn to_normalized_entry(&self) -> NormalizedEntry {
        NormalizedEntry {
            timestamp: None,
            entry_type: NormalizedEntryType::ToolUse {
                tool_name: "fetch".to_string(),
                action_type: ActionType::WebFetch {
                    url: self.url.clone(),
                },
                status: self.status.clone(),
            },
            content: self.url.clone(),
            metadata: None,
        }
    }
}

#[derive(Debug, Clone)]
struct GenericToolState {
    index: Option<usize>,
    name: String,
    arguments: Option<Value>,
    status: ToolStatus,
    result: Option<Value>,
}

impl ToNormalizedEntry for GenericToolState {
    fn to_normalized_entry(&self) -> NormalizedEntry {
        NormalizedEntry {
            timestamp: None,
            entry_type: NormalizedEntryType::ToolUse {
                tool_name: self.name.clone(),
                action_type: ActionType::Tool {
                    tool_name: self.name.clone(),
                    arguments: self.arguments.clone(),
                    result: self.result.clone().map(|value| {
                        if let Some(str) = value.as_str() {
                            ToolResult::markdown(str)
                        } else {
                            ToolResult::json(value)
                        }
                    }),
                },
                status: self.status.clone(),
            },
            content: self.name.clone(),
            metadata: None,
        }
    }
}

type ToolCallId = String;

#[derive(Debug, Clone)]
enum PendingToolCall {
    Read { tool_call_id: ToolCallId },
    FileEdit { tool_call_id: ToolCallId },
    CommandRun { tool_call_id: ToolCallId },
    Todo { tool_call_id: ToolCallId },
    Search { tool_call_id: ToolCallId },
    Fetch { tool_call_id: ToolCallId },
    Generic { tool_call_id: ToolCallId },
}

// Tracks tool-calls from creation to completion updating tool arguments and results as they come in
#[derive(Debug, Clone)]
struct ToolCallStates {
    entry_index: EntryIndexProvider,
    file_reads: HashMap<String, FileReadState>,
    file_edits: HashMap<String, FileEditState>,
    command_runs: HashMap<String, CommandRunState>,
    todo_updates: HashMap<String, TodoManagementState>,
    searches: HashMap<String, SearchState>,
    web_fetches: HashMap<String, WebFetchState>,
    generic_tools: HashMap<String, GenericToolState>,
    pending_fifo: VecDeque<PendingToolCall>,
    model_reported: bool,
}

impl ToolCallStates {
    fn new(entry_index: EntryIndexProvider) -> Self {
        Self {
            entry_index,
            file_reads: HashMap::new(),
            file_edits: HashMap::new(),
            command_runs: HashMap::new(),
            todo_updates: HashMap::new(),
            searches: HashMap::new(),
            web_fetches: HashMap::new(),
            generic_tools: HashMap::new(),
            pending_fifo: VecDeque::new(),
            model_reported: false,
        }
    }
}

#[cfg(test)]
mod tests {
    //! Fixtures are `droid exec --output-format stream-json` lines. They are
    //! synthetic, shaped after the `DroidJson` serde types above and the
    //! sample output recorded in the commit that added this executor.

    use serde_json::json;

    use super::*;
    use crate::logs::utils::test_support::{NormalizedRun, entry_kind, run_normalizer};

    const WT: &str = "/tmp/wt";
    const SID: &str = "59a75629-c0c4-451f-a3c7-8e9eab05484a";

    async fn run(lines: &[String]) -> NormalizedRun {
        run_normalizer(lines, |store| {
            let index = EntryIndexProvider::start_from(&store);
            normalize_logs(store, Path::new(WT), index)
        })
        .await
    }

    fn system(model: &str) -> String {
        json!({
            "type": "system",
            "subtype": "init",
            "cwd": WT,
            "session_id": SID,
            "tools": ["Read", "LS", "Execute", "Edit", "ApplyPatch"],
            "model": model,
        })
        .to_string()
    }

    fn message(role: &str, text: &str) -> String {
        json!({
            "type": "message",
            "role": role,
            "id": "m1",
            "text": text,
            "timestamp": 1,
            "session_id": SID,
        })
        .to_string()
    }

    fn call(id: &str, tool: &str, parameters: Value) -> String {
        json!({
            "type": "tool_call",
            "id": id,
            "messageId": "m2",
            "toolId": tool,
            "toolName": tool,
            "parameters": parameters,
            "timestamp": 2,
            "session_id": SID,
        })
        .to_string()
    }

    fn result(id: &str, tool: &str, is_error: bool, payload: Value) -> String {
        let mut line = json!({
            "type": "tool_result",
            "id": id,
            "messageId": "m3",
            "toolId": tool,
            "isError": is_error,
            "timestamp": 3,
            "session_id": SID,
        });
        for (k, v) in payload.as_object().unwrap() {
            line[k] = v.clone();
        }
        line.to_string()
    }

    fn ok(id: &str, tool: &str, value: Value) -> String {
        result(id, tool, false, json!({ "value": value }))
    }

    fn completion(text: &str) -> String {
        json!({
            "type": "completion",
            "finalText": text,
            "numTurns": 2,
            "durationMs": 1200,
            "session_id": SID,
        })
        .to_string()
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

    #[tokio::test]
    async fn messages_model_and_session_id() {
        let run = run(&[
            system("gpt-5-codex"),
            system("other-model"),
            message("user", "run ls"),
            message("assistant", "I'll run ls."),
            message("tool", "odd role"),
        ])
        .await;

        assert_eq!(run.session_ids, vec![SID.to_string()]);
        let got: Vec<_> = run
            .entries
            .iter()
            .map(|e| (entry_kind(e), e.content.as_str()))
            .collect();
        assert_eq!(
            got,
            vec![
                ("system_message".to_string(), "model: gpt-5-codex"),
                ("user_message".to_string(), "run ls"),
                ("assistant_message".to_string(), "I'll run ls."),
                ("system_message".to_string(), "odd role"),
            ]
        );
    }

    #[tokio::test]
    async fn completion_is_the_final_assistant_message() {
        let run = run(&[
            message("assistant", "Working on it"),
            completion("All done."),
            // Droid repeats the final text as a message; it must not show twice.
            message("assistant", "All done."),
        ])
        .await;
        let contents: Vec<_> = run.entries.iter().map(|e| e.content.as_str()).collect();
        assert_eq!(contents, vec!["Working on it", "All done."]);
        assert!(matches!(
            run.entries[1].entry_type,
            NormalizedEntryType::AssistantMessage
        ));
    }

    #[tokio::test]
    async fn read_and_ls_are_relative_file_reads() {
        let run = run(&[
            call(
                "c1",
                "Read",
                json!({ "file_path": format!("{WT}/src/main.rs") }),
            ),
            ok("c1", "Read", json!("fn main() {}")),
            call("c2", "LS", json!({ "directory_path": format!("{WT}/src") })),
            result(
                "c2",
                "LS",
                true,
                json!({ "error": { "type": "fs", "message": "ENOENT" } }),
            ),
        ])
        .await;

        assert_eq!(run.entries.len(), 2);
        let (name, action, status) = tool_use(&run.entries[0]);
        assert_eq!(name, "read");
        assert!(matches!(action, ActionType::FileRead { path } if path == "src/main.rs"));
        assert!(matches!(status, ToolStatus::Success));
        assert!(matches!(
            tool_use(&run.versions[&0][0]).2,
            ToolStatus::Created
        ));

        let (_, action, status) = tool_use(&run.entries[1]);
        assert!(matches!(action, ActionType::FileRead { path } if path == "src"));
        assert!(matches!(status, ToolStatus::Failed));
    }

    #[tokio::test]
    async fn execute_parses_exit_code_from_output() {
        let run = run(&[
            call(
                "c1",
                "Execute",
                json!({ "command": "ls -la", "riskLevel": "low" }),
            ),
            ok(
                "c1",
                "Execute",
                json!("total 16\nREADME.md\n\n[Process exited with code 0]"),
            ),
            call("c2", "Execute", json!({ "command": "cargo test" })),
            ok(
                "c2",
                "Execute",
                json!("error\n[Process exited with code 101]"),
            ),
            call("c3", "Execute", json!({ "command": "rm /etc/hosts" })),
            result(
                "c3",
                "Execute",
                true,
                json!({ "error": { "type": "permission", "message": "Insufficient permissions" } }),
            ),
        ])
        .await;
        assert_eq!(run.entries.len(), 3);

        let check = |i: usize| match tool_use(&run.entries[i]) {
            ("bash", ActionType::CommandRun { command, result }, status) => {
                (command.clone(), result.clone().unwrap(), status.clone())
            }
            other => panic!("unexpected {other:?}"),
        };

        let (command, result, status) = check(0);
        assert_eq!(command, "ls -la");
        assert!(matches!(status, ToolStatus::Success));
        assert!(matches!(
            result.exit_status,
            Some(CommandExitStatus::ExitCode { code: 0 })
        ));
        assert!(result.output.unwrap().starts_with("total 16"));

        let (_, result, status) = check(1);
        assert!(matches!(status, ToolStatus::Failed));
        assert!(matches!(
            result.exit_status,
            Some(CommandExitStatus::ExitCode { code: 101 })
        ));

        let (_, result, status) = check(2);
        assert!(matches!(status, ToolStatus::Failed));
        assert_eq!(result.output.as_deref(), Some("Insufficient permissions"));
        assert!(result.exit_status.is_none());
    }

    #[tokio::test]
    async fn edit_multiedit_and_create_are_file_edits() {
        let run = run(&[
            call(
                "c1",
                "Edit",
                json!({ "file_path": format!("{WT}/a.txt"), "old_str": "old", "new_str": "new" }),
            ),
            ok("c1", "Edit", json!("ok")),
            call(
                "c2",
                "MultiEdit",
                json!({
                    "path": format!("{WT}/b.txt"),
                    "changes": [
                        { "old_string": "x", "new_string": "y" },
                        { "old_string": null, "new_string": null }
                    ]
                }),
            ),
            call(
                "c3",
                "Create",
                json!({ "file_path": format!("{WT}/c.txt"), "content": "hello\n" }),
            ),
        ])
        .await;
        assert_eq!(run.entries.len(), 3);

        let (name, action, status) = tool_use(&run.entries[0]);
        assert_eq!(name, "edit");
        assert!(matches!(status, ToolStatus::Success));
        let ActionType::FileEdit { path, changes } = action else {
            panic!("expected file edit");
        };
        assert_eq!(path, "a.txt");
        match changes.as_slice() {
            [
                FileChange::Edit {
                    unified_diff,
                    has_line_numbers: false,
                },
            ] => {
                assert!(unified_diff.contains("-old"), "{unified_diff}");
                assert!(unified_diff.contains("+new"), "{unified_diff}");
            }
            other => panic!("unexpected changes {other:?}"),
        }

        let ActionType::FileEdit { path, changes } = tool_use(&run.entries[1]).1 else {
            panic!("expected file edit");
        };
        assert_eq!(path, "b.txt");
        assert_eq!(changes.len(), 1, "empty edit items are dropped");

        let (_, action, status) = tool_use(&run.entries[2]);
        assert!(matches!(status, ToolStatus::Created));
        assert!(matches!(
            action,
            ActionType::FileEdit { path, changes }
                if path == "c.txt"
                    && matches!(changes.as_slice(), [FileChange::Write { content }] if content == "hello\n")
        ));
    }

    fn apply_patch_result_value() -> Value {
        json!({
            "success": true,
            "content": "def f():\n    return 2\n",
            "diff": "--- previous\t\n+++ current\t\n@@ -1,2 +1,2 @@\n def f():\n-    return 1\n+    return 2\n",
            "file_path": format!("{WT}/sorting.py"),
        })
    }

    #[tokio::test]
    async fn apply_patch_takes_changes_from_the_result() {
        let input = "*** Begin Patch\n*** Update File: /tmp/wt/sorting.py\n@@\n-    return 1\n+    return 2\n*** End Patch";
        // The result arrives as a JSON string in `value`.
        let run = run(&[
            call("ApplyPatch_1", "ApplyPatch", json!({ "input": input })),
            ok(
                "ApplyPatch_1",
                "ApplyPatch",
                json!(apply_patch_result_value().to_string()),
            ),
        ])
        .await;

        assert_eq!(run.entries.len(), 1);
        let first = &run.versions[&0][0];
        assert!(matches!(
            tool_use(first).1,
            ActionType::FileEdit { path, changes } if path == "sorting.py" && changes.is_empty()
        ));

        let (_, action, status) = tool_use(&run.entries[0]);
        assert!(matches!(status, ToolStatus::Success));
        let ActionType::FileEdit { path, changes } = action else {
            panic!("expected file edit");
        };
        assert_eq!(path, "sorting.py");
        match changes.as_slice() {
            [
                FileChange::Edit {
                    unified_diff,
                    has_line_numbers: true,
                },
            ] => assert!(unified_diff.contains("+    return 2"), "{unified_diff}"),
            other => panic!("unexpected changes {other:?}"),
        }
    }

    /// Suspected bug: the ApplyPatch result is only parsed when the tool
    /// *call id* contains "ApplyPatch" (`tool_call_id.contains("ApplyPatch")`
    /// in the `PendingToolCall::FileEdit` arm). Call ids are opaque ids
    /// (`call_…`, `toolu_…`), not tool names, so with a normal id the diff is
    /// dropped and the edit shows no changes. Unverified against a real droid
    /// log: no recorded droid output was available.
    #[tokio::test]
    #[ignore = "suspected bug: ApplyPatch diff only parsed if the call id contains \"ApplyPatch\""]
    async fn apply_patch_result_is_parsed_for_an_opaque_call_id() {
        let run = run(&[
            call(
                "call_8Jd2",
                "ApplyPatch",
                json!({ "input": "*** Update File: /tmp/wt/sorting.py\n" }),
            ),
            ok("call_8Jd2", "ApplyPatch", apply_patch_result_value()),
        ])
        .await;
        let ActionType::FileEdit { changes, .. } = tool_use(&run.entries[0]).1 else {
            panic!("expected file edit");
        };
        assert_eq!(changes.len(), 1, "{changes:?}");
    }

    #[tokio::test]
    async fn search_todo_fetch_and_spec_mode() {
        let run = run(&[
            call(
                "c1",
                "Glob",
                json!({ "folder": WT, "patterns": ["**/*.rs", "*.toml"] }),
            ),
            ok("c1", "Glob", json!(["a.rs"])),
            call(
                "c2",
                "Grep",
                json!({ "pattern": "TODO", "path": format!("{WT}/src") }),
            ),
            call(
                "c3",
                "TodoWrite",
                json!({ "todos": [
                    { "id": "1", "content": "Write tests", "status": "in_progress", "priority": "high" },
                    { "content": "Fix bug", "status": "pending" }
                ] }),
            ),
            call("c4", "WebSearch", json!({ "query": "droid exec docs" })),
            call("c5", "FetchUrl", json!({ "url": "https://example.com/a" })),
            call("c6", "ExitSpecMode", json!({ "reason": "plan ready" })),
        ])
        .await;
        assert_eq!(run.entries.len(), 6);

        let (name, action, status) = tool_use(&run.entries[0]);
        assert_eq!(name, "search");
        assert!(matches!(status, ToolStatus::Success));
        assert!(matches!(action, ActionType::Search { query } if query == "**/*.rs, *.toml"));
        assert_eq!(run.entries[0].content, "**/*.rs, *.toml");

        // Grep is shown as a read of the searched path.
        let (name, action, _) = tool_use(&run.entries[1]);
        assert_eq!(name, "read");
        assert!(matches!(action, ActionType::FileRead { path } if path == "src"));

        let (name, action, _) = tool_use(&run.entries[2]);
        assert_eq!(name, "todo");
        assert_eq!(run.entries[2].content, "TODO list updated (2 items)");
        let ActionType::TodoManagement { todos, operation } = action else {
            panic!("expected todos");
        };
        assert_eq!(operation, "update");
        assert_eq!(todos[0].content, "Write tests");
        assert_eq!(todos[0].status, "in_progress");
        assert_eq!(todos[0].priority.as_deref(), Some("high"));
        assert_eq!(todos[1].priority, None);

        let (name, action, _) = tool_use(&run.entries[3]);
        assert_eq!(name, "fetch");
        assert!(matches!(action, ActionType::WebFetch { url } if url == "droid exec docs"));
        assert!(matches!(
            tool_use(&run.entries[4]).1,
            ActionType::WebFetch { url } if url == "https://example.com/a"
        ));

        assert_eq!(run.entries[5].content, "TODO list updated");
    }

    #[tokio::test]
    async fn unknown_tools_are_generic_with_arguments_and_result() {
        let run = run(&[
            call("c1", "mcp__linear__list_issues", json!({ "team": "ENG" })),
            ok(
                "c1",
                "mcp__linear__list_issues",
                json!({ "issues": [1, 2] }),
            ),
            call(
                "c2",
                "slack_post_message",
                json!({ "channel": "#dev", "text": "hi" }),
            ),
            ok("c2", "slack_post_message", json!("posted")),
        ])
        .await;
        assert_eq!(run.entries.len(), 2);

        let (name, action, status) = tool_use(&run.entries[0]);
        assert_eq!(name, "mcp__linear__list_issues");
        assert!(matches!(status, ToolStatus::Success));
        let ActionType::Tool {
            arguments, result, ..
        } = action
        else {
            panic!("expected generic tool");
        };
        assert_eq!(arguments, &Some(json!({ "team": "ENG" })));
        let result = result.as_ref().unwrap();
        assert!(matches!(
            result.r#type,
            crate::logs::ToolResultValueType::Json
        ));
        assert_eq!(result.value, json!({ "issues": [1, 2] }));

        let ActionType::Tool { result, .. } = tool_use(&run.entries[1]).1 else {
            panic!("expected generic tool");
        };
        let result = result.as_ref().unwrap();
        assert!(matches!(
            result.r#type,
            crate::logs::ToolResultValueType::Markdown
        ));
        assert_eq!(result.value, json!("posted"));
    }

    /// Results are paired with calls first-in-first-out, ignoring their ids.
    /// That is right while results come back in call order.
    #[tokio::test]
    async fn results_pair_with_calls_in_order() {
        let run = run(&[
            call("c1", "Read", json!({ "file_path": "a.rs" })),
            call("c2", "Execute", json!({ "command": "ls" })),
            ok("c1", "Read", json!("...")),
            result(
                "c2",
                "Execute",
                true,
                json!({ "error": { "type": "x", "message": "denied" } }),
            ),
        ])
        .await;
        assert!(matches!(tool_use(&run.entries[0]).2, ToolStatus::Success));
        assert!(matches!(tool_use(&run.entries[1]).2, ToolStatus::Failed));
    }

    /// Suspected bug: if results come back out of call order (parallel tool
    /// calls), the FIFO pairing gives each result to the wrong call even
    /// though `tool_result` carries the call's `id`.
    #[tokio::test]
    #[ignore = "suspected bug: tool results are paired FIFO, ignoring their id"]
    async fn out_of_order_results_pair_by_id() {
        let run = run(&[
            call("c1", "Read", json!({ "file_path": "a.rs" })),
            call("c2", "Execute", json!({ "command": "ls" })),
            ok("c2", "Execute", json!("a.rs\n[Process exited with code 0]")),
            result(
                "c1",
                "Read",
                true,
                json!({ "error": { "type": "x", "message": "ENOENT" } }),
            ),
        ])
        .await;
        assert!(matches!(tool_use(&run.entries[0]).2, ToolStatus::Failed));
        assert!(matches!(tool_use(&run.entries[1]).2, ToolStatus::Success));
    }

    #[tokio::test]
    async fn errors_and_non_json_output() {
        let run = run(&[
            json!({ "type": "error", "source": "cli", "message": "Rate limited", "timestamp": 5 })
                .to_string(),
            json!({
                "level": "error",
                "error": { "name": "FetchError", "message": "Network down", "stack": "at x" },
                "msg": "request failed"
            })
            .to_string(),
            "\u{1b}[33mWarning: update available\u{1b}[0m".to_string(),
            "   ".to_string(),
            // A result with nothing pending is dropped.
            ok("zz", "Read", json!("orphan")),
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
                ("error_message".to_string(), "Rate limited"),
                ("error_message".to_string(), "Network down"),
                ("system_message".to_string(), "Warning: update available"),
            ]
        );
    }

    #[test]
    fn extract_path_from_patch_cases() {
        let cases = [
            ("*** Begin Patch\n*** Update File: src/a.rs\n@@", "src/a.rs"),
            ("*** Add File:   new.txt  \n+hi", "new.txt"),
            ("*** Delete File: gone.txt", ""),
            ("no header", ""),
        ];
        for (input, expected) in cases {
            assert_eq!(extract_path_from_patch(input), expected, "{input:?}");
        }
    }

    #[test]
    fn parse_apply_patch_result_shapes() {
        // Object with diff.
        let parsed = parse_apply_patch_result(&apply_patch_result_value(), WT).unwrap();
        assert!(matches!(
            parsed,
            ActionType::FileEdit { path, changes }
                if path == "sorting.py"
                    && matches!(changes.as_slice(), [FileChange::Edit { .. }])
        ));

        // Nested under `value`, content only.
        let nested = json!({ "value": { "file_path": format!("{WT}/n.txt"), "content": "c" } });
        let parsed = parse_apply_patch_result(&nested, WT).unwrap();
        assert!(matches!(
            parsed,
            ActionType::FileEdit { path, changes }
                if path == "n.txt"
                    && matches!(changes.as_slice(), [FileChange::Write { content }] if content == "c")
        ));

        // Neither diff nor content.
        let bare = json!({ "file_path": "x" });
        assert!(matches!(
            parse_apply_patch_result(&bare, WT),
            Some(ActionType::FileEdit { changes, .. }) if changes.is_empty()
        ));

        // Unusable inputs.
        assert!(parse_apply_patch_result(&json!("not json"), WT).is_none());
        assert!(parse_apply_patch_result(&json!(42), WT).is_none());
        assert!(parse_apply_patch_result(&json!({ "diff": "d" }), WT).is_none());
    }

    #[test]
    fn session_id_only_from_session_scoped_events() {
        let parse = |s: String| serde_json::from_str::<DroidJson>(&s).unwrap();
        assert_eq!(parse(system("m")).session_id(), None);
        assert_eq!(parse(message("user", "x")).session_id(), Some(SID));
        assert_eq!(parse(completion("x")).session_id(), Some(SID));
        let err = json!({ "type": "error", "source": "s", "message": "m", "timestamp": 1 });
        assert_eq!(parse(err.to_string()).session_id(), None);
    }

    async fn run_stderr(chunks: &[&str]) -> NormalizedRun {
        let store = Arc::new(MsgStore::new());
        store.push_stdout(format!("{}\n", message("assistant", "hi")));
        for chunk in chunks {
            store.push_stderr(*chunk);
        }
        store.push_finished();
        crate::logs::utils::test_support::run_normalizer_on(store, |s| {
            let index = EntryIndexProvider::start_from(&s);
            normalize_logs(s, Path::new(WT), index)
        })
        .await
    }

    #[tokio::test]
    async fn stderr_becomes_an_error_entry_without_ansi() {
        let run = run_stderr(&["\u{1b}[31mreal problem\u{1b}[0m\n"]).await;
        let got: Vec<_> = run
            .entries
            .iter()
            .map(|e| (entry_kind(e), e.content.trim().to_string()))
            .collect();
        assert_eq!(
            got,
            vec![
                ("assistant_message".to_string(), "hi".to_string()),
                ("error_message".to_string(), "real problem".to_string()),
            ]
        );
    }

    /// Suspected bug: `droid_stderr_processor` drops the "Error fetching
    /// session" noise by clearing the line, which leaves an empty line in the
    /// buffer with a total length of 0. `PlainTextBuffer::is_empty`'s
    /// `debug_assert!` (logs/plain_text_processor.rs) then panics, killing the
    /// normalizer task in debug builds: the rest of the log is never
    /// normalized. Droid prints this line whenever a session is forked, i.e.
    /// on every follow-up.
    #[tokio::test]
    #[ignore = "suspected bug: filtered stderr line trips a debug_assert and kills the normalizer"]
    async fn stderr_drops_session_fetch_noise() {
        let run = run_stderr(&["Error fetching session abc: 404\n", "real problem\n"]).await;
        let text: String = run.entries.iter().map(|e| e.content.clone()).collect();
        assert!(text.contains("real problem"), "{text:?}");
        assert!(!text.contains("Error fetching session"), "{text:?}");
    }
}
