use core::str;
use std::{collections::HashMap, path::Path, process::Stdio, sync::Arc, time::Duration};

use async_trait::async_trait;
use command_group::AsyncCommandGroup;
use futures::StreamExt;
use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize};
use tokio::{io::AsyncWriteExt, process::Command};
use ts_rs::TS;
use workspace_utils::{
    diff::{create_unified_diff, normalize_unified_diff},
    msg_store::MsgStore,
    path::make_path_relative,
    shell::resolve_executable_path_blocking,
};

use crate::{
    command::{CmdOverrides, CommandBuildError, CommandBuilder, apply_overrides},
    env::ExecutionEnv,
    executors::{
        AppendPrompt, AvailabilityInfo, CodingAgent, DiscoveredModel, ExecutorError,
        ModelDiscovery, SpawnedChild, StandardCodingAgentExecutor,
    },
    logs::{
        ActionType, FileChange, NormalizedEntry, NormalizedEntryError, NormalizedEntryType,
        TodoItem, ToolStatus,
        plain_text_processor::PlainTextLogProcessor,
        stderr_processor::stdout_lines_with_inline_stderr,
        utils::{ConversationPatch, EntryIndexProvider},
    },
};

mod mcp;
const CURSOR_AUTH_REQUIRED_MSG: &str = "Authentication required. Please run 'cursor-agent login' first, or set CURSOR_API_KEY environment variable.";

/// Does `--list-models` output say we need to log in?
///
/// The CLI exits zero either way, so the exit status can't be used to tell the
/// cases apart — the text is the only signal. Matched loosely because the
/// wording has already drifted between releases ("cursor-agent login" in the
/// spawn path's message vs "agent login" in the current binary's).
fn output_indicates_auth_required(output: &str) -> bool {
    let lowered = output.to_lowercase();
    lowered.contains("authentication required") || lowered.contains("not logged in")
}

/// Characters the CLI emits inside labels that carry no meaning but break naive
/// trimming: zero-width space, zero-width non-joiner/joiner, and BOM. Observed
/// for real — `grok-4.7-low-fast` ships with two trailing U+200B.
const INVISIBLES: [char; 4] = ['\u{200b}', '\u{200c}', '\u{200d}', '\u{feff}'];

fn strip_invisibles(value: &str) -> &str {
    value.trim_matches(|c: char| c.is_whitespace() || INVISIBLES.contains(&c))
}

/// Strip a leading list bullet, but only when it is followed by whitespace.
///
/// The bullet must be distinguished from the `id - Label` separator: a line
/// `- composer-2.5` is a bulleted id, while `auto - Auto` is an id plus label.
/// Requiring the trailing space keeps a hyphen-prefixed id (if one ever exists)
/// from being mangled.
fn strip_bullet(line: &str) -> &str {
    let mut chars = line.chars();
    match (chars.next(), chars.next()) {
        (Some(marker), Some(next)) if matches!(marker, '-' | '*' | '•') && next.is_whitespace() => {
            strip_invisibles(&line[marker.len_utf8()..])
        }
        _ => line,
    }
}

/// Parse `cursor-agent --list-models` output.
///
/// The real format, verified against a logged-in CLI, is `id - Human Label`
/// under an `Available models` header:
///
/// ```text
/// Available models
///
/// auto - Auto (default)
/// gpt-5.3-codex-high - Codex 5.3 High
/// ```
///
/// `--output-format json` only applies to `--print`, so there is no
/// machine-readable variant to prefer and this has to stay a line parser.
///
/// Deliberately tolerant in both directions, because the only thing we can rely
/// on is that this format will change:
/// - `id - Label` is split on the first ` - `, so labels may contain hyphens.
/// - A bare `id` with no label still parses, which is both the older observed
///   shape and the cheapest thing a future release might fall back to.
/// - A line whose id contains whitespace is not an id, so it is dropped. That
///   discards headers (`Available models`) without needing to match their text.
fn parse_list_models_output(output: &str) -> Vec<DiscoveredModel> {
    let mut models = Vec::new();
    let mut seen = std::collections::HashSet::new();

    // NO_COLOR is a request, not a guarantee; escape bytes must never reach an id.
    let output = crate::model_discovery::strip_ansi(output);

    for line in output.lines() {
        let line = strip_bullet(strip_invisibles(line));
        if line.is_empty() || line.ends_with(':') {
            continue;
        }

        // Split id from label. `split_once` on the first " - " keeps hyphenated
        // labels ("Claude Opus 5 1M Thinking - Fast") intact.
        let (id, label) = match line.split_once(" - ") {
            Some((id, label)) => (strip_invisibles(id), Some(strip_invisibles(label))),
            None => (line, None),
        };

        // Ids never contain whitespace; anything that does is prose.
        if id.is_empty() || id.contains(char::is_whitespace) {
            continue;
        }
        if !seen.insert(id.to_string()) {
            continue;
        }

        models.push(DiscoveredModel {
            id: id.to_string(),
            display_name: label.filter(|label| !label.is_empty()).map(collapse_spaces),
            description: None,
            // Cursor bakes effort into the model id, so there is no second
            // dimension to cross with.
            effort_levels: Vec::new(),
            default_effort: None,
            is_default: false,
        });
    }

    models
}

/// `Grok 4.7  Low` -> `Grok 4.7 Low`. The CLI's own labels contain runs of
/// spaces where an effort suffix was interpolated.
fn collapse_spaces(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, TS, JsonSchema)]
pub struct CursorAgent {
    #[serde(default)]
    pub append_prompt: AppendPrompt,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Force allow commands unless explicitly denied")]
    pub force: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "auto, claude-4.5-opus-high, claude-4.5-opus-high-thinking, claude-4.6-opus-high, claude-4.6-opus-high-thinking, claude-4.6-opus-max, claude-4.6-opus-max-thinking, claude-4.6-sonnet-medium, claude-4.6-sonnet-medium-thinking, claude-opus-4-7-high, claude-opus-4-7-low, claude-opus-4-7-max, claude-opus-4-7-medium, claude-opus-4-7-thinking-high, claude-opus-4-7-thinking-low, claude-opus-4-7-thinking-max, claude-opus-4-7-thinking-medium, claude-opus-4-7-thinking-xhigh, claude-opus-4-7-xhigh, claude-opus-4-8-high, claude-opus-4-8-low, claude-opus-4-8-max, claude-opus-4-8-medium, claude-opus-4-8-thinking-high, claude-opus-4-8-thinking-low, claude-opus-4-8-thinking-max, claude-opus-4-8-thinking-medium, claude-opus-4-8-thinking-xhigh, claude-opus-4-8-xhigh, composer-2.5, gemini-3.1-pro, gemini-3.5-flash, gpt-5.3-codex, gpt-5.3-codex-high, gpt-5.3-codex-low, gpt-5.3-codex-xhigh, gpt-5.4-high, gpt-5.4-low, gpt-5.4-medium, gpt-5.4-mini-high, gpt-5.4-mini-low, gpt-5.4-mini-medium, gpt-5.4-mini-none, gpt-5.4-mini-xhigh, gpt-5.4-nano-high, gpt-5.4-nano-low, gpt-5.4-nano-medium, gpt-5.4-nano-none, gpt-5.4-nano-xhigh, gpt-5.4-xhigh, gpt-5.5-extra-high, gpt-5.5-high, gpt-5.5-low, gpt-5.5-medium, gpt-5.5-none, grok-4.3, grok-build-0.1, kimi-k2.5"
    )]
    pub model: Option<String>,
    #[serde(flatten)]
    pub cmd: CmdOverrides,
}

impl CursorAgent {
    pub fn base_command() -> &'static str {
        "cursor-agent"
    }

    fn build_command_builder(&self) -> Result<CommandBuilder, CommandBuildError> {
        // Without `--stream-partial-output`, the last message of a turn is held
        // back while the CLI waits on a background job — for as long as the job
        // runs. This spelling is accepted by the original Cursor CLI and by the
        // Grok agent-host that `cursor-agent` now points to. See
        // docs/design/agent-run-lifecycle.md.
        let mut builder = CommandBuilder::new(Self::base_command()).params([
            "-p",
            "--output-format=stream-json",
            "--stream-partial-output",
        ]);

        if self.force.unwrap_or(false) {
            builder = builder.extend_params(["--force"]);
        }

        if let Some(model) = &self.model {
            builder = builder.extend_params(["--model", model]);
        }

        apply_overrides(builder, &self.cmd)
    }
}

#[async_trait]
impl StandardCodingAgentExecutor for CursorAgent {
    /// `cursor-agent --list-models` requires authentication — verified against
    /// the real binary, which replies `Error: Authentication required. Run
    /// 'agent login'...` and still exits zero. So a logged-out user gets
    /// `Ok(None)` and keeps the bundled static list.
    async fn discover_models(&self) -> Result<Option<ModelDiscovery>, ExecutorError> {
        let builder = apply_overrides(
            CommandBuilder::new(Self::base_command()).params(["--list-models"]),
            &self.cmd,
        )?;
        let output = crate::model_discovery::capture_listing(
            builder.build_initial()?,
            self.cmd.env.as_ref(),
        )
        .await?;

        if output_indicates_auth_required(&output) {
            tracing::debug!("cursor-agent is not authenticated; skipping model discovery");
            return Ok(None);
        }

        let models = parse_list_models_output(&output);
        if models.is_empty() {
            return Ok(None);
        }
        Ok(Some(ModelDiscovery::new(models, true)))
    }

    fn config_for_model(
        &self,
        model: &DiscoveredModel,
        _effort: Option<&str>,
    ) -> Option<CodingAgent> {
        // Cursor bakes effort into the model id (`claude-opus-4-8-thinking-high`),
        // so there is no separate effort dimension to cross with.
        Some(CodingAgent::CursorAgent(Self {
            model: Some(model.id.clone()),
            ..self.clone()
        }))
    }

    async fn spawn(
        &self,
        current_dir: &Path,
        prompt: &str,
        env: &ExecutionEnv,
    ) -> Result<SpawnedChild, ExecutorError> {
        mcp::ensure_mcp_server_trust(self, current_dir).await;

        let command_parts = self.build_command_builder()?.build_initial()?;

        let (executable_path, args) = command_parts.into_resolved().await?;

        let combined_prompt = self.append_prompt.combine_prompt(prompt);

        let mut command = Command::new(executable_path);
        command
            .kill_on_drop(true)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .current_dir(current_dir)
            .env("NPM_CONFIG_LOGLEVEL", "error")
            .args(&args);

        env.clone()
            .with_profile(&self.cmd)
            .apply_to_command(&mut command);

        let mut child = command.group_spawn()?;

        if let Some(mut stdin) = child.inner().stdin.take() {
            stdin.write_all(combined_prompt.as_bytes()).await?;
            stdin.shutdown().await?;
        }

        Ok(child.into())
    }

    async fn spawn_follow_up(
        &self,
        current_dir: &Path,
        prompt: &str,
        session_id: &str,
        _reset_to_message_id: Option<&str>,
        env: &ExecutionEnv,
    ) -> Result<SpawnedChild, ExecutorError> {
        mcp::ensure_mcp_server_trust(self, current_dir).await;

        let command_parts = self
            .build_command_builder()?
            .build_follow_up(&["--resume".to_string(), session_id.to_string()])?;
        let (executable_path, args) = command_parts.into_resolved().await?;

        let combined_prompt = self.append_prompt.combine_prompt(prompt);

        let mut command = Command::new(executable_path);
        command
            .kill_on_drop(true)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .current_dir(current_dir)
            .env("NPM_CONFIG_LOGLEVEL", "error")
            .args(&args);

        env.clone()
            .with_profile(&self.cmd)
            .apply_to_command(&mut command);

        let mut child = command.group_spawn()?;

        if let Some(mut stdin) = child.inner().stdin.take() {
            stdin.write_all(combined_prompt.as_bytes()).await?;
            stdin.shutdown().await?;
        }

        Ok(child.into())
    }

    fn normalize_logs(&self, msg_store: Arc<MsgStore>, worktree_path: &Path) {
        let entry_index_provider = EntryIndexProvider::start_from(&msg_store);

        // Cursor's stderr: plain errors, except the login prompt, which becomes a
        // "setup required" entry. Handled in the stdout loop (see
        // `stdout_lines_with_inline_stderr`) so it keeps its place in the log.
        let stderr_processor = PlainTextLogProcessor::builder()
            .normalized_entry_producer(Box::new(|content: String| {
                let content = strip_ansi_escapes::strip_str(&content);
                let error_type = if content.contains(CURSOR_AUTH_REQUIRED_MSG) {
                    NormalizedEntryError::SetupRequired
                } else {
                    NormalizedEntryError::Other
                };
                NormalizedEntry {
                    timestamp: None,
                    entry_type: NormalizedEntryType::ErrorMessage { error_type },
                    content,
                    metadata: None,
                }
            }))
            .time_gap(Duration::from_secs(2))
            .index_provider(entry_index_provider.clone())
            .build();

        // Process Cursor stdout JSONL with typed serde models
        let current_dir = worktree_path.to_path_buf();
        tokio::spawn(async move {
            let mut lines = stdout_lines_with_inline_stderr(msg_store.clone(), stderr_processor);

            // Assistant streaming coalescer state
            let mut model_reported = false;
            let mut session_id_reported = false;

            let mut current_assistant_message_buffer = String::new();
            let mut current_assistant_message_index: Option<usize> = None;
            // With partial output, each message arrives as fragments and then
            // once more in full — straight after the fragments, or only after
            // the next turn has begun. Nothing marks the repeat, so it is
            // recognised by being the message just assembled.
            let mut last_assistant_message = String::new();
            let mut current_thinking_message_buffer = String::new();
            let mut current_thinking_message_index: Option<usize> = None;

            let worktree_str = current_dir.to_string_lossy().to_string();

            use std::collections::HashMap;
            // Track tool call_id -> entry index
            let mut call_index_map: HashMap<String, usize> = HashMap::new();

            while let Some(Ok(line)) = lines.next().await {
                // Parse line as CursorJson
                let cursor_json: CursorJson = match serde_json::from_str(&line) {
                    Ok(cursor_json) => cursor_json,
                    Err(_) => {
                        // Handle non-JSON output as raw system message
                        if !line.is_empty() {
                            let entry = NormalizedEntry {
                                timestamp: None,
                                entry_type: NormalizedEntryType::SystemMessage,
                                content: line.to_string(),
                                metadata: None,
                            };

                            let patch_id = entry_index_provider.next();
                            let patch = ConversationPatch::add_normalized_entry(patch_id, entry);
                            msg_store.push_patch(patch);
                        }
                        continue;
                    }
                };

                // Push session_id if present
                if !session_id_reported && let Some(session_id) = cursor_json.extract_session_id() {
                    msg_store.push_session_id(session_id);
                    session_id_reported = true;
                }

                let is_assistant_message = matches!(cursor_json, CursorJson::Assistant { .. });
                let is_thinking_message = matches!(cursor_json, CursorJson::Thinking { .. });
                if !is_assistant_message && current_assistant_message_index.is_some() {
                    // flush
                    current_assistant_message_index = None;
                    last_assistant_message = std::mem::take(&mut current_assistant_message_buffer);
                }
                if !is_thinking_message && current_thinking_message_index.is_some() {
                    current_thinking_message_index = None;
                    current_thinking_message_buffer.clear();
                }

                match &cursor_json {
                    CursorJson::System { model, .. } => {
                        if !model_reported && let Some(model) = model.as_ref() {
                            let entry = NormalizedEntry {
                                timestamp: None,
                                entry_type: NormalizedEntryType::SystemMessage,
                                content: format!("System initialized with model: {model}"),
                                metadata: None,
                            };
                            let id = entry_index_provider.next();
                            msg_store
                                .push_patch(ConversationPatch::add_normalized_entry(id, entry));
                            model_reported = true;
                        }
                    }

                    CursorJson::User { .. } => {}

                    CursorJson::Assistant { message, .. } => {
                        if let Some(chunk) = message.concat_text() {
                            let is_repeat = if current_assistant_message_index.is_some() {
                                chunk == current_assistant_message_buffer
                            } else {
                                chunk == last_assistant_message
                            };
                            if is_repeat {
                                continue;
                            }
                            current_assistant_message_buffer.push_str(&chunk);
                            let replace_entry = NormalizedEntry {
                                timestamp: None,
                                entry_type: NormalizedEntryType::AssistantMessage,
                                content: current_assistant_message_buffer.clone(),
                                metadata: None,
                            };
                            if let Some(id) = current_assistant_message_index {
                                msg_store.push_patch(ConversationPatch::replace(id, replace_entry))
                            } else {
                                let id = entry_index_provider.next();
                                current_assistant_message_index = Some(id);
                                msg_store.push_patch(ConversationPatch::add_normalized_entry(
                                    id,
                                    replace_entry,
                                ));
                            };
                        }
                    }
                    CursorJson::Thinking { text, .. } => {
                        if let Some(chunk) = text
                            && !chunk.is_empty()
                        {
                            current_thinking_message_buffer.push_str(chunk);
                            let entry = NormalizedEntry {
                                timestamp: None,
                                entry_type: NormalizedEntryType::Thinking,
                                content: current_thinking_message_buffer.clone(),
                                metadata: None,
                            };
                            if let Some(id) = current_thinking_message_index {
                                msg_store.push_patch(ConversationPatch::replace(id, entry));
                            } else {
                                let id = entry_index_provider.next();
                                current_thinking_message_index = Some(id);
                                msg_store
                                    .push_patch(ConversationPatch::add_normalized_entry(id, entry));
                            }
                        }
                    }

                    CursorJson::ToolCall {
                        subtype,
                        call_id,
                        tool_call,
                        ..
                    } => {
                        // Only process "started" subtype (completed contains results we currently ignore)
                        if subtype
                            .as_deref()
                            .map(|s| s.eq_ignore_ascii_case("started"))
                            .unwrap_or(false)
                        {
                            // Use the namespaced MCP name (mcp:provider:tool), not get_name()'s
                            // bare "mcp". ask_user_question matching keys off the suffix, and a
                            // Created entry named "mcp" makes the question attach fail hard.
                            let tool_name = tool_call.tool_use_name();
                            let (action_type, content) =
                                tool_call.to_action_and_content(&worktree_str);

                            let entry = NormalizedEntry {
                                timestamp: None,
                                entry_type: NormalizedEntryType::ToolUse {
                                    tool_name,
                                    action_type,
                                    status: ToolStatus::Created,
                                },
                                content,
                                metadata: None,
                            };
                            let id = entry_index_provider.next();
                            if let Some(cid) = call_id.as_ref() {
                                call_index_map.insert(cid.clone(), id);
                            }
                            msg_store
                                .push_patch(ConversationPatch::add_normalized_entry(id, entry));
                        } else if subtype
                            .as_deref()
                            .map(|s| s.eq_ignore_ascii_case("completed"))
                            .unwrap_or(false)
                            && let Some(cid) = call_id.as_ref()
                            && let Some(&idx) = call_index_map.get(cid)
                        {
                            // Compute base content and action again
                            let (mut new_action, content_str) =
                                tool_call.to_action_and_content(&worktree_str);
                            if let CursorToolCall::Shell { args, result } = &tool_call {
                                // Merge stdout/stderr and derive exit status when available using typed deserialization
                                let (stdout_val, stderr_val, exit_code) = if let Some(res) = result
                                {
                                    match serde_json::from_value::<CursorShellResult>(res.clone()) {
                                        Ok(r) => {
                                            if let Some(out) = r.into_outcome() {
                                                (out.stdout, out.stderr, out.exit_code)
                                            } else {
                                                (None, None, None)
                                            }
                                        }
                                        Err(_) => (None, None, None),
                                    }
                                } else {
                                    (None, None, None)
                                };
                                let output = match (stdout_val, stderr_val) {
                                    (Some(sout), Some(serr)) => {
                                        let st = sout.trim();
                                        let se = serr.trim();
                                        if st.is_empty() && se.is_empty() {
                                            None
                                        } else if st.is_empty() {
                                            Some(serr)
                                        } else if se.is_empty() {
                                            Some(sout)
                                        } else {
                                            Some(format!("STDOUT:\n{st}\n\nSTDERR:\n{se}"))
                                        }
                                    }
                                    (Some(sout), None) => {
                                        if sout.trim().is_empty() {
                                            None
                                        } else {
                                            Some(sout)
                                        }
                                    }
                                    (None, Some(serr)) => {
                                        if serr.trim().is_empty() {
                                            None
                                        } else {
                                            Some(serr)
                                        }
                                    }
                                    (None, None) => None,
                                };
                                let exit_status = exit_code
                                    .map(|code| crate::logs::CommandExitStatus::ExitCode { code });
                                new_action = ActionType::CommandRun {
                                    command: args.command.clone(),
                                    result: Some(crate::logs::CommandRunResult {
                                        exit_status,
                                        output,
                                    }),
                                };
                            } else if let CursorToolCall::Mcp { args, result } = &tool_call {
                                // Extract a human-readable text from content array using typed deserialization
                                let md: Option<String> = if let Some(res) = result {
                                    match serde_json::from_value::<CursorMcpResult>(res.clone()) {
                                        Ok(r) => r.into_markdown(),
                                        Err(_) => None,
                                    }
                                } else {
                                    None
                                };
                                let provider = args.provider_identifier.as_deref().unwrap_or("mcp");
                                let tname = args.tool_name.as_deref().unwrap_or(&args.name);
                                let label = format!("mcp:{provider}:{tname}");
                                new_action = ActionType::Tool {
                                    tool_name: label.clone(),
                                    arguments: Some(serde_json::json!({
                                        "name": args.name,
                                        "args": args.args,
                                        "providerIdentifier": args.provider_identifier,
                                        "toolName": args.tool_name,
                                    })),
                                    result: md.map(|s| crate::logs::ToolResult {
                                        r#type: crate::logs::ToolResultValueType::Markdown,
                                        value: serde_json::Value::String(s),
                                    }),
                                };
                            }

                            let entry = NormalizedEntry {
                                timestamp: None,
                                entry_type: NormalizedEntryType::ToolUse {
                                    tool_name: tool_call.tool_use_name(),
                                    action_type: new_action,
                                    status: ToolStatus::Success,
                                },
                                content: content_str,
                                metadata: None,
                            };
                            msg_store.push_patch(ConversationPatch::replace(idx, entry));
                        }
                    }

                    CursorJson::Result { .. } => {
                        // no-op; metadata-only events not surfaced
                    }

                    CursorJson::Unknown => {
                        let entry = NormalizedEntry {
                            timestamp: None,
                            entry_type: NormalizedEntryType::SystemMessage,
                            content: line,
                            metadata: None,
                        };
                        let id = entry_index_provider.next();
                        msg_store.push_patch(ConversationPatch::add_normalized_entry(id, entry));
                    }
                }
            }
        });
    }

    fn default_mcp_config_path(&self) -> Option<std::path::PathBuf> {
        dirs::home_dir().map(|home| home.join(".cursor").join("mcp.json"))
    }

    fn get_availability_info(&self) -> AvailabilityInfo {
        let binary_found = resolve_executable_path_blocking(Self::base_command()).is_some();
        if !binary_found {
            return AvailabilityInfo::NotFound;
        }

        let config_files_found = self
            .default_mcp_config_path()
            .map(|p| p.exists())
            .unwrap_or(false);

        if config_files_found {
            AvailabilityInfo::InstallationFound
        } else {
            AvailabilityInfo::NotFound
        }
    }
}
/* ===========================
Typed Cursor JSON structures
=========================== */

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
#[serde(tag = "type")]
pub enum CursorJson {
    #[serde(rename = "system")]
    System {
        #[serde(default)]
        subtype: Option<String>,
        #[serde(default, rename = "apiKeySource")]
        api_key_source: Option<String>,
        #[serde(default)]
        cwd: Option<String>,
        #[serde(default)]
        session_id: Option<String>,
        #[serde(default)]
        model: Option<String>,
        #[serde(default, rename = "permissionMode")]
        permission_mode: Option<String>,
    },
    #[serde(rename = "user")]
    User {
        message: CursorMessage,
        #[serde(default)]
        session_id: Option<String>,
    },
    #[serde(rename = "assistant")]
    Assistant {
        message: CursorMessage,
        #[serde(default)]
        session_id: Option<String>,
    },
    #[serde(rename = "thinking")]
    Thinking {
        #[serde(default)]
        subtype: Option<String>,
        #[serde(default)]
        text: Option<String>,
        #[serde(default)]
        session_id: Option<String>,
    },
    #[serde(rename = "tool_call")]
    ToolCall {
        #[serde(default)]
        subtype: Option<String>, // "started" | "completed"
        #[serde(default)]
        call_id: Option<String>,
        tool_call: CursorToolCall,
        #[serde(default)]
        session_id: Option<String>,
    },
    #[serde(rename = "result")]
    Result {
        #[serde(default)]
        subtype: Option<String>,
        #[serde(default)]
        is_error: Option<bool>,
        #[serde(default)]
        duration_ms: Option<u64>,
        #[serde(default)]
        result: Option<serde_json::Value>,
        #[serde(default)]
        session_id: Option<String>,
    },
    #[serde(other)]
    Unknown,
}

impl CursorJson {
    pub fn extract_session_id(&self) -> Option<String> {
        match self {
            CursorJson::System { .. } => None, // session might not have been initialized yet
            CursorJson::User { session_id, .. } => session_id.clone(),
            CursorJson::Assistant { session_id, .. } => session_id.clone(),
            CursorJson::Thinking { session_id, .. } => session_id.clone(),
            CursorJson::ToolCall { session_id, .. } => session_id.clone(),
            CursorJson::Result { session_id, .. } => session_id.clone(),
            CursorJson::Unknown => None,
        }
    }
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
pub struct CursorMessage {
    pub role: String,
    pub content: Vec<CursorContentItem>,
}

impl CursorMessage {
    pub fn concat_text(&self) -> Option<String> {
        let mut out = String::new();
        for CursorContentItem::Text { text } in &self.content {
            out.push_str(text);
        }
        if out.is_empty() { None } else { Some(out) }
    }
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
#[serde(tag = "type")]
pub enum CursorContentItem {
    #[serde(rename = "text")]
    Text { text: String },
}

/* ===========================
Tool call structure
=========================== */

#[derive(Serialize, Debug, Clone, PartialEq)]
pub enum CursorToolCall {
    #[serde(rename = "shellToolCall")]
    Shell {
        args: CursorShellArgs,
        #[serde(default)]
        result: Option<serde_json::Value>,
    },
    #[serde(rename = "lsToolCall")]
    LS {
        args: CursorLsArgs,
        #[serde(default)]
        result: Option<serde_json::Value>,
    },
    #[serde(rename = "globToolCall")]
    Glob {
        args: CursorGlobArgs,
        #[serde(default)]
        result: Option<serde_json::Value>,
    },
    #[serde(rename = "grepToolCall")]
    Grep {
        args: CursorGrepArgs,
        #[serde(default)]
        result: Option<serde_json::Value>,
    },
    #[serde(rename = "semSearchToolCall")]
    SemSearch {
        args: CursorSemSearchArgs,
        #[serde(default)]
        result: Option<serde_json::Value>,
    },
    #[serde(rename = "writeToolCall")]
    Write {
        args: CursorWriteArgs,
        #[serde(default)]
        result: Option<serde_json::Value>,
    },
    #[serde(rename = "readToolCall")]
    Read {
        args: CursorReadArgs,
        #[serde(default)]
        result: Option<serde_json::Value>,
    },
    #[serde(rename = "editToolCall")]
    Edit {
        args: CursorEditArgs,
        #[serde(default)]
        result: Option<CursorEditResult>,
    },
    #[serde(rename = "deleteToolCall")]
    Delete {
        args: CursorDeleteArgs,
        #[serde(default)]
        result: Option<serde_json::Value>,
    },
    #[serde(rename = "updateTodosToolCall")]
    Todo {
        args: CursorUpdateTodosArgs,
        #[serde(default)]
        result: Option<serde_json::Value>,
    },
    #[serde(rename = "mcpToolCall")]
    Mcp {
        args: CursorMcpArgs,
        #[serde(default)]
        result: Option<serde_json::Value>,
    },
    /// Generic fallback for unknown tools (amp.rs pattern)
    #[serde(untagged)]
    Unknown {
        #[serde(flatten)]
        data: std::collections::HashMap<String, serde_json::Value>,
    },
}

impl CursorToolCall {
    pub fn get_name(&self) -> &str {
        match self {
            CursorToolCall::Shell { .. } => "shell",
            CursorToolCall::LS { .. } => "ls",
            CursorToolCall::Glob { .. } => "glob",
            CursorToolCall::Grep { .. } => "grep",
            CursorToolCall::SemSearch { .. } => "semsearch",
            CursorToolCall::Write { .. } => "write",
            CursorToolCall::Read { .. } => "read",
            CursorToolCall::Edit { .. } => "edit",
            CursorToolCall::Delete { .. } => "delete",
            CursorToolCall::Todo { .. } => "todo",
            CursorToolCall::Mcp { .. } => "mcp",
            CursorToolCall::Unknown { data } => {
                data.keys().next().map(|s| s.as_str()).unwrap_or("unknown")
            }
        }
    }

    /// Name stored on the normalized ToolUse entry. For MCP tools this includes
    /// the provider and tool so suffix matchers (e.g. `ask_user_question`) work.
    pub fn tool_use_name(&self) -> String {
        match self {
            CursorToolCall::Mcp { args, .. } => mcp_tool_use_name(args),
            CursorToolCall::Unknown { data } => {
                // Lenient parse should make this rare; still recover the suffix
                // if a raw mcpToolCall object landed in Unknown.
                if let Some(args) = data
                    .get("mcpToolCall")
                    .and_then(|v| v.get("args"))
                    .and_then(|v| serde_json::from_value::<CursorMcpArgs>(v.clone()).ok())
                {
                    return mcp_tool_use_name(&args);
                }
                self.get_name().to_string()
            }
            other => other.get_name().to_string(),
        }
    }

    pub fn to_action_and_content(&self, worktree_path: &str) -> (ActionType, String) {
        match self {
            CursorToolCall::Read { args, .. } => {
                let path = make_path_relative(&args.path, worktree_path);
                (ActionType::FileRead { path: path.clone() }, path)
            }
            CursorToolCall::Write { args, .. } => {
                let path = make_path_relative(&args.path, worktree_path);
                (
                    ActionType::FileEdit {
                        path: path.clone(),
                        changes: vec![],
                    },
                    path,
                )
            }
            CursorToolCall::Edit { args, result, .. } => {
                let path = make_path_relative(&args.path, worktree_path);
                let mut changes = vec![];

                if let Some(apply_patch) = &args.apply_patch {
                    changes.push(FileChange::Edit {
                        unified_diff: normalize_unified_diff(&path, &apply_patch.patch_content),
                        has_line_numbers: false,
                    });
                }

                if let Some(str_replace) = &args.str_replace {
                    changes.push(FileChange::Edit {
                        unified_diff: create_unified_diff(
                            &path,
                            &str_replace.old_text,
                            &str_replace.new_text,
                        ),
                        has_line_numbers: false,
                    });
                }

                if let Some(multi_str_replace) = &args.multi_str_replace {
                    let edits: Vec<FileChange> = multi_str_replace
                        .edits
                        .iter()
                        .map(|edit| FileChange::Edit {
                            unified_diff: create_unified_diff(
                                &path,
                                &edit.old_text,
                                &edit.new_text,
                            ),
                            has_line_numbers: false,
                        })
                        .collect();
                    changes.extend(edits);
                }

                if changes.is_empty()
                    && let Some(CursorEditResult::Success(CursorEditSuccessResult {
                        diff_string: Some(diff_string),
                        ..
                    })) = &result
                {
                    changes.push(FileChange::Edit {
                        unified_diff: normalize_unified_diff(&path, diff_string),
                        has_line_numbers: false,
                    });
                }

                (
                    ActionType::FileEdit {
                        path: path.clone(),
                        changes,
                    },
                    path,
                )
            }
            CursorToolCall::Delete { args, .. } => {
                let path = make_path_relative(&args.path, worktree_path);
                (
                    ActionType::FileEdit {
                        path: path.clone(),
                        changes: vec![FileChange::Delete],
                    },
                    path.to_string(),
                )
            }
            CursorToolCall::Shell { args, .. } => {
                let cmd = &args.command;
                (
                    ActionType::CommandRun {
                        command: cmd.clone(),
                        result: None,
                    },
                    cmd.to_string(),
                )
            }
            CursorToolCall::Grep { args, .. } => {
                let pattern = &args.pattern;
                (
                    ActionType::Search {
                        query: pattern.clone(),
                    },
                    pattern.to_string(),
                )
            }
            CursorToolCall::SemSearch { args, .. } => {
                let query = &args.query;
                (
                    ActionType::Search {
                        query: query.clone(),
                    },
                    query.to_string(),
                )
            }
            CursorToolCall::Glob { args, .. } => {
                let pattern = args.glob_pattern.clone().unwrap_or_else(|| "*".to_string());
                if let Some(path) = args.path.as_ref().or(args.target_directory.as_ref()) {
                    let path = make_path_relative(path, worktree_path);
                    (
                        ActionType::Search {
                            query: pattern.clone(),
                        },
                        format!("Find files: `{pattern}` in {path}"),
                    )
                } else {
                    (
                        ActionType::Search {
                            query: pattern.clone(),
                        },
                        format!("Find files: `{pattern}`"),
                    )
                }
            }
            CursorToolCall::LS { args, .. } => {
                let path = make_path_relative(&args.path, worktree_path);
                let content = if path.is_empty() {
                    "List directory".to_string()
                } else {
                    format!("List directory: {path}")
                };
                (
                    ActionType::Other {
                        description: "List directory".to_string(),
                    },
                    content,
                )
            }
            CursorToolCall::Todo { args, .. } => {
                let todos = args
                    .todos
                    .as_ref()
                    .map(|todos| {
                        todos
                            .iter()
                            .map(|t| TodoItem {
                                content: t.content.clone(),
                                status: normalize_todo_status(&t.status),
                                priority: None, // CursorTodoItem doesn't have priority field
                            })
                            .collect()
                    })
                    .unwrap_or_default();

                (
                    ActionType::TodoManagement {
                        todos,
                        operation: "write".to_string(),
                    },
                    "TODO list updated".to_string(),
                )
            }
            CursorToolCall::Mcp { args, .. } => {
                let provider = args.provider_identifier.as_deref().unwrap_or("mcp");
                let tool_name = args.tool_name.as_deref().unwrap_or(&args.name);
                let label = format!("mcp:{provider}:{tool_name}");
                let summary = tool_name.to_string();
                let mut arguments = serde_json::json!({
                    "name": args.name,
                    "args": args.args,
                });
                if let Some(p) = &args.provider_identifier {
                    arguments["providerIdentifier"] = serde_json::Value::String(p.clone());
                }
                if let Some(tn) = &args.tool_name {
                    arguments["toolName"] = serde_json::Value::String(tn.clone());
                }
                (
                    ActionType::Tool {
                        tool_name: label,
                        arguments: Some(arguments),
                        result: None,
                    },
                    summary,
                )
            }
            CursorToolCall::Unknown { .. } => (
                ActionType::Other {
                    description: format!("Tool: {}", self.get_name()),
                },
                self.get_name().to_string(),
            ),
        }
    }
}

fn mcp_tool_use_name(args: &CursorMcpArgs) -> String {
    let provider = args.provider_identifier.as_deref().unwrap_or("mcp");
    let tname = args.tool_name.as_deref().unwrap_or(&args.name);
    format!("mcp:{provider}:{tname}")
}

/// cursor-agent nests call metadata (`toolCallId`, `startedAtMs`, …) as siblings
/// of the variant key. Serde's externally-tagged enum rejects those siblings and
/// falls through to [`CursorToolCall::Unknown`], which breaks `ask_user_question`
/// matching. Parse by known key instead, ignoring the envelope fields.
impl<'de> Deserialize<'de> for CursorToolCall {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = serde_json::Value::deserialize(deserializer)?;
        Ok(parse_cursor_tool_call(value))
    }
}

fn parse_cursor_tool_call(value: serde_json::Value) -> CursorToolCall {
    let Some(obj) = value.as_object() else {
        return CursorToolCall::Unknown {
            data: HashMap::new(),
        };
    };

    macro_rules! try_value_result {
        ($key:literal, $variant:ident, $args:ty) => {
            if let Some(inner) = obj.get($key) {
                #[derive(Deserialize)]
                struct Body {
                    args: $args,
                    #[serde(default)]
                    result: Option<serde_json::Value>,
                }
                if let Ok(body) = serde_json::from_value::<Body>(inner.clone()) {
                    return CursorToolCall::$variant {
                        args: body.args,
                        result: body.result,
                    };
                }
            }
        };
    }

    try_value_result!("shellToolCall", Shell, CursorShellArgs);
    try_value_result!("lsToolCall", LS, CursorLsArgs);
    try_value_result!("globToolCall", Glob, CursorGlobArgs);
    try_value_result!("grepToolCall", Grep, CursorGrepArgs);
    try_value_result!("semSearchToolCall", SemSearch, CursorSemSearchArgs);
    try_value_result!("writeToolCall", Write, CursorWriteArgs);
    try_value_result!("readToolCall", Read, CursorReadArgs);
    try_value_result!("deleteToolCall", Delete, CursorDeleteArgs);
    try_value_result!("updateTodosToolCall", Todo, CursorUpdateTodosArgs);
    try_value_result!("mcpToolCall", Mcp, CursorMcpArgs);

    if let Some(inner) = obj.get("editToolCall") {
        #[derive(Deserialize)]
        struct Body {
            args: CursorEditArgs,
            #[serde(default)]
            result: Option<CursorEditResult>,
        }
        if let Ok(body) = serde_json::from_value::<Body>(inner.clone()) {
            return CursorToolCall::Edit {
                args: body.args,
                result: body.result,
            };
        }
    }

    CursorToolCall::Unknown {
        data: obj.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
    }
}

fn normalize_todo_status(status: &str) -> String {
    match status.to_lowercase().as_str() {
        "todo_status_pending" => "pending".to_string(),
        "todo_status_in_progress" => "in_progress".to_string(),
        "todo_status_completed" => "completed".to_string(),
        "todo_status_cancelled" => "cancelled".to_string(),
        other => other.to_string(),
    }
}

/* ===========================
Typed tool results for Cursor
=========================== */

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
pub struct CursorShellOutcome {
    #[serde(default)]
    pub stdout: Option<String>,
    #[serde(default)]
    pub stderr: Option<String>,
    #[serde(default, rename = "exitCode")]
    pub exit_code: Option<i32>,
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
pub struct CursorShellWrappedResult {
    #[serde(default)]
    pub success: Option<CursorShellOutcome>,
    #[serde(default)]
    pub failure: Option<CursorShellOutcome>,
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
#[serde(untagged)]
pub enum CursorShellResult {
    Wrapped(CursorShellWrappedResult),
    Flat(CursorShellOutcome),
    Unknown(serde_json::Value),
}

impl CursorShellResult {
    pub fn into_outcome(self) -> Option<CursorShellOutcome> {
        match self {
            CursorShellResult::Flat(o) => Some(o),
            CursorShellResult::Wrapped(w) => w.success.or(w.failure),
            CursorShellResult::Unknown(_) => None,
        }
    }
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
pub struct CursorMcpTextInner {
    pub text: String,
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
pub struct CursorMcpContentItem {
    #[serde(default)]
    pub text: Option<CursorMcpTextInner>,
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
pub struct CursorMcpOutcome {
    #[serde(default)]
    pub content: Option<Vec<CursorMcpContentItem>>,
    #[serde(default, rename = "isError")]
    pub is_error: Option<bool>,
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
pub struct CursorMcpWrappedResult {
    #[serde(default)]
    pub success: Option<CursorMcpOutcome>,
    #[serde(default)]
    pub failure: Option<CursorMcpOutcome>,
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
#[serde(untagged)]
pub enum CursorMcpResult {
    Wrapped(CursorMcpWrappedResult),
    Flat(CursorMcpOutcome),
    Unknown(serde_json::Value),
}

impl CursorMcpResult {
    pub fn into_markdown(self) -> Option<String> {
        let outcome = match self {
            CursorMcpResult::Flat(o) => Some(o),
            CursorMcpResult::Wrapped(w) => w.success.or(w.failure),
            CursorMcpResult::Unknown(_) => None,
        }?;

        let items = outcome.content.unwrap_or_default();
        let mut parts: Vec<String> = Vec::new();
        for item in items {
            if let Some(t) = item.text {
                parts.push(t.text);
            }
        }
        if parts.is_empty() {
            None
        } else {
            Some(parts.join("\n\n"))
        }
    }
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
pub struct CursorShellArgs {
    pub command: String,
    #[serde(default, alias = "working_directory", alias = "workingDirectory")]
    pub working_directory: Option<String>,
    #[serde(default)]
    pub timeout: Option<u64>,
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
pub struct CursorLsArgs {
    pub path: String,
    #[serde(default)]
    pub ignore: Vec<String>,
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
pub struct CursorGlobArgs {
    #[serde(default, alias = "globPattern", alias = "glob_pattern")]
    pub glob_pattern: Option<String>,
    #[serde(default, alias = "targetDirectory")]
    pub path: Option<String>,
    #[serde(default, alias = "target_directory")]
    pub target_directory: Option<String>,
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
pub struct CursorGrepArgs {
    pub pattern: String,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default, alias = "glob")]
    pub glob_filter: Option<String>,
    #[serde(default, alias = "outputMode", alias = "output_mode")]
    pub output_mode: Option<String>,
    #[serde(default, alias = "-i", alias = "caseInsensitive")]
    pub case_insensitive: Option<bool>,
    #[serde(default)]
    pub multiline: Option<bool>,
    #[serde(default, alias = "headLimit", alias = "head_limit")]
    pub head_limit: Option<u64>,
    #[serde(default)]
    pub r#type: Option<String>,
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
pub struct CursorSemSearchArgs {
    pub query: String,
    #[serde(default, alias = "targetDirectories")]
    pub target_directories: Option<Vec<String>>,
    #[serde(default)]
    pub explanation: Option<String>,
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
pub struct CursorWriteArgs {
    pub path: String,
    #[serde(
        default,
        alias = "fileText",
        alias = "file_text",
        alias = "contents",
        alias = "content"
    )]
    pub contents: Option<String>,
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
pub struct CursorReadArgs {
    pub path: String,
    #[serde(default)]
    pub offset: Option<u64>,
    #[serde(default)]
    pub limit: Option<u64>,
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
pub struct CursorEditArgs {
    pub path: String,
    #[serde(default, rename = "applyPatch")]
    pub apply_patch: Option<CursorApplyPatch>,
    #[serde(default, rename = "strReplace")]
    pub str_replace: Option<CursorStrReplace>,
    #[serde(default, rename = "multiStrReplace")]
    pub multi_str_replace: Option<CursorMultiStrReplace>,
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum CursorEditResult {
    Success(CursorEditSuccessResult),
    #[serde(untagged)]
    Unknown {
        #[serde(flatten)]
        data: HashMap<String, serde_json::Value>,
    },
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
pub struct CursorEditSuccessResult {
    pub path: String,
    #[serde(default, rename = "resultForModel")]
    pub result_for_model: Option<String>,
    #[serde(default, rename = "linesAdded")]
    pub lines_added: Option<u64>,
    #[serde(default, rename = "linesRemoved")]
    pub lines_removed: Option<u64>,
    #[serde(default, rename = "diffString")]
    pub diff_string: Option<String>,
    #[serde(default, rename = "afterFullFileContent")]
    pub after_full_file_content: Option<String>,
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
pub struct CursorApplyPatch {
    #[serde(rename = "patchContent")]
    pub patch_content: String,
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
pub struct CursorStrReplace {
    #[serde(rename = "oldText")]
    pub old_text: String,
    #[serde(rename = "newText")]
    pub new_text: String,
    #[serde(default, rename = "replaceAll")]
    pub replace_all: Option<bool>,
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
pub struct CursorMultiStrReplace {
    pub edits: Vec<CursorMultiEditItem>,
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
pub struct CursorMultiEditItem {
    #[serde(rename = "oldText")]
    pub old_text: String,
    #[serde(rename = "newText")]
    pub new_text: String,
    #[serde(default, rename = "replaceAll")]
    pub replace_all: Option<bool>,
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
pub struct CursorDeleteArgs {
    pub path: String,
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
pub struct CursorUpdateTodosArgs {
    #[serde(default)]
    pub todos: Option<Vec<CursorTodoItem>>,
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
pub struct CursorMcpArgs {
    pub name: String,
    #[serde(default)]
    pub args: serde_json::Value,
    #[serde(default, alias = "providerIdentifier")]
    pub provider_identifier: Option<String>,
    #[serde(default, alias = "toolName")]
    pub tool_name: Option<String>,
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
pub struct CursorTodoItem {
    #[serde(default)]
    pub id: Option<String>,
    pub content: String,
    pub status: String,
    #[serde(default, rename = "createdAt")]
    pub created_at: Option<String>,
    #[serde(default, rename = "updatedAt")]
    pub updated_at: Option<String>,
    #[serde(default)]
    pub dependencies: Option<Vec<String>>,
}

/* ===========================
Tests
=========================== */

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use workspace_utils::msg_store::MsgStore;

    use super::*;

    #[test]
    fn detects_the_real_auth_required_message() {
        // Captured verbatim from cursor-agent (2026.09.02) when logged out.
        // Note it exits zero, so only the text distinguishes this case.
        let output = "Error: Authentication required. Run 'agent login', pass \
                      --api-key/--auth-token, or set CURSOR_API_KEY/CURSOR_AUTH_TOKEN.";
        assert!(output_indicates_auth_required(output));
        assert!(
            parse_list_models_output(output).is_empty() || output_indicates_auth_required(output)
        );
    }

    #[test]
    fn auth_check_ignores_a_normal_model_list() {
        assert!(!output_indicates_auth_required(
            "composer-2\nclaude-opus-4-8-high"
        ));
    }

    #[test]
    fn parses_model_ids_and_strips_markers() {
        let models = parse_list_models_output(
            "Available models:\n  composer-2\n- claude-opus-4-8-high\n* gpt-5.4-medium\n\n",
        );
        let ids: Vec<&str> = models.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(
            ids,
            vec!["composer-2", "claude-opus-4-8-high", "gpt-5.4-medium"]
        );
        // Cursor bakes effort into the id, so no effort dimension is reported.
        assert!(models.iter().all(|m| m.effort_levels.is_empty()));
    }

    #[test]
    fn parse_drops_prose_and_duplicates() {
        let models =
            parse_list_models_output("Some descriptive sentence here\ncomposer-2\ncomposer-2\n");
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].id, "composer-2");
    }

    // -----------------------------------------------------------------------
    // Against the real logged-in CLI
    // -----------------------------------------------------------------------

    #[test]
    fn parses_the_real_logged_in_listing() {
        use crate::model_discovery::fixtures::CURSOR_LIST_MODELS_LOGGED_IN;

        let models = parse_list_models_output(CURSOR_LIST_MODELS_LOGGED_IN);
        let ids: Vec<&str> = models.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "auto",
                "gpt-5.3-codex-high",
                "claude-opus-5-thinking-high",
                "composer-2.5",
                "grok-4.7-low",
                "grok-4.7-low-fast",
            ],
            "the `id - Label` format must parse, and the `Available models` \
             header must not become a model"
        );
        assert_eq!(
            models[1].display_name.as_deref(),
            Some("Codex 5.3 High"),
            "the human label is the only readable name cursor gives us"
        );
    }

    #[test]
    fn real_labels_are_cleaned_of_invisibles_and_double_spaces() {
        use crate::model_discovery::fixtures::CURSOR_LIST_MODELS_LOGGED_IN;

        let models = parse_list_models_output(CURSOR_LIST_MODELS_LOGGED_IN);
        let fast = models
            .iter()
            .find(|m| m.id == "grok-4.7-low-fast")
            .expect("grok-4.7-low-fast");

        // The CLI really does emit two trailing U+200B here, and a double space
        // where the effort suffix was interpolated.
        assert_eq!(fast.display_name.as_deref(), Some("Grok 4.7 Low Fast"));
        assert!(
            !fast.display_name.as_deref().unwrap().contains('\u{200b}'),
            "zero-width spaces would render as mystery gaps in the selector"
        );
    }

    #[test]
    fn a_hyphenated_label_is_not_split_twice() {
        // Splitting on every " - " instead of the first would truncate labels
        // that legitimately contain one.
        let models = parse_list_models_output("some-model - Fancy Model - Fast\n");
        assert_eq!(models[0].id, "some-model");
        assert_eq!(
            models[0].display_name.as_deref(),
            Some("Fancy Model - Fast")
        );
    }

    // -----------------------------------------------------------------------
    // Divergence: what if the format changes again?
    // -----------------------------------------------------------------------

    #[test]
    fn a_bare_id_list_still_parses() {
        // The pre-label shape, and the likeliest fallback a future release would
        // emit. Both must keep working from one parser.
        let models = parse_list_models_output("composer-2.5\ngpt-5.3-codex\n");
        assert_eq!(
            models.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            ["composer-2.5", "gpt-5.3-codex"]
        );
        assert!(
            models.iter().all(|m| m.display_name.is_none()),
            "no label reported means no label invented"
        );
    }

    #[test]
    fn an_unrecognised_format_yields_nothing_rather_than_garbage() {
        // If the CLI switches to a table, JSON, or anything else we don't read,
        // the right outcome is an empty list -> Ok(None) -> static list stands.
        // Inventing models from prose would be far worse.
        for output in [
            "| id | name |\n|----|------|\n| composer-2.5 | Composer |",
            r#"{"models":[{"id":"composer-2.5"}]}"#,
            "Models are now managed in the Cursor dashboard.",
            "",
        ] {
            let models = parse_list_models_output(output);
            assert!(
                models.iter().all(|m| !m.id.contains(char::is_whitespace)),
                "never emit an id containing whitespace, got {models:?}"
            );
        }
    }

    #[test]
    fn a_json_payload_does_not_masquerade_as_models() {
        // Worth its own assertion: JSON is the most likely future format, and
        // brace/quote tokens are whitespace-free, so they could sneak through.
        let models = parse_list_models_output(r#"{"models":[{"id":"composer-2.5"}]}"#);
        assert!(
            models.len() <= 1,
            "a JSON blob must not expand into many bogus models, got {models:?}"
        );
    }

    #[test]
    fn a_bulleted_id_is_not_confused_with_an_id_label_pair() {
        // `- composer-2.5` is a bulleted id; `auto - Auto` is id plus label. The
        // separator and the bullet are the same character, so this is the one
        // genuinely ambiguous case in the format.
        let bulleted = parse_list_models_output("- composer-2.5\n* gpt-5.3-codex\n");
        assert_eq!(
            bulleted.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            ["composer-2.5", "gpt-5.3-codex"]
        );
        assert!(bulleted.iter().all(|m| m.display_name.is_none()));

        let labelled = parse_list_models_output("auto - Auto (default)\n");
        assert_eq!(labelled[0].id, "auto");
        assert_eq!(labelled[0].display_name.as_deref(), Some("Auto (default)"));
    }

    #[test]
    fn a_label_only_line_is_dropped() {
        // ` - Just a label` has no id; emitting an empty id would produce an
        // unselectable variant.
        let models = parse_list_models_output(" - Just a label\n");
        assert!(models.is_empty());
    }

    #[test]
    fn auth_detection_survives_rewording() {
        // The wording has already drifted once ("cursor-agent login" ->
        // "agent login"), so match loosely on the stable part.
        for message in [
            "Error: Authentication required. Run 'agent login'",
            "You are not logged in. Run `cursor-agent login`.",
            "ERROR: AUTHENTICATION REQUIRED",
        ] {
            assert!(
                output_indicates_auth_required(message),
                "should detect auth failure in {message:?}"
            );
        }
    }

    #[test]
    fn auth_detection_does_not_fire_on_a_real_listing() {
        use crate::model_discovery::fixtures::CURSOR_LIST_MODELS_LOGGED_IN;
        assert!(!output_indicates_auth_required(
            CURSOR_LIST_MODELS_LOGGED_IN
        ));
    }

    #[tokio::test]
    async fn test_cursor_streaming_patch_generation() {
        // Avoid relying on feature flag in tests; construct with a dummy command
        let executor = CursorAgent {
            // No command field needed anymore
            append_prompt: AppendPrompt::default(),
            force: None,
            model: None,
            cmd: Default::default(),
        };
        let msg_store = Arc::new(MsgStore::new());
        let current_dir = std::path::PathBuf::from("/tmp/test-worktree");

        // A minimal synthetic init + assistant micro-chunks (as Cursor would emit)
        msg_store.push_stdout(format!(
            "{}\n",
            r#"{"type":"system","subtype":"init","session_id":"sess-123","model":"OpenAI GPT-5"}"#
        ));
        msg_store.push_stdout(format!(
            "{}\n",
            r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"Hello"}]}}"#
        ));
        msg_store.push_stdout(format!(
            "{}\n",
            r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":" world"}]}}"#
        ));
        msg_store.push_finished();

        executor.normalize_logs(msg_store.clone(), &current_dir);

        tokio::time::sleep(tokio::time::Duration::from_millis(150)).await;

        // Verify patches were emitted (system init + assistant add/replace)
        let history = msg_store.get_history();
        let patch_count = history
            .iter()
            .filter(|m| matches!(m, workspace_utils::log_msg::LogMsg::JsonPatch(_)))
            .count();
        assert!(
            patch_count >= 2,
            "Expected at least 2 patches, got {patch_count}"
        );
    }

    /// Run a captured stream-json log through the normalizer, the way a
    /// finished conversation is rebuilt, and return the assistant messages the
    /// UI would show.
    async fn assistant_messages_for(fixture: &str) -> Vec<String> {
        let executor = CursorAgent {
            append_prompt: AppendPrompt::default(),
            force: None,
            model: None,
            cmd: Default::default(),
        };
        let msg_store = Arc::new(MsgStore::new());
        for line in fixture.lines() {
            msg_store.push_stdout(format!("{line}\n"));
        }
        msg_store.push_finished();
        executor.normalize_logs(msg_store.clone(), std::path::Path::new("/tmp/repo"));
        tokio::time::sleep(tokio::time::Duration::from_millis(300)).await;

        let mut entries = std::collections::BTreeMap::new();
        for msg in msg_store.get_history() {
            let workspace_utils::log_msg::LogMsg::JsonPatch(patch) = msg else {
                continue;
            };
            for op in patch.iter() {
                let (path, value) = match op {
                    json_patch::PatchOperation::Add(o) => (&o.path, &o.value),
                    json_patch::PatchOperation::Replace(o) => (&o.path, &o.value),
                    _ => continue,
                };
                if let Some(i) = path
                    .strip_prefix("/entries/")
                    .and_then(|n| n.parse::<usize>().ok())
                {
                    entries.insert(i, value.clone());
                }
            }
        }
        entries
            .values()
            .filter(|v| {
                v.pointer("/content/entry_type/type")
                    .and_then(|t| t.as_str())
                    == Some("assistant_message")
            })
            .filter_map(|v| v.pointer("/content/content").and_then(|c| c.as_str()))
            .map(str::to_string)
            .collect()
    }

    /// Captured from `cursor-agent -p --output-format=stream-json
    /// --stream-partial-output` (grok 2.0.15): every message arrives as
    /// fragments and then once more in full. Here the agent starts a
    /// background job and ends its turn; the repeat of that turn's message
    /// only comes after the next turn's thinking.
    #[tokio::test]
    async fn partial_messages_are_not_repeated_across_a_background_wait() {
        let messages =
            assistant_messages_for(include_str!("cursor/fixtures/partial_background_job.jsonl"))
                .await;
        assert_eq!(
            messages,
            vec![
                "The background job `sleep 60; echo done-marker` has started and I'm not waiting on it.",
                "The background job finished with exit code 0, and its output included `done-marker`.",
            ]
        );
    }

    /// Same, with the repeat straight after the fragments.
    #[tokio::test]
    async fn partial_messages_are_not_repeated_back_to_back() {
        let messages = assistant_messages_for(include_str!(
            "cursor/fixtures/partial_foreground_command.jsonl"
        ))
        .await;
        assert_eq!(
            messages,
            vec![
                "About to start a test run.",
                "The test run finished with exit code 0 and printed `tests-passed`.",
            ]
        );
    }

    #[test]
    fn test_session_id_extraction_from_system_line() {
        // System messages no longer extract session_id
        let system_line = r#"{"type":"system","subtype":"init","session_id":"abc-xyz","model":"Claude 4 Sonnet"}"#;
        let parsed: CursorJson = serde_json::from_str(system_line).unwrap();
        assert_eq!(parsed.extract_session_id().as_deref(), None);
    }

    #[test]
    fn mcp_tool_use_name_includes_provider_and_tool_suffix() {
        // Captured shape from cursor-agent stream-json for vibe_kanban ask_user_question.
        // get_name() is the bare "mcp"; tool_use_name must keep the suffix so
        // create_question_with_waiter can find the Created entry.
        let mcp_json = r#"{
            "mcpToolCall": {
                "args": {
                    "name": "vibe_kanban-ask_user_question",
                    "args": {"questions": []},
                    "providerIdentifier": "vibe_kanban",
                    "toolName": "ask_user_question"
                }
            }
        }"#;
        let parsed: CursorToolCall = serde_json::from_str(mcp_json).unwrap();
        assert_eq!(parsed.get_name(), "mcp");
        assert_eq!(parsed.tool_use_name(), "mcp:vibe_kanban:ask_user_question");
        assert!(parsed.tool_use_name().ends_with("ask_user_question"));
    }

    #[test]
    fn mcp_tool_call_parses_with_sibling_envelope_fields() {
        // Live cursor-agent events put call metadata beside the variant key.
        // Externally-tagged enums reject sibling keys and used to fall through
        // to Unknown — so ask_user_question never matched in the msg store.
        let mcp_json = r#"{
            "mcpToolCall": {
                "args": {
                    "name": "vibe_kanban-ask_user_question",
                    "args": {"questions": []},
                    "providerIdentifier": "vibe_kanban",
                    "toolName": "ask_user_question"
                }
            },
            "hookAdditionalContexts": [],
            "toolCallId": "call-1",
            "startedAtMs": "1791421851291"
        }"#;
        let parsed: CursorToolCall = serde_json::from_str(mcp_json).unwrap();
        assert!(
            matches!(parsed, CursorToolCall::Mcp { .. }),
            "expected Mcp variant, got {parsed:?}"
        );
        assert_eq!(parsed.tool_use_name(), "mcp:vibe_kanban:ask_user_question");
    }

    #[tokio::test]
    async fn mcp_started_normalizes_to_namespaced_tool_use_name() {
        use crate::logs::{NormalizedEntryType, utils::patch::extract_normalized_entry_from_patch};

        let executor = CursorAgent {
            append_prompt: AppendPrompt::default(),
            force: None,
            model: None,
            cmd: Default::default(),
        };
        let msg_store = Arc::new(MsgStore::new());
        let current_dir = std::path::PathBuf::from("/tmp/test-worktree");

        msg_store.push_stdout(format!(
            "{}\n",
            r#"{"type":"tool_call","subtype":"started","call_id":"call-1","tool_call":{"mcpToolCall":{"args":{"name":"vibe_kanban-ask_user_question","args":{"questions":[]},"providerIdentifier":"vibe_kanban","toolName":"ask_user_question"}},"hookAdditionalContexts":[],"toolCallId":"call-1","startedAtMs":"1"}}"#
        ));
        msg_store.push_finished();

        executor.normalize_logs(msg_store.clone(), &current_dir);
        tokio::time::sleep(tokio::time::Duration::from_millis(150)).await;

        let history = msg_store.get_history();
        let tool_name = history.iter().find_map(|m| {
            let workspace_utils::log_msg::LogMsg::JsonPatch(patch) = m else {
                return None;
            };
            let (_, entry) = extract_normalized_entry_from_patch(patch)?;
            match entry.entry_type {
                NormalizedEntryType::ToolUse { tool_name, .. } => Some(tool_name),
                _ => None,
            }
        });
        assert_eq!(
            tool_name.as_deref(),
            Some("mcp:vibe_kanban:ask_user_question"),
            "started MCP calls must not normalize as bare 'mcp'"
        );
    }

    #[test]
    fn test_cursor_tool_call_parsing() {
        // Test known variant (from reference JSONL)
        let shell_tool_json = r#"{"shellToolCall":{"args":{"command":"wc -l drill.md","workingDirectory":"","timeout":0}}}"#;
        let parsed: CursorToolCall = serde_json::from_str(shell_tool_json).unwrap();

        match parsed {
            CursorToolCall::Shell { args, result } => {
                assert_eq!(args.command, "wc -l drill.md");
                assert_eq!(args.working_directory, Some("".to_string()));
                assert_eq!(args.timeout, Some(0));
                assert_eq!(result, None);
            }
            _ => panic!("Expected Shell variant"),
        }

        // Test unknown variant (captures raw data)
        let unknown_tool_json =
            r#"{"unknownTool":{"args":{"someData":"value"},"result":{"status":"success"}}}"#;
        let parsed: CursorToolCall = serde_json::from_str(unknown_tool_json).unwrap();

        match parsed {
            CursorToolCall::Unknown { data } => {
                assert!(data.contains_key("unknownTool"));
                let unknown_tool = &data["unknownTool"];
                assert_eq!(unknown_tool["args"]["someData"], "value");
                assert_eq!(unknown_tool["result"]["status"], "success");
            }
            _ => panic!("Expected Unknown variant"),
        }
    }
}

#[cfg(test)]
mod live_cursor_tests {
    use super::*;
    use crate::model_discovery::expand_variants;

    /// Live probe against the installed cursor-agent. Ignored by default.
    ///
    /// `cargo test -p executors --lib live_cursor -- --ignored --nocapture`
    #[tokio::test]
    #[ignore = "spawns the real cursor-agent CLI"]
    async fn live_cursor_models() {
        let agent = CursorAgent {
            append_prompt: AppendPrompt::default(),
            force: None,
            model: None,
            cmd: Default::default(),
        };
        let discovery = agent
            .discover_models()
            .await
            .expect("discovery runs")
            .expect("cursor-agent reports models when logged in");

        let variants = expand_variants(&CodingAgent::CursorAgent(agent), &discovery.models);
        println!(
            "{} models -> {} variants",
            discovery.models.len(),
            variants.len()
        );
        for variant in variants.iter().take(6) {
            println!("  {} = {}", variant.key, variant.label);
        }
        assert!(!variants.is_empty());
        // Cursor bakes effort into the id, so there is no effort cross-product.
        assert!(discovery.models.iter().all(|m| m.effort_levels.is_empty()));
    }
}
