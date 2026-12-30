// SDK submodules
pub mod client;
pub mod protocol;
pub mod slash_commands;
pub mod types;

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
    time::Duration,
};

use async_trait::async_trait;
use command_group::AsyncCommandGroup;
use futures::StreamExt;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::Command,
};
use tokio_util::sync::CancellationToken;
use ts_rs::TS;
use workspace_utils::{
    approvals::{ApprovalStatus, QuestionOption, QuestionSpec},
    diff::create_unified_diff,
    log_msg::LogMsg,
    msg_store::MsgStore,
    path::make_path_relative,
};

use self::{
    client::{
        AUTO_APPROVE_CALLBACK_ID, ClaudeAgentClient, QUESTION_CALLBACK_ID,
        STOP_GIT_CHECK_CALLBACK_ID,
    },
    protocol::ProtocolPeer,
    types::{
        CLIMessage, ControlRequestType, ControlResponseType, PermissionMode, SDKControlRequest,
        SDKControlRequestType,
    },
};
use crate::{
    approvals::ExecutorApprovalService,
    command::{CmdOverrides, CommandBuildError, CommandBuilder, CommandParts, apply_overrides},
    env::ExecutionEnv,
    executors::{
        AvailabilityInfo, CodingAgent, DiscoveredModel, ExecutorError, ModelDiscovery,
        SpawnedChild, StandardCodingAgentExecutor, codex::client::LogWriter,
        utils::reorder_slash_commands,
    },
    logs::{
        ActionType, FileChange, NormalizedEntry, NormalizedEntryError, NormalizedEntryType,
        TodoItem, ToolStatus,
        stderr_processor::stderr_log_processor,
        utils::{
            EntryIndexProvider,
            patch::{self, ConversationPatch},
        },
    },
    stdout_dup::create_stdout_pipe_writer,
};

pub(crate) fn base_command(claude_code_router: bool) -> &'static str {
    if claude_code_router {
        "npx -y @musistudio/claude-code-router@1.0.66 code"
    } else {
        "npx -y @anthropic-ai/claude-code@2.1.311"
    }
}

use derivative::Derivative;

#[derive(Derivative, Clone, Serialize, Deserialize, TS, JsonSchema)]
#[derivative(Debug, PartialEq)]
pub struct ClaudeCode {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claude_code_router: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approvals: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dangerously_skip_permissions: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disable_api_key: Option<bool>,
    #[serde(flatten)]
    pub cmd: CmdOverrides,

    #[serde(skip)]
    #[ts(skip)]
    #[derivative(Debug = "ignore", PartialEq = "ignore")]
    approvals_service: Option<Arc<dyn ExecutorApprovalService>>,
}

/// Effort levels assumed when the model list comes from the REST API, which
/// reports no effort dimension. The control-channel catalog reports real
/// per-model levels and takes precedence; this is fallback-only.
const CLAUDE_EFFORT_LEVELS: [&str; 3] = ["low", "medium", "high"];

/// Placeholder ids the CLI emits for models that exist server-side but are gated
/// behind a newer CLI than the one we pin. They cannot be selected, so they are
/// dropped from discovery — but logged, since they signal the pin is behind.
const UPDATE_REQUIRED_PREFIX: &str = "cc-update-required";

/// One entry of the `list_models` control response.
///
/// Mirrors the CLI's selectable-model catalog: richer than the REST API, because
/// it is filtered by the session's provider, settings cascade, and enforcement
/// policy, and it carries per-model effort support.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CatalogModel {
    /// String to pass to `--model`; an alias (`opus`, `sonnet`) or a full id.
    value: String,
    /// Concrete model the alias resolves to. Only used to spot gated entries.
    #[serde(default)]
    resolved_model: Option<String>,
    #[serde(default)]
    display_name: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    supported_effort_levels: Vec<String>,
    /// Set when the entry is listed but not selectable — in practice, a model
    /// gated behind a newer CLI than the one we pin.
    #[serde(default)]
    disabled: bool,
}

/// The catalog, parsed one entry at a time.
///
/// `models` is deliberately `Vec<Value>` rather than `Vec<CatalogModel>`: with a
/// strongly-typed vec, a single entry in a shape we don't recognise — a renamed
/// `value`, a numeric id, a future variant — fails the whole deserialisation and
/// we lose *every* model rather than one. Per-entry parsing degrades to "that
/// one is skipped and logged" instead.
#[derive(Debug, Deserialize)]
struct ModelCatalog {
    #[serde(default)]
    models: Vec<serde_json::Value>,
}

impl ModelCatalog {
    /// Entries we could understand, plus a count of those we couldn't.
    fn parse_entries(self) -> (Vec<CatalogModel>, usize) {
        let mut parsed = Vec::with_capacity(self.models.len());
        let mut rejected = 0usize;
        for entry in self.models {
            match serde_json::from_value::<CatalogModel>(entry) {
                Ok(model) => parsed.push(model),
                Err(e) => {
                    rejected += 1;
                    tracing::debug!("Skipping unparseable Claude Code catalog entry: {e}");
                }
            }
        }
        (parsed, rejected)
    }
}

/// The CLI names its recommended entry `default`; surface it as the default.
const CATALOG_DEFAULT_VALUE: &str = "default";

/// Effort levels the CLI's own `CLAUDE_CODE_EFFORT_LEVEL` validator accepts
/// (`TP` in the bundled binary). Levels outside this set are dropped: the
/// catalog and the env-var validator are separate code paths in the CLI, and
/// passing a level the validator rejects would silently run at the default
/// effort while LR's UI claimed otherwise.
const CLAUDE_KNOWN_EFFORT_LEVELS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

fn catalog_to_discovered(catalog: ModelCatalog) -> Vec<DiscoveredModel> {
    let (entries, rejected) = catalog.parse_entries();
    if rejected > 0 {
        tracing::warn!(
            "Ignored {rejected} Claude Code catalog entry/entries in an unrecognised shape; \
             the CLI's response format may have changed"
        );
    }

    let mut gated = Vec::new();
    let mut unknown_efforts: Vec<String> = Vec::new();
    let models = entries
        .into_iter()
        .filter(|model| {
            // `disabled` is the explicit signal; the id prefix is belt-and-braces
            // in case an older or newer CLI omits the flag.
            let gated_entry = model.disabled
                || model.value.starts_with(UPDATE_REQUIRED_PREFIX)
                || model
                    .resolved_model
                    .as_deref()
                    .is_some_and(|resolved| resolved.starts_with(UPDATE_REQUIRED_PREFIX));
            if gated_entry {
                gated.push(
                    model
                        .display_name
                        .clone()
                        .unwrap_or_else(|| model.value.clone()),
                );
            }
            !gated_entry
        })
        .map(|model| {
            let (known, unknown): (Vec<String>, Vec<String>) = model
                .supported_effort_levels
                .into_iter()
                .partition(|level| {
                    CLAUDE_KNOWN_EFFORT_LEVELS.contains(&level.to_ascii_lowercase().as_str())
                });
            unknown_efforts.extend(unknown);

            DiscoveredModel {
                id: model.value.clone(),
                display_name: model.display_name,
                description: model.description,
                default_effort: known
                    .iter()
                    .find(|level| *level == "medium")
                    .or_else(|| known.first())
                    .cloned(),
                effort_levels: known,
                is_default: model.value == CATALOG_DEFAULT_VALUE,
            }
        })
        .collect();

    if !unknown_efforts.is_empty() {
        unknown_efforts.sort();
        unknown_efforts.dedup();
        tracing::warn!(
            "Claude Code reported effort level(s) this LR doesn't know: {}. \
             They were dropped; upgrade LR to select them.",
            unknown_efforts.join(", ")
        );
    }

    if !gated.is_empty() {
        tracing::info!(
            "Claude Code reports {} model(s) requiring a newer CLI than the pinned one: {}",
            gated.len(),
            gated.join(", ")
        );
    }
    models
}

/// Minimal view of `GET https://api.anthropic.com/v1/models`.
#[derive(Debug, Deserialize)]
struct AnthropicModelsResponse {
    #[serde(default)]
    data: Vec<AnthropicModel>,
}

#[derive(Debug, Deserialize)]
struct AnthropicModel {
    id: String,
    #[serde(default)]
    display_name: Option<String>,
}

/// How long to wait for the CLI to answer `list_models`.
///
/// Deliberately smaller than the outer per-agent discovery budget: a hang here
/// must still leave time for the REST fallback instead of blowing the whole slot.
/// A warm CLI answers in well under a second; the headroom is for a cold `npx`.
const CATALOG_PROBE_TIMEOUT: Duration = Duration::from_secs(30);

/// How much of the probe's stderr to echo into the log when it fails to answer.
/// Enough for a stack trace or an auth message, bounded so a chatty CLI can't
/// flood the log.
const PROBE_STDERR_LOG_LIMIT: usize = 2000;

/// Report why a catalog probe came back empty.
///
/// Without this the probe fails silently into the REST/static fallback, which is
/// correct behaviour but undebuggable: the CLI's explanation goes to stderr and
/// nothing reads it. Best-effort — the child is already being killed, so a short
/// timeout keeps a wedged pipe from stalling discovery.
async fn log_probe_stderr(stderr: Option<tokio::process::ChildStderr>, what_happened: &str) {
    let Some(mut stderr) = stderr else {
        tracing::debug!("{}", probe_failure_message(None, what_happened));
        return;
    };
    let mut buffer = Vec::new();
    let drained = tokio::time::timeout(
        Duration::from_secs(2),
        tokio::io::AsyncReadExt::read_to_end(&mut stderr, &mut buffer),
    )
    .await;
    let captured = drained.is_ok().then_some(buffer);
    tracing::debug!(
        "{}",
        probe_failure_message(captured.as_deref(), what_happened)
    );
}

/// Render the log line for a failed probe. Split out from the IO so the message
/// shape — the part someone debugging actually reads — is unit-testable.
fn probe_failure_message(stderr: Option<&[u8]>, what_happened: &str) -> String {
    let Some(stderr) = stderr else {
        return format!("Claude Code {what_happened}; stderr could not be drained");
    };
    let text = String::from_utf8_lossy(stderr);
    let text = text.trim();
    if text.is_empty() {
        return format!("Claude Code {what_happened}; stderr was empty");
    }
    let truncated: String = text.chars().take(PROBE_STDERR_LOG_LIMIT).collect();
    let ellipsis = if truncated.chars().count() < text.chars().count() {
        " […]"
    } else {
        ""
    };
    format!("Claude Code {what_happened}; stderr: {truncated}{ellipsis}")
}

/// Ask the CLI for its selectable model catalog over the stream-json control
/// channel.
///
/// This is the only listing path that works for OAuth subscribers: the REST
/// `/v1/models` endpoint requires an API key, whereas the CLI answers using
/// whatever credentials it already has. `Ok(None)` means "asked, got no usable
/// answer" — the caller then tries the REST path and ultimately the static list.
async fn fetch_cli_model_catalog(
    parts: CommandParts,
    env: Option<&HashMap<String, String>>,
) -> Result<Option<Vec<DiscoveredModel>>, ExecutorError> {
    let (program_path, args) = parts.into_resolved().await?;
    let mut command = Command::new(program_path);
    command
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("NPM_CONFIG_LOGLEVEL", "error")
        .env("NODE_NO_WARNINGS", "1")
        .env("NO_COLOR", "1")
        .args(&args);
    for (key, value) in env.into_iter().flatten() {
        command.env(key, value);
    }

    let mut child = command.spawn().map_err(ExecutorError::Io)?;
    let request = SDKControlRequest::new(SDKControlRequestType::ListModels {});
    let request_id = request.request_id.clone();
    let mut line = serde_json::to_string(&request)
        .map_err(|e| ExecutorError::Io(std::io::Error::other(e.to_string())))?;
    line.push('\n');

    let Some(stdout) = child.stdout.take() else {
        return Ok(None);
    };
    let stderr = child.stderr.take();

    // Kept bound for the rest of the function rather than dropped after writing:
    // closing stdin makes the CLI treat the (empty) prompt stream as finished and
    // exit before it answers.
    let mut stdin = child.stdin.take();
    if let Some(stdin) = stdin.as_mut() {
        // A write failure here means the child is already gone — a CLI that rejected
        // its arguments and exited, typically. That is a fall-through, not an error:
        // reporting `Err(BrokenPipe)` would bury the CLI's actual complaint, which is
        // sitting on stderr.
        if let Err(e) = async {
            stdin.write_all(line.as_bytes()).await?;
            stdin.flush().await
        }
        .await
        {
            log_probe_stderr(
                stderr,
                &format!("exited before accepting the request ({e})"),
            )
            .await;
            return Ok(None);
        }
    }

    let read = async {
        let mut reader = BufReader::new(stdout).lines();
        while let Some(line) = reader.next_line().await? {
            let Ok(CLIMessage::ControlResponse { response }) =
                serde_json::from_str::<CLIMessage>(&line)
            else {
                continue;
            };
            match response {
                ControlResponseType::Success {
                    request_id: id,
                    response,
                } if id == request_id => return Ok(response),
                ControlResponseType::Error {
                    request_id: id,
                    error,
                } if id == request_id => {
                    // Most likely an older CLI that doesn't know `list_models`.
                    tracing::debug!(
                        "Claude Code rejected list_models: {}",
                        error.unwrap_or_else(|| "unknown error".to_string())
                    );
                    return Ok(None);
                }
                _ => continue,
            }
        }
        Ok(None)
    };

    let outcome = tokio::time::timeout(CATALOG_PROBE_TIMEOUT, read).await;
    drop(stdin);
    let _ = child.start_kill();

    let payload = match outcome {
        Ok(Ok(Some(payload))) => payload,
        Ok(Ok(None)) => {
            // Stdout ended without an answer. Whatever went wrong — not logged in,
            // a CLI too old to know `list_models`, a bad `base_command_override` —
            // the CLI said so on stderr, and this is the only place it surfaces.
            log_probe_stderr(stderr, "ended without answering list_models").await;
            return Ok(None);
        }
        Ok(Err(e)) => return Err(ExecutorError::Io(e)),
        Err(_) => {
            log_probe_stderr(
                stderr,
                "did not answer list_models before the probe timeout",
            )
            .await;
            return Ok(None);
        }
    };

    let catalog: ModelCatalog = serde_json::from_value(payload)
        .map_err(|e| ExecutorError::Io(std::io::Error::other(e.to_string())))?;
    let models = catalog_to_discovered(catalog);
    Ok((!models.is_empty()).then_some(models))
}

async fn fetch_anthropic_models(api_key: &str) -> Result<Vec<DiscoveredModel>, ExecutorError> {
    let response = reqwest::Client::new()
        .get("https://api.anthropic.com/v1/models?limit=100")
        .header("x-api-key", api_key)
        .header("anthropic-version", "2023-06-01")
        .send()
        .await
        .map_err(|e| ExecutorError::Io(std::io::Error::other(e.to_string())))?;

    if !response.status().is_success() {
        return Err(ExecutorError::Io(std::io::Error::other(format!(
            "Anthropic models API returned HTTP {}",
            response.status()
        ))));
    }

    let parsed: AnthropicModelsResponse = response
        .json()
        .await
        .map_err(|e| ExecutorError::Io(std::io::Error::other(e.to_string())))?;

    Ok(parsed
        .data
        .into_iter()
        .map(|model| DiscoveredModel {
            id: model.id,
            display_name: model.display_name,
            description: None,
            effort_levels: CLAUDE_EFFORT_LEVELS.map(String::from).to_vec(),
            default_effort: Some("medium".to_string()),
            is_default: false,
        })
        .collect())
}

impl ClaudeCode {
    /// Look for an API key in the profile's env overrides first, then the
    /// process environment, matching how the spawned CLI would resolve it.
    fn resolve_anthropic_api_key(&self) -> Option<String> {
        if self.disable_api_key.unwrap_or(false) {
            return None;
        }
        self.cmd
            .env
            .as_ref()
            .and_then(|env| env.get("ANTHROPIC_API_KEY"))
            .cloned()
            .or_else(|| std::env::var("ANTHROPIC_API_KEY").ok())
            .filter(|key| !key.trim().is_empty())
    }

    /// Minimal command for the `list_models` probe.
    ///
    /// Deliberately *not* `build_command_builder`: the session flags (permission
    /// tool, plan mode, `--model`) are irrelevant to a catalog query and some of
    /// them would make the CLI wait on a prompt. `--no-session-persistence` keeps
    /// the probe from leaving a transcript behind on every startup. User overrides
    /// still apply so a custom `base_command_override` is probed, not the default.
    fn catalog_probe_command(&self) -> Result<CommandParts, CommandBuildError> {
        apply_overrides(
            CommandBuilder::new(base_command(self.claude_code_router.unwrap_or(false))).params([
                "-p",
                "--input-format=stream-json",
                "--output-format=stream-json",
                "--verbose",
                "--no-session-persistence",
            ]),
            &self.cmd,
        )?
        .build_initial()
    }

    async fn build_command_builder(&self) -> Result<CommandBuilder, CommandBuildError> {
        // If base_command_override is provided and claude_code_router is also set, log a warning
        if self.cmd.base_command_override.is_some() && self.claude_code_router.is_some() {
            tracing::warn!(
                "base_command_override is set, this will override the claude_code_router setting"
            );
        }

        let mut builder =
            CommandBuilder::new(base_command(self.claude_code_router.unwrap_or(false)))
                .params(["-p"]);

        let plan = self.plan.unwrap_or(false);
        let approvals = self.approvals.unwrap_or(false);
        if plan && approvals {
            tracing::warn!("Both plan and approvals are enabled. Plan will take precedence.");
        }
        if plan || approvals {
            // Enable bypass at startup, otherwise we cannot change to it after exiting plan mode
            builder = builder.extend_params([format!(
                "--permission-mode={}",
                PermissionMode::BypassPermissions
            )]);
        }
        // The stdio permission channel is what lets us intercept AskUserQuestion.
        // It is required in every mode, not just plan/approvals: without it the CLI
        // runs the question tool headlessly and immediately resolves it with
        // "The user did not answer the questions." It coexists with
        // --dangerously-skip-permissions, which still routes hooked tools here.
        builder = builder.extend_params(["--permission-prompt-tool=stdio"]);
        if self.dangerously_skip_permissions.unwrap_or(false) {
            builder = builder.extend_params(["--dangerously-skip-permissions"]);
        }
        if let Some(model) = &self.model {
            builder = builder.extend_params(["--model", model]);
        }
        builder = builder.extend_params([
            "--verbose",
            "--output-format=stream-json",
            "--input-format=stream-json",
            "--include-partial-messages",
            "--replay-user-messages",
        ]);

        apply_overrides(builder, &self.cmd)
    }

    pub fn permission_mode(&self) -> PermissionMode {
        if self.plan.unwrap_or(false) {
            PermissionMode::Plan
        } else if self.approvals.unwrap_or(false) {
            PermissionMode::Default
        } else {
            PermissionMode::BypassPermissions
        }
    }

    pub fn get_hooks(&self, commit_reminder: bool) -> Option<serde_json::Value> {
        let mut hooks = serde_json::Map::new();

        if commit_reminder {
            hooks.insert(
                "Stop".to_string(),
                serde_json::json!([{
                    "hookCallbackIds": [STOP_GIT_CHECK_CALLBACK_ID]
                }]),
            );
        }

        // Add PreToolUse hooks based on plan/approvals settings.
        //
        // AskUserQuestion is always hooked, in every mode. Forwarding it to
        // can_use_tool is the only way to answer it: left to run headlessly the
        // CLI resolves it instantly with "The user did not answer the questions."
        if self.plan.unwrap_or(false) {
            hooks.insert(
                "PreToolUse".to_string(),
                serde_json::json!([
                    {
                        "matcher": "^(ExitPlanMode|AskUserQuestion)$",
                        "hookCallbackIds": ["tool_approval"],
                    },
                    {
                        "matcher": "^(?!(ExitPlanMode|AskUserQuestion)$).*",
                        "hookCallbackIds": [AUTO_APPROVE_CALLBACK_ID],
                    }
                ]),
            );
        } else if self.approvals.unwrap_or(false) {
            // AskUserQuestion is not in the exclusion list, so it is already hooked.
            hooks.insert(
                "PreToolUse".to_string(),
                serde_json::json!([
                    {
                        "matcher": "^(?!(Glob|Grep|NotebookRead|Read|Task|TodoWrite)$).*",
                        "hookCallbackIds": ["tool_approval"],
                    }
                ]),
            );
        } else {
            // Auto-approve mode: hook nothing except questions, so permission
            // behaviour for every other tool is unchanged.
            hooks.insert(
                "PreToolUse".to_string(),
                serde_json::json!([
                    {
                        "matcher": "^AskUserQuestion$",
                        "hookCallbackIds": [QUESTION_CALLBACK_ID],
                    }
                ]),
            );
        }

        Some(serde_json::Value::Object(hooks))
    }
}

#[async_trait]
impl StandardCodingAgentExecutor for ClaudeCode {
    fn use_approvals(&mut self, approvals: Arc<dyn ExecutorApprovalService>) {
        self.approvals_service = Some(approvals);
    }

    fn delivers_system_prompt(&self) -> bool {
        true
    }

    async fn spawn(
        &self,
        current_dir: &Path,
        prompt: &str,
        env: &ExecutionEnv,
    ) -> Result<SpawnedChild, ExecutorError> {
        let command_builder = self.build_command_builder().await?;
        let command_parts = command_builder.build_initial()?;
        self.spawn_internal(current_dir, prompt, command_parts, env)
            .await
    }

    async fn spawn_follow_up(
        &self,
        current_dir: &Path,
        prompt: &str,
        session_id: &str,
        reset_to_message_id: Option<&str>,
        env: &ExecutionEnv,
    ) -> Result<SpawnedChild, ExecutorError> {
        let command_builder = self.build_command_builder().await?;

        let mut args = vec!["--resume".to_string(), session_id.to_string()];

        // --resume-session-at truncates Claude's conversation history to the specified
        // message and continues from there.
        if let Some(uuid) = reset_to_message_id {
            args.push("--resume-session-at".to_string());
            args.push(uuid.to_string());
        }

        let command_parts = command_builder.build_follow_up(&args)?;
        self.spawn_internal(current_dir, prompt, command_parts, env)
            .await
    }

    fn normalize_logs(&self, msg_store: Arc<MsgStore>, current_dir: &Path) {
        let entry_index_provider = EntryIndexProvider::start_from(&msg_store);

        // Stdout (Claude's JSON output) and stderr, in the order they arrived
        ClaudeLogProcessor::process_logs(
            msg_store,
            current_dir,
            entry_index_provider,
            HistoryStrategy::Default,
        );
    }

    // MCP configuration methods
    fn default_mcp_config_path(&self) -> Option<std::path::PathBuf> {
        dirs::home_dir().map(|home| home.join(".claude.json"))
    }

    fn get_availability_info(&self) -> AvailabilityInfo {
        let auth_file_path = dirs::home_dir().map(|home| home.join(".claude.json"));

        if let Some(path) = auth_file_path
            && let Some(timestamp) = std::fs::metadata(&path)
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|modified| modified.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64)
        {
            return AvailabilityInfo::LoginDetected {
                last_auth_timestamp: timestamp,
            };
        }
        AvailabilityInfo::NotFound
    }

    /// Claude Code has no `--list-models` subcommand, but its stream-json control
    /// channel answers a `list_models` request — the same channel LR already uses
    /// to drive a session. That is the preferred path: it works regardless of how
    /// the CLI is authenticated, and it returns the richer selectable catalog
    /// (display names, descriptions, per-model effort levels).
    ///
    /// The Anthropic REST API is the fallback for when the probe can't answer,
    /// and it needs an API key. If neither path works the bundled static list
    /// stays authoritative.
    async fn discover_models(&self) -> Result<Option<ModelDiscovery>, ExecutorError> {
        match fetch_cli_model_catalog(self.catalog_probe_command()?, self.cmd.env.as_ref()).await {
            Ok(Some(models)) => return Ok(Some(ModelDiscovery::new(models, true))),
            Ok(None) => {
                tracing::debug!("Claude Code returned no model catalog; trying the REST API");
            }
            Err(e) => {
                tracing::debug!(
                    "Claude Code model catalog probe failed ({e}); trying the REST API"
                );
            }
        }

        let Some(api_key) = self.resolve_anthropic_api_key() else {
            tracing::debug!(
                "No model catalog from the CLI and no ANTHROPIC_API_KEY; skipping Claude Code discovery"
            );
            return Ok(None);
        };

        let models = fetch_anthropic_models(&api_key).await?;
        if models.is_empty() {
            return Ok(None);
        }
        Ok(Some(ModelDiscovery::new(models, true)))
    }

    fn config_for_model(
        &self,
        model: &DiscoveredModel,
        effort: Option<&str>,
    ) -> Option<CodingAgent> {
        let mut cmd = self.cmd.clone();
        // Claude Code selects reasoning depth through an env var rather than a
        // flag; `--effort` doesn't exist on older pinned CLIs but this does.
        if let Some(effort) = effort {
            cmd.env
                .get_or_insert_with(Default::default)
                .insert("CLAUDE_CODE_EFFORT_LEVEL".to_string(), effort.to_string());
        }
        Some(CodingAgent::ClaudeCode(Self {
            model: Some(model.id.clone()),
            cmd,
            ..self.clone()
        }))
    }

    async fn available_slash_commands(
        &self,
        current_dir: &Path,
    ) -> Result<futures::stream::BoxStream<'static, json_patch::Patch>, ExecutorError> {
        let defaults = Self::hardcoded_slash_commands();
        let this = self.clone();
        let current_dir = current_dir.to_path_buf();

        let initial = patch::slash_commands(defaults.clone(), true, None);

        let discovery_stream = futures::stream::once(async move {
            match this.discover_available_slash_commands(&current_dir).await {
                Ok(commands) => {
                    let merged = reorder_slash_commands([commands, defaults].concat());
                    patch::slash_commands(merged, false, None)
                }
                Err(e) => {
                    tracing::warn!("Failed to discover Claude Code slash commands: {}", e);
                    patch::slash_commands(defaults, false, Some(e.to_string()))
                }
            }
        });

        Ok(Box::pin(
            futures::stream::once(async move { initial }).chain(discovery_stream),
        ))
    }
}

impl ClaudeCode {
    async fn spawn_internal(
        &self,
        current_dir: &Path,
        prompt: &str,
        command_parts: CommandParts,
        env: &ExecutionEnv,
    ) -> Result<SpawnedChild, ExecutorError> {
        let (program_path, args) = command_parts.into_resolved().await?;

        let mut command = Command::new(program_path);
        command
            .kill_on_drop(true)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .current_dir(current_dir)
            .env("NPM_CONFIG_LOGLEVEL", "error")
            .args(&args);
        // LR's MCP server, resolved from this process at spawn time rather than
        // read from ~/.claude.json, where a path written by an earlier build
        // outlives its checkout. The `=` form matters: the flag is variadic and
        // would otherwise swallow the following argument.
        command.arg(format!(
            "--mcp-config={}",
            crate::mcp_config::vibe_kanban_mcp_config_arg()
        ));
        // Every launch, follow-ups included: the system prompt is not part of
        // the resumed conversation.
        if let Some(system_prompt) = &env.system_prompt {
            command.arg("--append-system-prompt").arg(system_prompt);
        }

        env.clone()
            .with_profile(&self.cmd)
            .apply_to_command(&mut command);

        // Remove ANTHROPIC_API_KEY if disable_api_key is enabled
        if self.disable_api_key.unwrap_or(false) {
            command.env_remove("ANTHROPIC_API_KEY");
            tracing::info!("ANTHROPIC_API_KEY removed from environment");
        }

        let mut child = command.group_spawn()?;
        let child_stdout = child.inner().stdout.take().ok_or_else(|| {
            ExecutorError::Io(std::io::Error::other("Claude Code missing stdout"))
        })?;
        let child_stdin =
            child.inner().stdin.take().ok_or_else(|| {
                ExecutorError::Io(std::io::Error::other("Claude Code missing stdin"))
            })?;

        let new_stdout = create_stdout_pipe_writer(&mut child)?;
        let permission_mode = self.permission_mode();
        let hooks = self.get_hooks(env.commit_reminder);

        // Create cancellation token for graceful shutdown
        let cancel = CancellationToken::new();

        // Spawn task to handle the SDK client with control protocol
        let prompt_clone = prompt.to_string();
        let approvals_clone = self.approvals_service.clone();
        let repo_context = env.repo_context.clone();
        let commit_reminder_prompt = env.commit_reminder_prompt.clone();
        let cancel_for_task = cancel.clone();
        tokio::spawn(async move {
            let log_writer = LogWriter::new(new_stdout);
            let client = ClaudeAgentClient::new(
                log_writer.clone(),
                approvals_clone,
                repo_context,
                commit_reminder_prompt,
                cancel_for_task.clone(),
            );
            let protocol_peer =
                ProtocolPeer::spawn(child_stdin, child_stdout, client.clone(), cancel_for_task);

            // Initialize control protocol
            if let Err(e) = protocol_peer.initialize(hooks).await {
                tracing::error!("Failed to initialize control protocol: {e}");
                let _ = log_writer
                    .log_raw(&format!("Error: Failed to initialize - {e}"))
                    .await;
                return;
            }

            if let Err(e) = protocol_peer.set_permission_mode(permission_mode).await {
                tracing::warn!("Failed to set permission mode to {permission_mode}: {e}");
            }

            // Send user message
            if let Err(e) = protocol_peer.send_user_message(prompt_clone).await {
                tracing::error!("Failed to send prompt: {e}");
                let _ = log_writer
                    .log_raw(&format!("Error: Failed to send prompt - {e}"))
                    .await;
            }
        });

        Ok(SpawnedChild {
            child,
            exit_signal: None,
            cancel: Some(cancel),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HistoryStrategy {
    // Claude-code format
    Default,
    // Amp threads format which includes logs from previous executions
    AmpResume,
}

/// Default context window for models (used until we get actual value from result)
const DEFAULT_CLAUDE_CONTEXT_WINDOW: u32 = 200_000;

/// Handles log processing and interpretation for Claude executor
pub struct ClaudeLogProcessor {
    model_name: Option<String>,
    // Map tool_use_id -> structured info for follow-up ToolResult replacement
    tool_map: HashMap<String, ClaudeToolCallInfo>,
    // Strategy controlling how to handle history and user messages
    strategy: HistoryStrategy,
    streaming_messages: HashMap<String, StreamingMessageState>,
    streaming_message_id: Option<String>,
    last_assistant_message: Option<String>,
    // Main model name (excluding subagents). Only used internally for context window tracking.
    main_model_name: Option<String>,
    main_model_context_window: u32,
    context_tokens_used: u32,
}

impl ClaudeLogProcessor {
    #[cfg(test)]
    fn new() -> Self {
        Self::new_with_strategy(HistoryStrategy::Default)
    }

    fn new_with_strategy(strategy: HistoryStrategy) -> Self {
        Self {
            model_name: None,
            main_model_name: None,
            tool_map: HashMap::new(),
            strategy,
            streaming_messages: HashMap::new(),
            streaming_message_id: None,
            last_assistant_message: None,
            main_model_context_window: DEFAULT_CLAUDE_CONTEXT_WINDOW,
            context_tokens_used: 0,
        }
    }

    /// Process raw logs and convert them to normalized entries with patches
    pub fn process_logs(
        msg_store: Arc<MsgStore>,
        current_dir: &Path,
        entry_index_provider: EntryIndexProvider,
        strategy: HistoryStrategy,
    ) {
        let current_dir_clone = current_dir.to_owned();
        tokio::spawn(async move {
            let mut stream = msg_store.history_plus_stream();
            let mut buffer = String::new();
            let worktree_path = current_dir_clone.to_string_lossy().to_string();
            let mut session_id_extracted = false;
            let mut processor = Self::new_with_strategy(strategy);
            // Stderr goes through this same loop, not a task of its own, so
            // that its entries keep their place among the stdout ones when a
            // finished log is replayed all at once.
            let mut stderr_processor = stderr_log_processor(entry_index_provider.clone());
            // Track pending assistant UUID - only committed when we see a Result message
            let mut pending_assistant_uuid: Option<String> = None;

            while let Some(Ok(msg)) = stream.next().await {
                let chunk = match msg {
                    LogMsg::Stdout(x) => x,
                    LogMsg::Stderr(x) => {
                        for patch in stderr_processor.process(x) {
                            msg_store.push_patch(patch);
                        }
                        continue;
                    }
                    LogMsg::JsonPatch(_)
                    | LogMsg::SessionId(_)
                    | LogMsg::MessageId(_)
                    | LogMsg::Ready => continue,
                    LogMsg::Finished => break,
                };

                buffer.push_str(&chunk);

                // Process complete JSON lines
                for line in buffer
                    .split_inclusive('\n')
                    .filter(|l| l.ends_with('\n'))
                    .map(str::to_owned)
                    .collect::<Vec<_>>()
                {
                    let trimmed = line.trim();
                    if trimmed.is_empty() {
                        continue;
                    }

                    // Filter out claude-code-router service messages
                    if trimmed.starts_with("Service not running, starting service")
                        || trimmed
                            .contains("claude code router service has been successfully stopped")
                    {
                        continue;
                    }

                    match serde_json::from_str::<ClaudeJson>(trimmed) {
                        Ok(claude_json) => {
                            if !session_id_extracted
                                && let Some(session_id) = Self::extract_session_id(&claude_json)
                            {
                                msg_store.push_session_id(session_id);
                                session_id_extracted = true;
                            }

                            // Track message UUIDs for --resume-session-at:
                            // - User messages: always valid, push immediately and clear pending
                            // - Assistant messages: may have incomplete tool calls, store as pending
                            // - Result messages: confirms assistant turn is complete, commit pending
                            match &claude_json {
                                ClaudeJson::User { uuid, .. } => {
                                    pending_assistant_uuid = None;
                                    if let Some(uuid) = uuid {
                                        msg_store.push_message_id(uuid.clone());
                                    }
                                }
                                ClaudeJson::Assistant { uuid, .. } => {
                                    pending_assistant_uuid = uuid.clone();
                                }
                                ClaudeJson::Result { .. } => {
                                    if let Some(uuid) = pending_assistant_uuid.take() {
                                        msg_store.push_message_id(uuid);
                                    }
                                }
                                _ => {}
                            }

                            let patches = processor.normalize_entries(
                                &claude_json,
                                &worktree_path,
                                &entry_index_provider,
                            );
                            for patch in patches {
                                msg_store.push_patch(patch);
                            }
                        }
                        Err(_) => {
                            // Handle non-JSON output as raw system message
                            if !trimmed.is_empty() {
                                let entry = NormalizedEntry {
                                    timestamp: None,
                                    entry_type: NormalizedEntryType::SystemMessage,
                                    content: trimmed.to_string(),
                                    metadata: None,
                                };

                                let patch_id = entry_index_provider.next();
                                let patch =
                                    ConversationPatch::add_normalized_entry(patch_id, entry);
                                msg_store.push_patch(patch);
                            }
                        }
                    }
                }

                // Keep the partial line in the buffer
                buffer = buffer.rsplit('\n').next().unwrap_or("").to_owned();
            }

            // Handle any remaining content in buffer
            if !buffer.trim().is_empty() {
                let entry = NormalizedEntry {
                    timestamp: None,
                    entry_type: NormalizedEntryType::SystemMessage,
                    content: buffer.trim().to_string(),
                    metadata: None,
                };

                let patch_id = entry_index_provider.next();
                let patch = ConversationPatch::add_normalized_entry(patch_id, entry);
                msg_store.push_patch(patch);
            }
        });
    }

    /// Extract session ID from Claude JSON
    fn extract_session_id(claude_json: &ClaudeJson) -> Option<String> {
        match claude_json {
            ClaudeJson::System { .. } => None, // session might not have been initialized yet
            ClaudeJson::Assistant { session_id, .. } => session_id.clone(),
            ClaudeJson::User { session_id, .. } => session_id.clone(),
            ClaudeJson::ToolUse { session_id, .. } => session_id.clone(),
            ClaudeJson::ToolResult { session_id, .. } => session_id.clone(),
            ClaudeJson::Result { session_id, .. } => session_id.clone(),
            ClaudeJson::StreamEvent { .. } => None, // session might not have been initialized yet
            ClaudeJson::ApprovalResponse { .. } => None,
            ClaudeJson::ControlRequest { .. } => None,
            ClaudeJson::ControlResponse { .. } => None,
            ClaudeJson::ControlCancelRequest { .. } => None,
            ClaudeJson::RateLimitEvent { session_id } => session_id.clone(),
            ClaudeJson::Unknown { .. } => None,
        }
    }

    /// Generate warning entry if API key source is ANTHROPIC_API_KEY
    fn warn_if_unmanaged_key(src: &Option<String>) -> Option<NormalizedEntry> {
        match src.as_deref() {
            Some("ANTHROPIC_API_KEY") => {
                tracing::warn!(
                    "ANTHROPIC_API_KEY env variable detected, your Anthropic subscription is not being used"
                );
                Some(NormalizedEntry {
                    timestamp: None,
                    entry_type: NormalizedEntryType::ErrorMessage { error_type: NormalizedEntryError::Other,
                    },
                    content: "Claude Code + ANTHROPIC_API_KEY detected. Usage will be billed via Anthropic pay-as-you-go instead of your Claude subscription. If this is unintended, please select the `disable_api_key` checkbox in the conding-agent-configurations settings page.".to_string(),
                    metadata: None,
                })
            }
            _ => None,
        }
    }

    /// An error entry when LR's own MCP server did not start.
    ///
    /// Claude Code treats a failed MCP server as non-fatal and carries on
    /// without its tools, and LR's prompt only says to use them *if* present,
    /// so without this the run looks normal: the card summary never updates
    /// and questions come back as prose.
    fn lr_mcp_server_failure(servers: &[ClaudeMcpServerStatus]) -> Option<NormalizedEntry> {
        let server = servers
            .iter()
            .find(|s| s.name == crate::mcp_config::LR_SERVER_NAME)?;
        // Only "failed" is final; "pending" may still connect.
        if server.status != "failed" {
            return None;
        }
        tracing::warn!(
            status = %server.status,
            "Loop Rodeo MCP server did not start for this agent"
        );
        Some(NormalizedEntry {
            timestamp: None,
            entry_type: NormalizedEntryType::ErrorMessage {
                error_type: NormalizedEntryError::Other,
            },
            content: format!(
                "The Loop Rodeo MCP server did not start (status: {}). This agent cannot update its card summary or ask you questions through Loop Rodeo. Check the server log for the MCP command it launched.",
                server.status
            ),
            metadata: None,
        })
    }

    /// Normalize Claude tool_result content to either Markdown string or parsed JSON.
    /// - If content is a string that parses as JSON, return Json with parsed value.
    /// - If content is a string (non-JSON), return Markdown with the raw string.
    /// - If content is an array of { text: string }, join texts as Markdown.
    /// - Otherwise return Json with the original value.
    fn normalize_claude_tool_result_value(
        content: &serde_json::Value,
    ) -> (crate::logs::ToolResultValueType, serde_json::Value) {
        if let Some(s) = content.as_str() {
            if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(s) {
                return (crate::logs::ToolResultValueType::Json, parsed);
            }
            return (
                crate::logs::ToolResultValueType::Markdown,
                serde_json::Value::String(s.to_string()),
            );
        }

        if let Ok(items) = serde_json::from_value::<Vec<ClaudeToolResultTextItem>>(content.clone())
            && !items.is_empty()
        {
            let joined = items
                .into_iter()
                .map(|i| i.text)
                .collect::<Vec<_>>()
                .join("\n\n");
            if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(&joined) {
                return (crate::logs::ToolResultValueType::Json, parsed);
            }
            return (
                crate::logs::ToolResultValueType::Markdown,
                serde_json::Value::String(joined),
            );
        }

        (crate::logs::ToolResultValueType::Json, content.clone())
    }

    /// Convert Claude content item to normalized entry
    fn content_item_to_normalized_entry(
        content_item: &ClaudeContentItem,
        role: &str,
        worktree_path: &str,
        last_assistant_message: &mut Option<String>,
    ) -> Option<NormalizedEntry> {
        match content_item {
            ClaudeContentItem::Text { text } => {
                let entry_type = match role {
                    "assistant" => NormalizedEntryType::AssistantMessage,
                    _ => return None,
                };
                *last_assistant_message = Some(text.clone());
                Some(NormalizedEntry {
                    timestamp: None,
                    entry_type,
                    content: text.clone(),
                    metadata: Some(
                        serde_json::to_value(content_item).unwrap_or(serde_json::Value::Null),
                    ),
                })
            }
            // Hidden thinking (newer models, or summaries turned off) arrives
            // as an empty block with only a signature; there is nothing to show.
            ClaudeContentItem::Thinking { thinking } if thinking.trim().is_empty() => None,
            ClaudeContentItem::Thinking { thinking } => Some(NormalizedEntry {
                timestamp: None,
                entry_type: NormalizedEntryType::Thinking,
                content: thinking.clone(),
                metadata: Some(
                    serde_json::to_value(content_item).unwrap_or(serde_json::Value::Null),
                ),
            }),
            ClaudeContentItem::ToolUse { tool_data, id } => {
                let name = tool_data.get_name();
                let action_type = Self::extract_action_type(tool_data, worktree_path);
                let content =
                    Self::generate_concise_content(tool_data, &action_type, worktree_path);

                // Create metadata with tool_call_id for approval matching
                let mut metadata =
                    serde_json::to_value(content_item).unwrap_or(serde_json::Value::Null);
                if let Some(obj) = metadata.as_object_mut() {
                    obj.insert(
                        "tool_call_id".to_string(),
                        serde_json::Value::String(id.clone()),
                    );
                }

                Some(NormalizedEntry {
                    timestamp: None,
                    entry_type: NormalizedEntryType::ToolUse {
                        tool_name: name.to_string(),
                        action_type,
                        status: ToolStatus::Created,
                    },
                    content,
                    metadata: Some(metadata),
                })
            }
            ClaudeContentItem::ToolResult { .. } => {
                // TODO: Add proper ToolResult support to NormalizedEntry when the type system supports it
                None
            }
        }
    }

    /// Extract action type from structured tool data
    fn extract_action_type(tool_data: &ClaudeToolData, worktree_path: &str) -> ActionType {
        match tool_data {
            ClaudeToolData::Read { file_path } => ActionType::FileRead {
                path: make_path_relative(file_path, worktree_path),
            },
            ClaudeToolData::Edit {
                file_path,
                old_string,
                new_string,
            } => {
                let changes = if old_string.is_some() || new_string.is_some() {
                    vec![FileChange::Edit {
                        unified_diff: create_unified_diff(
                            file_path,
                            &old_string.clone().unwrap_or_default(),
                            &new_string.clone().unwrap_or_default(),
                        ),
                        has_line_numbers: false,
                    }]
                } else {
                    vec![]
                };
                ActionType::FileEdit {
                    path: make_path_relative(file_path, worktree_path),
                    changes,
                }
            }
            ClaudeToolData::MultiEdit { file_path, edits } => {
                let changes: Vec<FileChange> = edits
                    .iter()
                    .filter(|edit| edit.old_string.is_some() || edit.new_string.is_some())
                    .map(|edit| FileChange::Edit {
                        unified_diff: create_unified_diff(
                            file_path,
                            &edit.old_string.clone().unwrap_or_default(),
                            &edit.new_string.clone().unwrap_or_default(),
                        ),
                        has_line_numbers: false,
                    })
                    .collect();
                ActionType::FileEdit {
                    path: make_path_relative(file_path, worktree_path),
                    changes,
                }
            }
            ClaudeToolData::Write { file_path, content } => {
                let diffs = vec![FileChange::Write {
                    content: content.clone(),
                }];
                ActionType::FileEdit {
                    path: make_path_relative(file_path, worktree_path),
                    changes: diffs,
                }
            }
            ClaudeToolData::Bash { command, .. } => ActionType::CommandRun {
                command: command.clone(),
                result: None,
            },
            ClaudeToolData::Grep { pattern, .. } => ActionType::Search {
                query: pattern.clone(),
            },
            ClaudeToolData::WebFetch { url, .. } => ActionType::WebFetch { url: url.clone() },
            ClaudeToolData::WebSearch { query, .. } => ActionType::WebFetch { url: query.clone() },
            ClaudeToolData::Task {
                description,
                prompt,
                subagent_type,
            } => {
                let task_description = if let Some(desc) = description {
                    desc.clone()
                } else {
                    prompt.clone().unwrap_or_default()
                };
                ActionType::TaskCreate {
                    description: task_description,
                    subagent_type: subagent_type.clone(),
                    result: None,
                }
            }
            ClaudeToolData::ExitPlanMode { plan } => {
                ActionType::PlanPresentation { plan: plan.clone() }
            }
            ClaudeToolData::AskUserQuestion { questions } => ActionType::UserQuestion {
                questions: questions
                    .iter()
                    .map(|q| QuestionSpec {
                        header: q.header.clone().unwrap_or_else(|| "Question".to_string()),
                        question: q.question.clone(),
                        options: q
                            .options
                            .iter()
                            .map(|o| QuestionOption {
                                label: o.label.clone(),
                                description: o.description.clone(),
                            })
                            .collect(),
                        multi_select: q.multi_select,
                    })
                    .collect(),
            },
            ClaudeToolData::NotebookEdit { .. } => ActionType::Tool {
                tool_name: "NotebookEdit".to_string(),
                arguments: Some(serde_json::to_value(tool_data).unwrap_or(serde_json::Value::Null)),
                result: None,
            },
            ClaudeToolData::TodoWrite { todos } => ActionType::TodoManagement {
                todos: todos
                    .iter()
                    .map(|t| TodoItem {
                        content: t.content.clone(),
                        status: t.status.clone(),
                        priority: t.priority.clone(),
                    })
                    .collect(),
                operation: "write".to_string(),
            },
            ClaudeToolData::TodoRead { .. } => ActionType::TodoManagement {
                todos: vec![],
                operation: "read".to_string(),
            },
            ClaudeToolData::Glob { pattern, .. } => ActionType::Search {
                query: pattern.clone(),
            },
            ClaudeToolData::LS { .. } => ActionType::Other {
                description: "List directory".to_string(),
            },
            ClaudeToolData::Oracle { .. } => ActionType::Other {
                description: "Oracle".to_string(),
            },
            ClaudeToolData::Mermaid { .. } => ActionType::Other {
                description: "Mermaid diagram".to_string(),
            },
            ClaudeToolData::CodebaseSearchAgent { .. } => ActionType::Other {
                description: "Codebase search".to_string(),
            },
            ClaudeToolData::UndoEdit { .. } => ActionType::Other {
                description: "Undo edit".to_string(),
            },
            ClaudeToolData::Unknown { .. } => {
                // Surface MCP tools as generic Tool with args
                let name = tool_data.get_name();
                if name.starts_with("mcp__") {
                    let parts: Vec<&str> = name.split("__").collect();
                    let label = if parts.len() >= 3 {
                        format!("mcp:{}:{}", parts[1], parts[2])
                    } else {
                        name.to_string()
                    };
                    // Extract `input` if present by serializing then deserializing to a tiny struct
                    let args = serde_json::to_value(tool_data)
                        .ok()
                        .and_then(|v| serde_json::from_value::<ClaudeToolWithInput>(v).ok())
                        .map(|w| w.input)
                        .unwrap_or(serde_json::Value::Null);
                    ActionType::Tool {
                        tool_name: label,
                        arguments: Some(args),
                        result: None,
                    }
                } else {
                    ActionType::Other {
                        description: format!("Tool: {}", tool_data.get_name()),
                    }
                }
            }
        }
    }

    /// Convert Claude JSON to normalized patches
    fn normalize_entries(
        &mut self,
        claude_json: &ClaudeJson,
        worktree_path: &str,
        entry_index_provider: &EntryIndexProvider,
    ) -> Vec<json_patch::Patch> {
        let mut patches = Vec::new();
        match claude_json {
            ClaudeJson::System {
                subtype,
                api_key_source,
                model,
                status,
                mcp_servers,
                ..
            } => {
                // emit billing warning if required
                if let Some(warning) = Self::warn_if_unmanaged_key(api_key_source) {
                    let idx = entry_index_provider.next();
                    patches.push(ConversationPatch::add_normalized_entry(idx, warning));
                }
                if let Some(error) = Self::lr_mcp_server_failure(mcp_servers) {
                    let idx = entry_index_provider.next();
                    patches.push(ConversationPatch::add_normalized_entry(idx, error));
                }

                // keep the existing behaviour for the normal system message
                match subtype.as_deref() {
                    Some("init") => {
                        if self.main_model_name.is_none() {
                            // this name matches the model names in the usage report in the result message
                            if let Some(model) = model {
                                self.main_model_name = Some(model.clone());
                            }
                        }
                        // Skip system init messages because it doesn't contain the actual model that will be used in assistant messages in case of claude-code-router.
                        // We'll send system initialized message with first assistant message that has a model field.
                    }
                    Some("status") => {
                        if let Some(status) = status.as_ref().filter(|s| !is_transient_status(s)) {
                            patches.push(add_system_message(status.clone(), entry_index_provider));
                        }
                    }
                    // Live "thinking… N tokens" ticker from the CLI: emitted many
                    // times per thinking block, meant to overwrite itself in place
                    // rather than accumulate as conversation entries.
                    Some("compact_boundary") | Some("thinking_tokens") => {}
                    Some(subtype) => {
                        let entry = NormalizedEntry {
                            timestamp: None,
                            entry_type: NormalizedEntryType::SystemMessage,
                            content: format!("System: {subtype}"),
                            metadata: Some(
                                serde_json::to_value(claude_json)
                                    .unwrap_or(serde_json::Value::Null),
                            ),
                        };
                        let idx = entry_index_provider.next();
                        patches.push(ConversationPatch::add_normalized_entry(idx, entry));
                    }
                    None => {
                        let entry = NormalizedEntry {
                            timestamp: None,
                            entry_type: NormalizedEntryType::SystemMessage,
                            content: "System message".to_string(),
                            metadata: Some(
                                serde_json::to_value(claude_json)
                                    .unwrap_or(serde_json::Value::Null),
                            ),
                        };
                        let idx = entry_index_provider.next();
                        patches.push(ConversationPatch::add_normalized_entry(idx, entry));
                    }
                }
            }
            ClaudeJson::Assistant {
                message,
                error: Some(error),
                ..
            } => {
                // The CLI's own failures (an expired login, an API error) come
                // as an assistant message from the `<synthetic>` model. Show
                // them as errors, and a login failure as setup needed.
                let text = message
                    .content
                    .items()
                    .filter_map(|item| match item {
                        ClaudeContentItem::Text { text } => Some(text.as_str()),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                let content = if text.is_empty() {
                    format!("Claude Code error: {error}")
                } else {
                    text
                };
                let error_type = if error == "authentication_failed" {
                    NormalizedEntryError::SetupRequired
                } else {
                    NormalizedEntryError::Other
                };
                // The closing `result` repeats the text; don't add it again.
                self.last_assistant_message = Some(content.clone());
                let entry = NormalizedEntry {
                    timestamp: None,
                    entry_type: NormalizedEntryType::ErrorMessage { error_type },
                    content,
                    metadata: None,
                };
                let idx = entry_index_provider.next();
                patches.push(ConversationPatch::add_normalized_entry(idx, entry));
            }
            ClaudeJson::Assistant { message, .. } => {
                if let Some(patch) = extract_model_name(self, message, entry_index_provider) {
                    patches.push(patch);
                }

                let mut streaming_message_state = message
                    .id
                    .as_ref()
                    .and_then(|id| self.streaming_messages.remove(id));

                for (content_index, item) in message.content.items().enumerate() {
                    let entry_index = streaming_message_state
                        .as_mut()
                        .and_then(|state| state.content_entry_index(content_index));

                    match item {
                        ClaudeContentItem::ToolUse { id, tool_data } => {
                            let tool_name = tool_data.get_name().to_string();
                            let action_type = Self::extract_action_type(tool_data, worktree_path);
                            let content_text = Self::generate_concise_content(
                                tool_data,
                                &action_type,
                                worktree_path,
                            );

                            // Create metadata with tool_call_id for approval matching
                            let mut metadata =
                                serde_json::to_value(item).unwrap_or(serde_json::Value::Null);
                            if let Some(obj) = metadata.as_object_mut() {
                                obj.insert(
                                    "tool_call_id".to_string(),
                                    serde_json::Value::String(id.clone()),
                                );
                            }

                            let entry = NormalizedEntry {
                                timestamp: None,
                                entry_type: NormalizedEntryType::ToolUse {
                                    tool_name: tool_name.clone(),
                                    action_type,
                                    status: ToolStatus::Created,
                                },
                                content: content_text.clone(),
                                metadata: Some(metadata),
                            };
                            let is_new = entry_index.is_none();
                            let id_num = entry_index.unwrap_or_else(|| entry_index_provider.next());
                            self.tool_map.insert(
                                id.clone(),
                                ClaudeToolCallInfo {
                                    entry_index: id_num,
                                    tool_name: tool_name.clone(),
                                    tool_data: tool_data.clone(),
                                    content: content_text,
                                },
                            );
                            let patch = if is_new {
                                ConversationPatch::add_normalized_entry(id_num, entry)
                            } else {
                                ConversationPatch::replace(id_num, entry)
                            };
                            patches.push(patch);
                        }
                        ClaudeContentItem::Text { .. } | ClaudeContentItem::Thinking { .. } => {
                            if let Some(entry) = Self::content_item_to_normalized_entry(
                                item,
                                &message.role,
                                worktree_path,
                                &mut self.last_assistant_message,
                            ) {
                                let is_new = entry_index.is_none();
                                let idx =
                                    entry_index.unwrap_or_else(|| entry_index_provider.next());
                                let patch = if is_new {
                                    ConversationPatch::add_normalized_entry(idx, entry)
                                } else {
                                    ConversationPatch::replace(idx, entry)
                                };
                                patches.push(patch);
                            }
                        }
                        ClaudeContentItem::ToolResult { .. } => {}
                    }
                }
            }
            ClaudeJson::User {
                message,
                is_synthetic,
                is_replay,
                ..
            } => {
                // Skip replay messages entirely - they're historical context from resumed sessions
                if *is_replay {
                    return patches;
                }

                if matches!(self.strategy, HistoryStrategy::AmpResume)
                    && message
                        .content
                        .items()
                        .any(|c| matches!(c, ClaudeContentItem::Text { .. }))
                {
                    let cur = entry_index_provider.current();
                    if cur > 0 {
                        for _ in 0..cur {
                            patches.push(ConversationPatch::remove_diff(0.to_string()));
                        }
                        entry_index_provider.reset();
                        self.tool_map.clear();
                    }

                    for item in message.content.items() {
                        if let ClaudeContentItem::Text { text } = item {
                            let entry = NormalizedEntry {
                                timestamp: None,
                                entry_type: NormalizedEntryType::UserMessage,
                                content: text.clone(),
                                metadata: Some(
                                    serde_json::to_value(item).unwrap_or(serde_json::Value::Null),
                                ),
                            };
                            let id = entry_index_provider.next();
                            patches.push(ConversationPatch::add_normalized_entry(id, entry));
                        }
                    }
                }

                if *is_synthetic {
                    for item in message.content.items() {
                        if let ClaudeContentItem::Text { text } = item {
                            let entry = NormalizedEntry {
                                timestamp: None,
                                entry_type: NormalizedEntryType::SystemMessage,
                                content: text.clone(),
                                metadata: None,
                            };
                            let id = entry_index_provider.next();
                            patches.push(ConversationPatch::add_normalized_entry(id, entry));
                        }
                    }
                }

                if let Some(mut text) = message.content.as_text().cloned() {
                    if text.starts_with("<local-command-stdout>")
                        && text.ends_with("</local-command-stdout>")
                    {
                        text = text
                            .trim_start_matches("<local-command-stdout>")
                            .trim_end_matches("</local-command-stdout>")
                            .to_string();
                    }
                    patches.push(add_system_message(text.clone(), entry_index_provider));
                }

                for item in message.content.items() {
                    if let ClaudeContentItem::ToolResult {
                        tool_use_id,
                        content,
                        is_error,
                    } = item
                        && let Some(info) = self.tool_map.get(tool_use_id).cloned()
                    {
                        let is_command = matches!(info.tool_data, ClaudeToolData::Bash { .. });

                        let _display_tool_name = if is_command {
                            info.tool_name.clone()
                        } else {
                            let raw_name = info.tool_data.get_name().to_string();
                            if raw_name.starts_with("mcp__") {
                                let parts: Vec<&str> = raw_name.split("__").collect();
                                if parts.len() >= 3 {
                                    format!("mcp:{}:{}", parts[1], parts[2])
                                } else {
                                    raw_name
                                }
                            } else {
                                raw_name
                            }
                        };

                        if is_command {
                            let content_str = if let Some(s) = content.as_str() {
                                s.to_string()
                            } else {
                                content.to_string()
                            };

                            let result = if let Ok(result) =
                                serde_json::from_str::<AmpBashResult>(&content_str)
                            {
                                Some(crate::logs::CommandRunResult {
                                    exit_status: Some(crate::logs::CommandExitStatus::ExitCode {
                                        code: result.exit_code,
                                    }),
                                    output: Some(result.output),
                                })
                            } else {
                                Some(crate::logs::CommandRunResult {
                                    exit_status: (*is_error).map(|is_error| {
                                        crate::logs::CommandExitStatus::Success {
                                            success: !is_error,
                                        }
                                    }),
                                    output: Some(content_str),
                                })
                            };

                            let status = if is_error.unwrap_or(false) {
                                ToolStatus::Failed
                            } else {
                                ToolStatus::Success
                            };

                            let entry = NormalizedEntry {
                                timestamp: None,
                                entry_type: NormalizedEntryType::ToolUse {
                                    tool_name: info.tool_name.clone(),
                                    action_type: ActionType::CommandRun {
                                        command: info.content.clone(),
                                        result,
                                    },
                                    status,
                                },
                                content: info.content.clone(),
                                metadata: None,
                            };
                            patches.push(ConversationPatch::replace(info.entry_index, entry));
                        } else if matches!(info.tool_data, ClaudeToolData::Task { .. }) {
                            // Handle Task tool results - capture subagent output
                            let (res_type, res_value) =
                                Self::normalize_claude_tool_result_value(content);

                            let status = if is_error.unwrap_or(false) {
                                ToolStatus::Failed
                            } else {
                                ToolStatus::Success
                            };

                            // Extract subagent_type from the original tool_data
                            let subagent_type =
                                if let ClaudeToolData::Task { subagent_type, .. } = &info.tool_data
                                {
                                    subagent_type.clone()
                                } else {
                                    None
                                };

                            let entry = NormalizedEntry {
                                timestamp: None,
                                entry_type: NormalizedEntryType::ToolUse {
                                    tool_name: info.tool_name.clone(),
                                    action_type: ActionType::TaskCreate {
                                        description: info.content.clone(),
                                        subagent_type,
                                        result: Some(crate::logs::ToolResult {
                                            r#type: res_type,
                                            value: res_value,
                                        }),
                                    },
                                    status,
                                },
                                content: info.content.clone(),
                                metadata: None,
                            };
                            patches.push(ConversationPatch::replace(info.entry_index, entry));
                        } else if matches!(
                            info.tool_data,
                            ClaudeToolData::Unknown { .. }
                                | ClaudeToolData::Oracle { .. }
                                | ClaudeToolData::Mermaid { .. }
                                | ClaudeToolData::CodebaseSearchAgent { .. }
                                | ClaudeToolData::NotebookEdit { .. }
                        ) {
                            let (res_type, res_value) =
                                Self::normalize_claude_tool_result_value(content);

                            let args_to_show = serde_json::to_value(&info.tool_data)
                                .ok()
                                .and_then(|v| serde_json::from_value::<ClaudeToolWithInput>(v).ok())
                                .map(|w| w.input)
                                .unwrap_or(serde_json::Value::Null);

                            let tool_name = info.tool_data.get_name().to_string();
                            let is_mcp = tool_name.starts_with("mcp__");
                            let label = if is_mcp {
                                let parts: Vec<&str> = tool_name.split("__").collect();
                                if parts.len() >= 3 {
                                    format!("mcp:{}:{}", parts[1], parts[2])
                                } else {
                                    tool_name.clone()
                                }
                            } else {
                                tool_name.clone()
                            };

                            let status = if is_error.unwrap_or(false) {
                                ToolStatus::Failed
                            } else {
                                ToolStatus::Success
                            };

                            let entry = NormalizedEntry {
                                timestamp: None,
                                entry_type: NormalizedEntryType::ToolUse {
                                    tool_name: label.clone(),
                                    action_type: ActionType::Tool {
                                        tool_name: label,
                                        arguments: Some(args_to_show),
                                        result: Some(crate::logs::ToolResult {
                                            r#type: res_type,
                                            value: res_value,
                                        }),
                                    },
                                    status,
                                },
                                content: info.content.clone(),
                                metadata: None,
                            };
                            patches.push(ConversationPatch::replace(info.entry_index, entry));
                        }
                        // Note: With control protocol, denials are handled via protocol messages
                        // rather than error content parsing
                    }
                }
            }
            ClaudeJson::ToolUse { tool_data, .. } => {
                let tool_name = tool_data.get_name();
                let action_type = Self::extract_action_type(tool_data, worktree_path);
                let content =
                    Self::generate_concise_content(tool_data, &action_type, worktree_path);

                let entry = NormalizedEntry {
                    timestamp: None,
                    entry_type: NormalizedEntryType::ToolUse {
                        tool_name: tool_name.to_string(),
                        action_type,
                        status: ToolStatus::Created,
                    },
                    content,
                    metadata: Some(
                        serde_json::to_value(claude_json).unwrap_or(serde_json::Value::Null),
                    ),
                };
                let idx = entry_index_provider.next();
                patches.push(ConversationPatch::add_normalized_entry(idx, entry));
            }
            ClaudeJson::ToolResult { .. } => {
                // Add proper ToolResult support to NormalizedEntry when the type system supports it
            }
            ClaudeJson::StreamEvent {
                event,
                parent_tool_use_id,
                ..
            } => match event {
                ClaudeStreamEvent::MessageStart { message } => {
                    if message.role == "assistant" {
                        if let Some(patch) = extract_model_name(self, message, entry_index_provider)
                        {
                            patches.push(patch);
                        }

                        if let Some(message_id) = message.id.clone() {
                            self.streaming_messages.insert(
                                message_id.clone(),
                                StreamingMessageState::new(message.role.clone()),
                            );
                            self.streaming_message_id = Some(message_id);
                        } else {
                            self.streaming_message_id = None;
                        }
                    } else {
                        self.streaming_message_id = None;
                    }
                }
                ClaudeStreamEvent::ContentBlockStart {
                    index,
                    content_block,
                } => {
                    if let Some(state) = self
                        .streaming_message_id
                        .as_ref()
                        .and_then(|id| self.streaming_messages.get_mut(id))
                    {
                        state.content_block_start(*index, content_block.clone());
                    }
                }
                ClaudeStreamEvent::ContentBlockDelta { index, delta } => {
                    if let Some(state) = self
                        .streaming_message_id
                        .as_ref()
                        .and_then(|id| self.streaming_messages.get_mut(id))
                        && let Some(patch) = state.apply_content_block_delta(
                            *index,
                            delta,
                            worktree_path,
                            entry_index_provider,
                            &mut self.last_assistant_message,
                        )
                    {
                        patches.push(patch);
                    }
                }
                ClaudeStreamEvent::ContentBlockStop { .. } => {}
                ClaudeStreamEvent::MessageDelta { usage, .. } => {
                    // do not report context token usage for subagents
                    if parent_tool_use_id.is_none()
                        && let Some(usage) = usage
                    {
                        let input_tokens = usage.input_tokens.unwrap_or(0)
                            + usage.cache_creation_input_tokens.unwrap_or(0)
                            + usage.cache_read_input_tokens.unwrap_or(0);
                        let output_tokens = usage.output_tokens.unwrap_or(0);
                        let total_tokens = input_tokens + output_tokens;
                        self.context_tokens_used = total_tokens as u32;

                        patches.push(self.add_token_usage_entry(entry_index_provider));
                    }
                }
                ClaudeStreamEvent::MessageStop => {
                    if let Some(message_id) = self.streaming_message_id.take() {
                        let _ = self.streaming_messages.remove(&message_id);
                    }
                }
                ClaudeStreamEvent::Unknown => {}
            },
            ClaudeJson::Result {
                is_error,
                model_usage,
                subtype,
                result,
                ..
            } => {
                // get the real model context window and correct the context usage entry
                if let Some(context_window) = model_usage.as_ref().and_then(|model_usage| {
                    self.main_model_name
                        .as_ref()
                        .and_then(|name| model_usage.get(name))
                        .and_then(|usage| usage.context_window)
                }) {
                    self.main_model_context_window = context_window;
                    patches.push(self.add_token_usage_entry(entry_index_provider));
                }

                if matches!(self.strategy, HistoryStrategy::AmpResume) && is_error.unwrap_or(false)
                {
                    let entry = NormalizedEntry {
                        timestamp: None,
                        entry_type: NormalizedEntryType::ErrorMessage {
                            error_type: NormalizedEntryError::Other,
                        },
                        content: serde_json::to_string(claude_json)
                            .unwrap_or_else(|_| "error".to_string()),
                        metadata: Some(
                            serde_json::to_value(claude_json).unwrap_or(serde_json::Value::Null),
                        ),
                    };
                    let idx = entry_index_provider.next();
                    patches.push(ConversationPatch::add_normalized_entry(idx, entry));
                } else if matches!(subtype.as_deref(), Some("success"))
                    && let Some(text) = result.as_ref().and_then(|v| v.as_str())
                    && (self.last_assistant_message.is_none()
                        || matches!(&self.last_assistant_message, Some(message) if !message.contains(text)))
                {
                    let entry = NormalizedEntry {
                        timestamp: None,
                        entry_type: NormalizedEntryType::AssistantMessage,
                        content: text.to_string(),
                        metadata: Some(
                            serde_json::to_value(claude_json).unwrap_or(serde_json::Value::Null),
                        ),
                    };
                    let idx = entry_index_provider.next();
                    patches.push(ConversationPatch::add_normalized_entry(idx, entry));
                }
            }
            ClaudeJson::ApprovalResponse {
                call_id,
                tool_name,
                approval_status,
            } => {
                // The approval service marks a live question card answered, but
                // only in memory. A finished run is re-normalized from the saved
                // log, so the answer recorded there has to put the card back in
                // that state, or it reloads as a bare, unanswered tool row.
                if let ApprovalStatus::Answered { .. } = approval_status
                    && let Some(status) = ToolStatus::from_approval_status(approval_status)
                    && let Some(info) = self.tool_map.get(call_id)
                {
                    let entry = NormalizedEntry {
                        timestamp: None,
                        entry_type: NormalizedEntryType::ToolUse {
                            tool_name: info.tool_name.clone(),
                            action_type: Self::extract_action_type(&info.tool_data, worktree_path),
                            status,
                        },
                        content: info.content.clone(),
                        metadata: Some(serde_json::json!({ "tool_call_id": call_id })),
                    };
                    patches.push(ConversationPatch::replace(info.entry_index, entry));
                }
                // Convert denials and timeouts to visible entries (matching Codex behavior)
                let entry_opt = match approval_status {
                    ApprovalStatus::Pending => None,
                    ApprovalStatus::Approved => None,
                    ApprovalStatus::Denied { reason } => Some(NormalizedEntry {
                        timestamp: None,
                        entry_type: NormalizedEntryType::UserFeedback {
                            denied_tool: tool_name.clone(),
                        },
                        content: reason
                            .as_ref()
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty())
                            .unwrap_or_else(|| "User denied this tool use request".to_string()),
                        metadata: None,
                    }),
                    // The answer is already shown on the question card itself, so no
                    // separate conversation entry is emitted for it.
                    ApprovalStatus::Answered { .. } => None,
                    ApprovalStatus::TimedOut => Some(NormalizedEntry {
                        timestamp: None,
                        entry_type: NormalizedEntryType::ErrorMessage {
                            error_type: NormalizedEntryError::Other,
                        },
                        content: format!("Approval timed out for tool {tool_name}"),
                        metadata: None,
                    }),
                };

                if let Some(entry) = entry_opt {
                    let idx = entry_index_provider.next();
                    patches.push(ConversationPatch::add_normalized_entry(idx, entry));
                }
            }
            ClaudeJson::Unknown { data } => {
                // Unknown message types are protocol noise (new telemetry events,
                // fields we don't model yet). Surface them in the server log rather
                // than in the conversation, where they bloat the transcript.
                tracing::debug!(
                    "Unrecognized Claude JSON message: {}",
                    serde_json::to_value(data).unwrap_or_default()
                );
            }
            ClaudeJson::ControlRequest { .. }
            | ClaudeJson::ControlResponse { .. }
            | ClaudeJson::ControlCancelRequest { .. }
            | ClaudeJson::RateLimitEvent { .. } => {}
        }
        patches
    }
    /// Generate concise, readable content for tool usage using structured data
    fn generate_concise_content(
        tool_data: &ClaudeToolData,
        action_type: &ActionType,
        worktree_path: &str,
    ) -> String {
        match action_type {
            ActionType::FileRead { path } => path.to_string(),
            ActionType::FileEdit { path, .. } => path.to_string(),
            ActionType::CommandRun { command, .. } => command.to_string(),
            ActionType::Search { query } => query.to_string(),
            ActionType::WebFetch { url } => url.to_string(),
            ActionType::TaskCreate { description, .. } => {
                if description.is_empty() {
                    "Task".to_string()
                } else {
                    format!("Task: `{description}`")
                }
            }
            ActionType::Tool { .. } => match tool_data {
                ClaudeToolData::NotebookEdit { notebook_path, .. } => {
                    format!("`{}`", make_path_relative(notebook_path, worktree_path))
                }
                ClaudeToolData::Unknown { .. } => {
                    let name = tool_data.get_name();
                    if name.starts_with("mcp__") {
                        let parts: Vec<&str> = name.split("__").collect();
                        if parts.len() >= 3 {
                            return format!("mcp:{}:{}", parts[1], parts[2]);
                        }
                    }
                    name.to_string()
                }
                _ => tool_data.get_name().to_string(),
            },
            ActionType::PlanPresentation { plan } => plan.clone(),
            ActionType::UserQuestion { questions } => match questions.as_slice() {
                [single] => single.question.clone(),
                many => many
                    .iter()
                    .map(|q| format!("- {}", q.question))
                    .collect::<Vec<_>>()
                    .join("\n"),
            },
            ActionType::TodoManagement { .. } => "TODO list updated".to_string(),
            ActionType::Other { description: _ } => match tool_data {
                ClaudeToolData::LS { path } => {
                    let relative_path = make_path_relative(path, worktree_path);
                    if relative_path.is_empty() {
                        "List directory".to_string()
                    } else {
                        format!("List directory: {relative_path}")
                    }
                }
                ClaudeToolData::Glob { pattern, path, .. } => {
                    if let Some(search_path) = path {
                        format!(
                            "Find files: `{}` in {}",
                            pattern,
                            make_path_relative(search_path, worktree_path)
                        )
                    } else {
                        format!("Find files: `{pattern}`")
                    }
                }
                ClaudeToolData::Oracle { task, .. } => {
                    if let Some(t) = task {
                        format!("Oracle: `{t}`")
                    } else {
                        "Oracle".to_string()
                    }
                }
                ClaudeToolData::Mermaid { .. } => "Mermaid diagram".to_string(),
                ClaudeToolData::CodebaseSearchAgent { query, path, .. } => {
                    match (query.as_ref(), path.as_ref()) {
                        (Some(q), Some(p)) if !q.is_empty() && !p.is_empty() => format!(
                            "Codebase search: `{}` in {}",
                            q,
                            make_path_relative(p, worktree_path)
                        ),
                        (Some(q), _) if !q.is_empty() => format!("Codebase search: `{q}`"),
                        _ => "Codebase search".to_string(),
                    }
                }
                ClaudeToolData::UndoEdit { path, .. } => {
                    if let Some(p) = path.as_ref() {
                        let rel = make_path_relative(p, worktree_path);
                        if rel.is_empty() {
                            "Undo edit".to_string()
                        } else {
                            format!("Undo edit: `{rel}`")
                        }
                    } else {
                        "Undo edit".to_string()
                    }
                }
                _ => tool_data.get_name().to_string(),
            },
        }
    }

    fn add_token_usage_entry(
        &mut self,
        entry_index_provider: &EntryIndexProvider,
    ) -> json_patch::Patch {
        let entry = NormalizedEntry {
            timestamp: None,
            entry_type: NormalizedEntryType::TokenUsageInfo(crate::logs::TokenUsageInfo {
                total_tokens: self.context_tokens_used,
                model_context_window: self.main_model_context_window,
            }),
            content: format!(
                "Tokens used: {} / Context window: {}",
                self.context_tokens_used, self.main_model_context_window
            ),
            metadata: None,
        };
        let idx = entry_index_provider.next();
        ConversationPatch::add_normalized_entry(idx, entry)
    }
}

fn add_system_message(
    content: String,
    entry_index_provider: &EntryIndexProvider,
) -> json_patch::Patch {
    let entry = NormalizedEntry {
        timestamp: None,
        entry_type: NormalizedEntryType::SystemMessage,
        content,
        metadata: None,
    };
    let id = entry_index_provider.next();
    ConversationPatch::add_normalized_entry(id, entry)
}

/// Transient spinner states from the CLI's `system`/`status` messages. They
/// describe what the agent is doing *right now* and are emitted repeatedly, so
/// they only add noise to a conversation that is read after the fact.
fn is_transient_status(status: &str) -> bool {
    matches!(status.trim().to_ascii_lowercase().as_str(), "requesting")
}

fn extract_model_name(
    processor: &mut ClaudeLogProcessor,
    message: &ClaudeMessage,
    entry_index_provider: &EntryIndexProvider,
) -> Option<json_patch::Patch> {
    if processor.model_name.is_none()
        && let Some(model) = message.model.as_ref()
    {
        processor.model_name = Some(model.clone());
        let entry = NormalizedEntry {
            timestamp: None,
            entry_type: NormalizedEntryType::SystemMessage,
            content: format!("System initialized with model: {model}"),
            metadata: None,
        };
        let id = entry_index_provider.next();
        Some(ConversationPatch::add_normalized_entry(id, entry))
    } else {
        None
    }
}

struct StreamingMessageState {
    role: String,
    contents: HashMap<usize, StreamingContentState>,
}

impl StreamingMessageState {
    fn new(role: String) -> Self {
        Self {
            role,
            contents: HashMap::new(),
        }
    }

    fn content_block_start(&mut self, index: usize, content_block: ClaudeContentItem) {
        if let Some(state) = StreamingContentState::from_content_block(content_block) {
            self.contents.insert(index, state);
        }
    }

    fn apply_content_block_delta(
        &mut self,
        index: usize,
        delta: &ClaudeContentBlockDelta,
        worktree_path: &str,
        entry_index_provider: &EntryIndexProvider,
        last_assistant_message: &mut Option<String>,
    ) -> Option<json_patch::Patch> {
        if let std::collections::hash_map::Entry::Vacant(e) = self.contents.entry(index) {
            let new_state = StreamingContentState::from_delta(delta)?;
            e.insert(new_state);
        }

        let entry_state = self.contents.get_mut(&index)?;
        entry_state.apply_content_delta(delta);

        let content_item = entry_state.to_content_item();
        let entry = ClaudeLogProcessor::content_item_to_normalized_entry(
            &content_item,
            &self.role,
            worktree_path,
            last_assistant_message,
        )?;

        if let Some(existing_index) = entry_state.entry_index {
            Some(ConversationPatch::replace(existing_index, entry))
        } else {
            let entry_index = entry_index_provider.next();
            entry_state.entry_index = Some(entry_index);
            Some(ConversationPatch::add_normalized_entry(entry_index, entry))
        }
    }

    fn content_entry_index(&self, content_index: usize) -> Option<usize> {
        self.contents
            .get(&content_index)
            .and_then(|s| s.entry_index)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StreamingContentKind {
    Text,
    Thinking,
}

struct StreamingContentState {
    kind: StreamingContentKind,
    buffer: String,
    entry_index: Option<usize>,
}

impl StreamingContentState {
    fn from_content_block(content_block: ClaudeContentItem) -> Option<Self> {
        match content_block {
            ClaudeContentItem::Text { text } => Some(Self {
                kind: StreamingContentKind::Text,
                buffer: text,
                entry_index: None,
            }),
            ClaudeContentItem::Thinking { thinking } => Some(Self {
                kind: StreamingContentKind::Thinking,
                buffer: thinking,
                entry_index: None,
            }),
            _ => None,
        }
    }

    fn from_delta(delta: &ClaudeContentBlockDelta) -> Option<Self> {
        match delta {
            ClaudeContentBlockDelta::TextDelta { .. } => Some(Self {
                kind: StreamingContentKind::Text,
                buffer: String::new(),
                entry_index: None,
            }),
            ClaudeContentBlockDelta::ThinkingDelta { .. } => Some(Self {
                kind: StreamingContentKind::Thinking,
                buffer: String::new(),
                entry_index: None,
            }),
            _ => None,
        }
    }

    fn apply_content_delta(&mut self, delta: &ClaudeContentBlockDelta) {
        match (self.kind, delta) {
            (StreamingContentKind::Text, ClaudeContentBlockDelta::TextDelta { text }) => {
                self.buffer.push_str(text);
            }
            (
                StreamingContentKind::Thinking,
                ClaudeContentBlockDelta::ThinkingDelta { thinking },
            ) => {
                self.buffer.push_str(thinking);
            }
            _ => {
                tracing::warn!(
                    "Mismatched content types: delta {:?}, kind {:?}",
                    delta,
                    self.kind
                );
            }
        }
    }

    fn to_content_item(&self) -> ClaudeContentItem {
        match self.kind {
            StreamingContentKind::Text => ClaudeContentItem::Text {
                text: self.buffer.clone(),
            },
            StreamingContentKind::Thinking => ClaudeContentItem::Thinking {
                thinking: self.buffer.clone(),
            },
        }
    }
}

/// One entry of the init message's `mcp_servers`, e.g.
/// `{"name":"vibe_kanban","status":"failed","source":"user"}`.
#[derive(Deserialize, Serialize, Debug, Clone)]
pub struct ClaudeMcpServerStatus {
    pub name: String,
    pub status: String,
}

// Data structures for parsing Claude's JSON output format
#[derive(Deserialize, Serialize, Debug, Clone)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClaudeJson {
    System {
        subtype: Option<String>,
        session_id: Option<String>,
        cwd: Option<String>,
        tools: Option<Vec<serde_json::Value>>,
        model: Option<String>,
        #[serde(default, rename = "apiKeySource")]
        api_key_source: Option<String>,
        status: Option<String>,
        #[serde(default)]
        slash_commands: Vec<String>,
        #[serde(default)]
        plugins: Vec<ClaudePlugin>,
        #[serde(default)]
        mcp_servers: Vec<ClaudeMcpServerStatus>,
    },
    Assistant {
        message: ClaudeMessage,
        session_id: Option<String>,
        #[serde(default)]
        uuid: Option<String>,
        /// Set when the message is the CLI reporting its own failure rather
        /// than the model speaking, e.g. `authentication_failed`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    User {
        message: ClaudeMessage,
        session_id: Option<String>,
        #[serde(default)]
        uuid: Option<String>,
        #[serde(default, rename = "isSynthetic")]
        is_synthetic: bool,
        #[serde(default, rename = "isReplay")]
        is_replay: bool,
    },
    ToolUse {
        tool_name: String,
        #[serde(flatten)]
        tool_data: ClaudeToolData,
        session_id: Option<String>,
    },
    ToolResult {
        result: serde_json::Value,
        is_error: Option<bool>,
        session_id: Option<String>,
    },
    StreamEvent {
        event: ClaudeStreamEvent,
        #[serde(default)]
        session_id: Option<String>,
        #[serde(default)]
        parent_tool_use_id: Option<String>,
        #[serde(default)]
        uuid: Option<String>,
    },
    Result {
        #[serde(default)]
        subtype: Option<String>,
        #[serde(default, alias = "isError")]
        is_error: Option<bool>,
        #[serde(default, alias = "durationMs")]
        duration_ms: Option<u64>,
        #[serde(default)]
        result: Option<serde_json::Value>,
        #[serde(default)]
        error: Option<String>,
        #[serde(default, alias = "numTurns")]
        num_turns: Option<u32>,
        #[serde(default, alias = "sessionId")]
        session_id: Option<String>,
        #[serde(default, alias = "modelUsage")]
        model_usage: Option<HashMap<String, ClaudeModelUsage>>,
        #[serde(default)]
        usage: Option<ClaudeUsage>,
    },
    ApprovalResponse {
        call_id: String,
        tool_name: String,
        approval_status: ApprovalStatus,
    },
    ControlRequest {
        request_id: String,
        request: ControlRequestType,
    },
    ControlResponse {
        response: ControlResponseType,
    },
    ControlCancelRequest {
        request_id: String,
    },
    /// Periodic usage/rate-limit telemetry emitted by the CLI. Purely
    /// informational for the transcript, so it is parsed and dropped.
    RateLimitEvent {
        #[serde(default)]
        session_id: Option<String>,
    },
    // Catch-all for unknown message types
    #[serde(untagged)]
    Unknown {
        #[serde(flatten)]
        data: HashMap<String, serde_json::Value>,
    },
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct ClaudePlugin {
    pub name: String,
    pub path: PathBuf,
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
pub struct ClaudeMessage {
    pub id: Option<String>,
    #[serde(rename = "type")]
    pub message_type: Option<String>,
    pub role: String,
    pub model: Option<String>,
    pub content: ClaudeMessageContent,
    pub stop_reason: Option<String>,
}

#[derive(Debug, Deserialize, Serialize, Clone, PartialEq)]
#[serde(untagged)]
pub enum ClaudeMessageContent {
    Array(Vec<ClaudeContentItem>),
    Text(String),
}

impl ClaudeMessageContent {
    fn items(&self) -> impl Iterator<Item = &ClaudeContentItem> {
        match self {
            ClaudeMessageContent::Array(items) => items.iter(),
            ClaudeMessageContent::Text(_) => [].iter(),
        }
    }

    fn as_text(&self) -> Option<&String> {
        match self {
            ClaudeMessageContent::Text(s) => Some(s),
            _ => None,
        }
    }
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
#[serde(tag = "type")]
pub enum ClaudeContentItem {
    #[serde(rename = "text")]
    Text { text: String },
    #[serde(rename = "thinking")]
    Thinking { thinking: String },
    #[serde(rename = "tool_use")]
    ToolUse {
        id: String,
        #[serde(flatten)]
        tool_data: ClaudeToolData,
    },
    #[serde(rename = "tool_result")]
    ToolResult {
        tool_use_id: String,
        content: serde_json::Value,
        is_error: Option<bool>,
    },
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
#[serde(tag = "type")]
pub enum ClaudeStreamEvent {
    #[serde(rename = "message_start")]
    MessageStart { message: ClaudeMessage },
    #[serde(rename = "content_block_start")]
    ContentBlockStart {
        index: usize,
        content_block: ClaudeContentItem,
    },
    #[serde(rename = "content_block_delta")]
    ContentBlockDelta {
        index: usize,
        delta: ClaudeContentBlockDelta,
    },
    #[serde(rename = "content_block_stop")]
    ContentBlockStop { index: usize },
    #[serde(rename = "message_delta")]
    MessageDelta {
        #[serde(default)]
        delta: Option<ClaudeMessageDelta>,
        #[serde(default)]
        usage: Option<ClaudeUsage>,
    },
    #[serde(rename = "message_stop")]
    MessageStop,
    #[serde(other)]
    Unknown,
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
#[serde(tag = "type")]
pub enum ClaudeContentBlockDelta {
    #[serde(rename = "text_delta")]
    TextDelta { text: String },
    #[serde(rename = "thinking_delta")]
    ThinkingDelta { thinking: String },
    #[serde(other)]
    Unknown,
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq, Default)]
pub struct ClaudeMessageDelta {
    #[serde(default)]
    pub stop_reason: Option<String>,
    #[serde(default)]
    pub stop_sequence: Option<String>,
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq, Default)]
pub struct ClaudeUsage {
    #[serde(default)]
    pub input_tokens: Option<u64>,
    #[serde(default)]
    pub output_tokens: Option<u64>,
    #[serde(default, rename = "cache_creation_input_tokens")]
    pub cache_creation_input_tokens: Option<u64>,
    #[serde(default, rename = "cache_read_input_tokens")]
    pub cache_read_input_tokens: Option<u64>,
    #[serde(default)]
    pub service_tier: Option<String>,
}

/// Per-model usage statistics from result message
#[derive(Deserialize, Serialize, Debug, Clone, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct ClaudeModelUsage {
    #[serde(default)]
    pub context_window: Option<u32>,
}

/// Structured tool data for Claude tools based on real samples
#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
#[serde(tag = "name", content = "input")]
pub enum ClaudeToolData {
    #[serde(rename = "TodoWrite", alias = "todo_write")]
    TodoWrite {
        todos: Vec<ClaudeTodoItem>,
    },
    #[serde(rename = "Task", alias = "task")]
    Task {
        subagent_type: Option<String>,
        description: Option<String>,
        prompt: Option<String>,
    },
    #[serde(rename = "Glob", alias = "glob")]
    Glob {
        #[serde(alias = "filePattern")]
        pattern: String,
        #[serde(default)]
        path: Option<String>,
        #[serde(default)]
        limit: Option<u32>,
    },
    #[serde(rename = "LS", alias = "list_directory", alias = "ls")]
    LS {
        path: String,
    },
    #[serde(rename = "Read", alias = "read")]
    Read {
        #[serde(alias = "path")]
        file_path: String,
    },
    #[serde(rename = "Bash", alias = "bash")]
    Bash {
        #[serde(alias = "cmd", alias = "command_line")]
        command: String,
        #[serde(default)]
        description: Option<String>,
    },
    #[serde(rename = "Grep", alias = "grep")]
    Grep {
        pattern: String,
        #[serde(default)]
        output_mode: Option<String>,
        #[serde(default)]
        path: Option<String>,
    },
    ExitPlanMode {
        plan: String,
    },
    AskUserQuestion {
        #[serde(default)]
        questions: Vec<ClaudeQuestion>,
    },
    #[serde(rename = "Edit", alias = "edit_file")]
    Edit {
        #[serde(alias = "path")]
        file_path: String,
        #[serde(alias = "old_str")]
        old_string: Option<String>,
        #[serde(alias = "new_str")]
        new_string: Option<String>,
    },
    #[serde(rename = "MultiEdit", alias = "multi_edit")]
    MultiEdit {
        #[serde(alias = "path")]
        file_path: String,
        edits: Vec<ClaudeEditItem>,
    },
    #[serde(rename = "Write", alias = "create_file", alias = "write_file")]
    Write {
        #[serde(alias = "path")]
        file_path: String,
        content: String,
    },
    #[serde(rename = "NotebookEdit", alias = "notebook_edit")]
    NotebookEdit {
        notebook_path: String,
        new_source: String,
        edit_mode: String,
        #[serde(default)]
        cell_id: Option<String>,
    },
    #[serde(rename = "WebFetch", alias = "read_web_page")]
    WebFetch {
        url: String,
        #[serde(default)]
        prompt: Option<String>,
    },
    #[serde(rename = "WebSearch", alias = "web_search")]
    WebSearch {
        query: String,
        #[serde(default)]
        num_results: Option<u32>,
    },
    // Amp-only utilities for better UX
    #[serde(rename = "Oracle", alias = "oracle")]
    Oracle {
        #[serde(default)]
        task: Option<String>,
        #[serde(default)]
        files: Option<Vec<String>>,
        #[serde(default)]
        context: Option<String>,
    },
    #[serde(rename = "Mermaid", alias = "mermaid")]
    Mermaid {
        code: String,
    },
    #[serde(rename = "CodebaseSearchAgent", alias = "codebase_search_agent")]
    CodebaseSearchAgent {
        #[serde(default)]
        query: Option<String>,
        #[serde(default)]
        path: Option<String>,
        #[serde(default)]
        include: Option<Vec<String>>,
        #[serde(default)]
        exclude: Option<Vec<String>>,
        #[serde(default)]
        limit: Option<u32>,
    },
    #[serde(rename = "UndoEdit", alias = "undo_edit")]
    UndoEdit {
        #[serde(default, alias = "file_path")]
        path: Option<String>,
        #[serde(default)]
        steps: Option<u32>,
    },
    #[serde(rename = "TodoRead", alias = "todo_read")]
    TodoRead {},
    #[serde(untagged)]
    Unknown {
        #[serde(flatten)]
        data: std::collections::HashMap<String, serde_json::Value>,
    },
}

// Helper structs for parsing tool_result content and generic tool input
#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
struct ClaudeToolResultTextItem {
    text: String,
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
struct ClaudeToolWithInput {
    #[serde(default)]
    input: serde_json::Value,
}

// Amp's claude-compatible Bash tool_result content format
// Example content (often delivered as a JSON string):
//   {"output":"...","exitCode":0}
#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
struct AmpBashResult {
    #[serde(default)]
    output: String,
    #[serde(rename = "exitCode")]
    exit_code: i32,
}

#[derive(Debug, Clone)]
struct ClaudeToolCallInfo {
    entry_index: usize,
    tool_name: String,
    tool_data: ClaudeToolData,
    content: String,
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
pub struct ClaudeQuestionOption {
    pub label: String,
    #[serde(default)]
    pub description: Option<String>,
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
pub struct ClaudeQuestion {
    pub question: String,
    #[serde(default)]
    pub header: Option<String>,
    #[serde(default)]
    pub options: Vec<ClaudeQuestionOption>,
    #[serde(default, rename = "multiSelect")]
    pub multi_select: bool,
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
pub struct ClaudeTodoItem {
    #[serde(default)]
    pub id: Option<String>,
    pub content: String,
    pub status: String,
    #[serde(default)]
    pub priority: Option<String>,
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
pub struct ClaudeEditItem {
    pub old_string: Option<String>,
    pub new_string: Option<String>,
}

impl ClaudeToolData {
    pub fn get_name(&self) -> &str {
        match self {
            ClaudeToolData::TodoWrite { .. } => "TodoWrite",
            ClaudeToolData::Task { .. } => "Task",
            ClaudeToolData::Glob { .. } => "Glob",
            ClaudeToolData::LS { .. } => "LS",
            ClaudeToolData::Read { .. } => "Read",
            ClaudeToolData::Bash { .. } => "Bash",
            ClaudeToolData::Grep { .. } => "Grep",
            ClaudeToolData::ExitPlanMode { .. } => "ExitPlanMode",
            ClaudeToolData::AskUserQuestion { .. } => "AskUserQuestion",
            ClaudeToolData::Edit { .. } => "Edit",
            ClaudeToolData::MultiEdit { .. } => "MultiEdit",
            ClaudeToolData::Write { .. } => "Write",
            ClaudeToolData::NotebookEdit { .. } => "NotebookEdit",
            ClaudeToolData::WebFetch { .. } => "WebFetch",
            ClaudeToolData::WebSearch { .. } => "WebSearch",
            ClaudeToolData::TodoRead { .. } => "TodoRead",
            ClaudeToolData::Oracle { .. } => "Oracle",
            ClaudeToolData::Mermaid { .. } => "Mermaid",
            ClaudeToolData::CodebaseSearchAgent { .. } => "CodebaseSearchAgent",
            ClaudeToolData::UndoEdit { .. } => "UndoEdit",
            ClaudeToolData::Unknown { data } => data
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("unknown"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logs::utils::{EntryIndexProvider, patch::extract_normalized_entry_from_patch};

    /// Captured verbatim from `claude@2.1.219` answering a `list_models` control
    /// request on an OAuth-only install (no `ANTHROPIC_API_KEY`). Trimmed to the
    /// inner `response` payload, and to the fields we read plus one we ignore
    /// (`promoListPrice`) so the parser is exercised against real extra keys.
    const CATALOG_FIXTURE: &str = r#"{
      "models": [
        {
          "value": "default",
          "resolvedModel": "claude-opus-5[1m]",
          "displayName": "Default (recommended)",
          "description": "Use the default model (currently Opus 5 (1M context))",
          "supportsEffort": true,
          "supportedEffortLevels": ["low", "medium", "high", "xhigh", "max"],
          "supportsFastMode": true
        },
        {
          "value": "sonnet",
          "resolvedModel": "claude-sonnet-5",
          "displayName": "Sonnet",
          "description": "Sonnet 5 · Efficient for routine tasks",
          "promoListPrice": "$3/$15",
          "supportsEffort": true,
          "supportedEffortLevels": ["low", "medium", "high", "xhigh", "max"]
        },
        {
          "value": "haiku",
          "resolvedModel": "claude-haiku-4-5-20251001",
          "displayName": "Haiku",
          "description": "Haiku 4.5 · Fastest for quick answers"
        },
        {
          "value": "cc-update-required-1",
          "resolvedModel": "cc-update-required-1",
          "displayName": "Fable 5.1 (disabled)",
          "description": "Update to 2.1.255+ to use Fable 5.1",
          "supportedEffortLevels": ["low", "medium", "high"],
          "disabled": true
        }
      ]
    }"#;

    fn parse_fixture(json: &str) -> Vec<DiscoveredModel> {
        catalog_to_discovered(serde_json::from_str(json).expect("fixture parses"))
    }

    #[test]
    fn parses_the_real_control_channel_catalog() {
        let models = parse_fixture(CATALOG_FIXTURE);
        let ids: Vec<&str> = models.iter().map(|m| m.id.as_str()).collect();
        // `value`, not `resolvedModel`: aliases are what `--model` accepts, and
        // `claude-opus-5[1m]` is not a valid CLI argument.
        assert_eq!(ids, ["default", "sonnet", "haiku"]);

        let default = &models[0];
        assert!(default.is_default);
        assert_eq!(
            default.display_name.as_deref(),
            Some("Default (recommended)")
        );
        assert_eq!(
            default.effort_levels,
            ["low", "medium", "high", "xhigh", "max"]
        );
        // xhigh/max are reported by the CLI and must survive: the old hardcoded
        // list stopped at "high".
        assert!(default.effort_levels.contains(&"xhigh".to_string()));
        assert_eq!(default.default_effort.as_deref(), Some("medium"));
    }

    #[test]
    fn drops_models_gated_behind_a_newer_cli() {
        let models = parse_fixture(CATALOG_FIXTURE);
        assert!(
            !models
                .iter()
                .any(|m| m.id.starts_with("cc-update-required")),
            "disabled entries are not selectable and must not reach the UI"
        );
    }

    #[test]
    fn drops_disabled_entries_without_the_id_prefix() {
        // The flag is the primary signal; don't rely on the placeholder id shape.
        let models = parse_fixture(
            r#"{"models":[{"value":"future-model","disabled":true},{"value":"opus"}]}"#,
        );
        assert_eq!(
            models.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            ["opus"]
        );
    }

    #[test]
    fn models_without_effort_support_get_no_effort_dimension() {
        let models = parse_fixture(CATALOG_FIXTURE);
        let haiku = models.iter().find(|m| m.id == "haiku").expect("haiku");
        assert!(haiku.effort_levels.is_empty());
        assert_eq!(haiku.default_effort, None);
    }

    #[test]
    fn falls_back_to_the_first_effort_level_when_medium_is_absent() {
        let models =
            parse_fixture(r#"{"models":[{"value":"m","supportedEffortLevels":["high","max"]}]}"#);
        assert_eq!(models[0].default_effort.as_deref(), Some("high"));
    }

    #[test]
    fn no_model_is_default_when_the_catalog_omits_the_default_entry() {
        let models = parse_fixture(r#"{"models":[{"value":"opus"},{"value":"sonnet"}]}"#);
        assert!(models.iter().all(|m| !m.is_default));
    }

    #[test]
    fn an_empty_catalog_parses_to_no_models() {
        assert!(parse_fixture(r#"{"models":[]}"#).is_empty());
        assert!(parse_fixture(r#"{}"#).is_empty());
    }

    /// A probe whose CLI fails must fall through to the fallback rather than
    /// erroring, and must not swallow the CLI's explanation. Ignored because it
    /// spawns a helper process.
    ///
    /// `cargo test -p executors --lib live_failing_probe -- --ignored --nocapture`
    #[tokio::test]
    #[ignore = "spawns a helper process"]
    async fn live_failing_probe_falls_through_without_erroring() {
        let executor = ClaudeCode {
            claude_code_router: Some(false),
            plan: None,
            approvals: None,
            model: None,
            dangerously_skip_permissions: None,
            cmd: crate::command::CmdOverrides {
                // Stands in for a logged-out or too-old CLI: writes to stderr,
                // never answers on stdout, exits non-zero.
                base_command_override: Some(
                    "sh -c 'echo \"Invalid API key · Please run /login\" >&2; exit 1' sh"
                        .to_string(),
                ),
                additional_params: None,
                env: None,
            },
            approvals_service: None,
            disable_api_key: None,
        };

        let parts = executor
            .catalog_probe_command()
            .expect("probe command builds");
        let result = fetch_cli_model_catalog(parts, None).await;
        // Ok(None), not Err: the caller must still get to try the REST fallback.
        assert!(
            matches!(result, Ok(None)),
            "expected a clean fall-through, got {result:?}"
        );
    }

    /// Live probe against the pinned CLI. Ignored by default: needs the npx
    /// download and a logged-in install, so it can't run in CI. Run it by hand
    /// when bumping the pinned version, which is when the control-channel shape
    /// is most likely to have moved:
    ///
    /// `cargo test -p executors --lib claude::tests::live -- --ignored --nocapture`
    #[tokio::test]
    #[ignore = "requires network and an authenticated claude CLI"]
    async fn live_catalog_probe_returns_models() {
        let executor = ClaudeCode {
            claude_code_router: Some(false),
            plan: None,
            approvals: None,
            model: None,
            dangerously_skip_permissions: None,
            cmd: crate::command::CmdOverrides {
                base_command_override: None,
                additional_params: None,
                env: None,
            },
            approvals_service: None,
            disable_api_key: None,
        };
        let discovery = executor
            .discover_models()
            .await
            .expect("discovery runs")
            .expect("claude code supports discovery");
        let models = &discovery.models;
        assert!(!models.is_empty());

        for model in models {
            println!(
                "{:<24} effort={:?} default={}",
                model.id, model.effort_levels, model.is_default
            );
        }
        assert!(models.iter().any(|m| m.is_default));
        assert!(models.iter().all(|m| !m.id.is_empty()));
        // Dropped in `catalog_to_discovered`, so they must never reach variants.
        assert!(
            !models
                .iter()
                .any(|m| m.id.starts_with(UPDATE_REQUIRED_PREFIX))
        );

        // Go all the way through variant synthesis: the effort cross-product and the
        // key normalisation are where a new catalogue shape actually bites.
        let variants = crate::model_discovery::expand_variants(
            &CodingAgent::ClaudeCode(executor.clone()),
            models,
        );
        assert!(!variants.is_empty());
        println!("{} models -> {} variants", models.len(), variants.len());

        let mut keys = std::collections::HashSet::new();
        for variant in &variants {
            println!("  {} = {}", variant.key, variant.label);
            assert_eq!(
                variant.key,
                crate::model_discovery::variant_key(&variant.model_id, variant.effort.as_deref()),
                "key must be a fixed point of the load-time normalisation"
            );
            assert!(
                keys.insert(variant.key.clone()),
                "duplicate variant key {} — two models would share one config",
                variant.key
            );
        }
    }

    // -----------------------------------------------------------------------
    // Divergence: the CLI's control-channel response will change shape
    // -----------------------------------------------------------------------

    #[test]
    fn the_shared_real_fixture_parses_the_same_as_the_inline_one() {
        // Guards against the two copies of reality drifting apart: this module's
        // inline fixture and the shared one other tests build on.
        use crate::model_discovery::fixtures::CLAUDE_LIST_MODELS_2_1_219;

        let models = parse_fixture(CLAUDE_LIST_MODELS_2_1_219);
        assert_eq!(
            models.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            ["default", "opus[1m]", "haiku"]
        );
        assert!(models[0].is_default);
        assert!(
            models[2].effort_levels.is_empty(),
            "Haiku reports no effort"
        );
    }

    #[test]
    fn the_currently_pinned_cli_fixture_parses() {
        // The 2.1.219 fixture above is kept as evidence of an older shape; this
        // one is what the pin we actually ship answers with. Both must parse.
        use crate::model_discovery::fixtures::CLAUDE_LIST_MODELS_2_1_311;

        let models = parse_fixture(CLAUDE_LIST_MODELS_2_1_311);
        assert_eq!(
            models.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            ["default", "opus", "claude-fable-5[1m]", "sonnet", "haiku"],
            "the disabled cc-update-required entry is dropped, the rest survive"
        );
        assert!(models[0].is_default);
        assert!(
            !models[4].effort_levels.is_empty(),
            "Haiku reports effort levels on this pin, unlike on 2.1.219"
        );
        assert!(
            !models
                .iter()
                .any(|m| m.id.contains("[1m]") && m.id != "claude-fable-5[1m]"),
            "the opus[1m] entry is gone from this CLI, so OPUS_1_M_* variants stop appearing"
        );
    }

    #[test]
    fn unknown_fields_are_ignored_rather_than_fatal() {
        // Forward compatibility: the CLI adds fields routinely (supportsFastMode,
        // supportsAutoMode, promoListPrice all appeared mid-development). A new
        // one must not cost us the model list.
        let models = parse_fixture(
            r#"{"models":[{"value":"opus","someFutureField":{"nested":[1,2]},
                 "supportedEffortLevels":["high"]}],"catalogVersion":9}"#,
        );
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].id, "opus");
        assert_eq!(models[0].effort_levels, ["high"]);
    }

    #[test]
    fn one_malformed_entry_does_not_lose_the_rest() {
        // The key robustness property. With a strongly-typed Vec<CatalogModel>,
        // the middle entry's numeric `value` would fail the whole response and
        // the user would silently drop to the static list.
        let models = parse_fixture(
            r#"{"models":[
                 {"value":"opus","supportedEffortLevels":["high"]},
                 {"value":12345},
                 {"notValueAtAll":"sonnet"},
                 {"value":"haiku"}
               ]}"#,
        );
        assert_eq!(
            models.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            ["opus", "haiku"],
            "good entries survive; unparseable ones are skipped"
        );
    }

    #[test]
    fn a_wholly_unrecognised_payload_yields_no_models() {
        // Falls through to the REST path and then the static list, which is the
        // correct degradation. The important part is not panicking and not
        // inventing models.
        for payload in [
            r#"{"models":"not-an-array"}"#,
            r#"{"data":[{"id":"opus"}]}"#,
            r#"{}"#,
            r#"{"models":[]}"#,
        ] {
            let parsed: Result<ModelCatalog, _> = serde_json::from_str(payload);
            let models = parsed.map(catalog_to_discovered).unwrap_or_default();
            assert!(
                models.is_empty(),
                "expected no models from {payload}, got {models:?}"
            );
        }
    }

    #[test]
    fn effort_levels_the_cli_env_var_rejects_are_dropped() {
        // The catalog and the CLAUDE_CODE_EFFORT_LEVEL validator are separate
        // code paths in the CLI. If the catalog starts advertising a level the
        // validator doesn't accept, passing it through would silently run at the
        // default effort while LR's UI claimed otherwise.
        let models = parse_fixture(
            r#"{"models":[{"value":"opus",
                 "supportedEffortLevels":["low","ultra","high","turbo"]}]}"#,
        );
        assert_eq!(models[0].effort_levels, ["low", "high"]);
    }

    #[test]
    fn a_model_whose_every_effort_is_unknown_keeps_no_effort_dimension() {
        // Must not vanish: the model is still selectable, just without effort.
        let models =
            parse_fixture(r#"{"models":[{"value":"opus","supportedEffortLevels":["ultra"]}]}"#);
        assert_eq!(models.len(), 1);
        assert!(models[0].effort_levels.is_empty());
        assert_eq!(models[0].default_effort, None);
    }

    #[test]
    fn effort_level_matching_is_case_insensitive() {
        // Cheap insurance: "High" vs "high" is exactly the kind of cosmetic
        // change that would otherwise silently drop every effort level.
        let models = parse_fixture(
            r#"{"models":[{"value":"opus","supportedEffortLevels":["Low","HIGH"]}]}"#,
        );
        assert_eq!(models[0].effort_levels, ["Low", "HIGH"]);
    }

    #[test]
    fn a_disabled_flag_on_a_normal_looking_id_is_still_honoured() {
        // If the gating convention moves away from cc-update-required-* ids, the
        // flag alone has to be enough.
        let models = parse_fixture(
            r#"{"models":[{"value":"claude-fable-6","disabled":true},{"value":"opus"}]}"#,
        );
        assert_eq!(
            models.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            ["opus"]
        );
    }

    #[test]
    fn a_gated_id_without_the_flag_is_still_dropped() {
        // And the converse: if a release stops setting `disabled` but keeps the
        // placeholder id, we must not offer an unselectable model.
        let models = parse_fixture(
            r#"{"models":[{"value":"cc-update-required-2","displayName":"Future (disabled)"},
                 {"value":"opus"}]}"#,
        );
        assert_eq!(
            models.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            ["opus"]
        );
    }

    #[test]
    fn duplicate_entries_survive_parsing_and_are_deduped_downstream() {
        // The parser is not where dedup belongs — expand_variants owns key
        // uniqueness — but the parser must not crash or merge them wrongly.
        let models = parse_fixture(r#"{"models":[{"value":"opus"},{"value":"opus"}]}"#);
        assert_eq!(models.len(), 2);
    }

    #[test]
    fn probe_failure_message_includes_the_cli_explanation() {
        let message = probe_failure_message(
            Some(b"Invalid API key \xc2\xb7 Please run /login"),
            "ended without answering list_models",
        );
        assert_eq!(
            message,
            "Claude Code ended without answering list_models; \
             stderr: Invalid API key · Please run /login"
        );
    }

    #[test]
    fn probe_failure_message_distinguishes_empty_from_undrainable_stderr() {
        assert!(
            probe_failure_message(Some(b"   \n"), "timed out").ends_with("stderr was empty"),
            "an empty pipe and a wedged pipe are different problems"
        );
        assert!(probe_failure_message(None, "timed out").ends_with("stderr could not be drained"));
    }

    #[test]
    fn probe_failure_message_truncates_a_flooding_cli() {
        let flood = "x".repeat(PROBE_STDERR_LOG_LIMIT * 2);
        let message = probe_failure_message(Some(flood.as_bytes()), "failed");
        assert!(message.ends_with(" […]"));
        // Prefix + limit + ellipsis, nowhere near the 4000 chars the CLI emitted.
        assert!(message.len() < PROBE_STDERR_LOG_LIMIT + 100);
    }

    #[test]
    fn probe_command_omits_session_flags_and_persists_nothing() {
        let executor = ClaudeCode {
            claude_code_router: Some(false),
            plan: Some(true),
            approvals: Some(true),
            model: Some("sonnet".to_string()),
            dangerously_skip_permissions: None,
            cmd: crate::command::CmdOverrides {
                base_command_override: None,
                additional_params: None,
                env: None,
            },
            approvals_service: None,
            disable_api_key: None,
        };
        let parts = executor
            .catalog_probe_command()
            .expect("probe command builds");
        let args = format!("{:?}", parts);
        assert!(args.contains("--input-format=stream-json"));
        assert!(args.contains("--output-format=stream-json"));
        // A probe must not leave a transcript behind on every LR startup.
        assert!(args.contains("--no-session-persistence"));
        // Session-only plumbing would make the CLI wait for a prompt, and pinning
        // --model would be circular: we're asking which models exist.
        assert!(!args.contains("--permission-prompt-tool"));
        assert!(!args.contains("--permission-mode"));
        assert!(!args.contains("sonnet"));
    }

    fn patches_to_entries(patches: &[json_patch::Patch]) -> Vec<NormalizedEntry> {
        patches
            .iter()
            .filter_map(|patch| extract_normalized_entry_from_patch(patch).map(|(_, entry)| entry))
            .collect()
    }

    fn normalize_helper(
        processor: &mut ClaudeLogProcessor,
        json: &ClaudeJson,
        worktree: &str,
    ) -> Vec<NormalizedEntry> {
        let provider = EntryIndexProvider::test_new();
        let patches = processor.normalize_entries(json, worktree, &provider);
        patches_to_entries(&patches)
    }

    fn normalize(json: &ClaudeJson, worktree: &str) -> Vec<NormalizedEntry> {
        let mut processor = ClaudeLogProcessor::new();
        normalize_helper(&mut processor, json, worktree)
    }

    #[test]
    fn test_claude_json_parsing() {
        let system_json =
            r#"{"type":"system","subtype":"init","session_id":"abc123","model":"claude-sonnet-4"}"#;
        let parsed: ClaudeJson = serde_json::from_str(system_json).unwrap();

        // System messages no longer extract session_id
        assert_eq!(ClaudeLogProcessor::extract_session_id(&parsed), None);

        let entries = normalize(&parsed, "");
        assert_eq!(entries.len(), 0);

        let assistant_json = r#"
        {"type":"assistant","message":{"type":"message","role":"assistant","model":"claude-sonnet-4-20250514","content":[{"type":"text","text":"Hi! I'm Claude Code."}]}}"#;
        let parsed: ClaudeJson = serde_json::from_str(assistant_json).unwrap();
        let entries = normalize(&parsed, "");

        assert_eq!(entries.len(), 2);
        assert!(matches!(
            entries[0].entry_type,
            NormalizedEntryType::SystemMessage
        ));
        assert_eq!(
            entries[0].content,
            "System initialized with model: claude-sonnet-4-20250514"
        );
    }

    /// Claude Code carries on without a server that failed to start, so the
    /// only sign of a broken LR server is in the init message; it has to reach
    /// the conversation rather than be dropped with the rest of init.
    #[test]
    fn a_failed_lr_mcp_server_is_reported() {
        let json = r#"{"type":"system","subtype":"init","session_id":"abc123","mcp_servers":[{"name":"playwright","status":"connected"},{"name":"vibe_kanban","status":"failed","source":"user"}]}"#;
        let parsed: ClaudeJson = serde_json::from_str(json).unwrap();
        let entries = normalize(&parsed, "");
        assert_eq!(entries.len(), 1, "got {entries:?}");
        assert!(matches!(
            entries[0].entry_type,
            NormalizedEntryType::ErrorMessage { .. }
        ));
        assert!(entries[0].content.contains("did not start"));

        for ok in [
            r#"{"type":"system","subtype":"init","session_id":"abc123","mcp_servers":[{"name":"vibe_kanban","status":"connected","source":"dynamic"}]}"#,
            // Another server failing is the user's business, not LR's.
            r#"{"type":"system","subtype":"init","session_id":"abc123","mcp_servers":[{"name":"playwright","status":"failed"}]}"#,
        ] {
            let parsed: ClaudeJson = serde_json::from_str(ok).unwrap();
            assert!(normalize(&parsed, "").is_empty(), "{ok}");
        }
    }

    #[test]
    fn test_thinking_tokens_system_message_is_suppressed() {
        // The CLI emits this many times per thinking block as a live progress
        // ticker; it must not accumulate as conversation entries.
        let json = r#"{"type":"system","subtype":"thinking_tokens","estimated_tokens":50,"estimated_tokens_delta":50,"session_id":"abc123"}"#;
        let parsed: ClaudeJson = serde_json::from_str(json).unwrap();

        let entries = normalize(&parsed, "");
        assert_eq!(entries.len(), 0);
    }

    #[test]
    fn test_unrecognized_system_subtype_still_surfaces() {
        // Unknown subtypes stay visible (grouped in the UI) so new CLI events
        // aren't silently dropped.
        let json = r#"{"type":"system","subtype":"task_started","task_id":"bzm2cvo3q","session_id":"abc123"}"#;
        let parsed: ClaudeJson = serde_json::from_str(json).unwrap();

        let entries = normalize(&parsed, "");
        assert_eq!(entries.len(), 1);
        assert!(matches!(
            entries[0].entry_type,
            NormalizedEntryType::SystemMessage
        ));
        assert_eq!(entries[0].content, "System: task_started");
    }

    #[test]
    fn test_assistant_message_parsing() {
        let assistant_json = r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"Hello world"}]},"session_id":"abc123"}"#;
        let parsed: ClaudeJson = serde_json::from_str(assistant_json).unwrap();

        let entries = normalize(&parsed, "");
        assert_eq!(entries.len(), 1);
        assert!(matches!(
            entries[0].entry_type,
            NormalizedEntryType::AssistantMessage
        ));
        assert_eq!(entries[0].content, "Hello world");
    }

    #[test]
    fn test_result_message_emits_final_text_if_not_seen() {
        let result_json = r#"{"type":"result","subtype":"success","is_error":false,"duration_ms":6059,"result":"Final result"}"#;
        let parsed: ClaudeJson = serde_json::from_str(result_json).unwrap();

        let entries = normalize(&parsed, "");
        assert_eq!(entries.len(), 1);
        assert!(matches!(
            entries[0].entry_type,
            NormalizedEntryType::AssistantMessage
        ));
        assert_eq!(entries[0].content, "Final result");
    }

    #[test]
    fn test_thinking_content() {
        let thinking_json = r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"thinking","thinking":"Let me think about this..."}]}}"#;
        let parsed: ClaudeJson = serde_json::from_str(thinking_json).unwrap();

        let entries = normalize(&parsed, "");
        assert_eq!(entries.len(), 1);
        assert!(matches!(
            entries[0].entry_type,
            NormalizedEntryType::Thinking
        ));
        assert_eq!(entries[0].content, "Let me think about this...");
    }

    #[test]
    fn test_todo_tool_empty_list() {
        // Test TodoWrite with empty todo list
        let empty_data = ClaudeToolData::TodoWrite { todos: vec![] };

        let action_type =
            ClaudeLogProcessor::extract_action_type(&empty_data, "/tmp/test-worktree");
        let result = ClaudeLogProcessor::generate_concise_content(
            &empty_data,
            &action_type,
            "/tmp/test-worktree",
        );

        assert_eq!(result, "TODO list updated");
    }

    /// The payload shape Claude actually sends, captured from a live
    /// `AskUserQuestion` control request.
    fn ask_user_question_json() -> serde_json::Value {
        serde_json::json!({
            "questions": [{
                "question": "Which authentication approach do you want?",
                "header": "Auth method",
                "multiSelect": false,
                "options": [
                    {"label": "Session cookies", "description": "Server-side sessions"},
                    {"label": "JWT", "description": "Stateless tokens"}
                ]
            }]
        })
    }

    #[test]
    fn test_ask_user_question_parses_into_user_question_action() {
        let tool_data: ClaudeToolData = serde_json::from_value(serde_json::json!({
            "name": "AskUserQuestion",
            "input": ask_user_question_json(),
        }))
        .expect("AskUserQuestion should deserialize");

        assert_eq!(tool_data.get_name(), "AskUserQuestion");

        let action_type = ClaudeLogProcessor::extract_action_type(&tool_data, "/tmp/worktree");
        match action_type {
            ActionType::UserQuestion { questions } => {
                assert_eq!(questions.len(), 1);
                let q = &questions[0];
                assert_eq!(q.header, "Auth method");
                assert_eq!(q.question, "Which authentication approach do you want?");
                assert!(!q.multi_select);
                assert_eq!(q.options.len(), 2);
                assert_eq!(q.options[0].label, "Session cookies");
                assert_eq!(
                    q.options[1].description.as_deref(),
                    Some("Stateless tokens")
                );
            }
            other => panic!("expected UserQuestion, got {other:?}"),
        }
    }

    #[test]
    fn test_batched_questions_are_all_preserved() {
        // Claude may batch several questions into one call. Every question must
        // survive with its own options, or the user cannot answer the later ones.
        let tool_data: ClaudeToolData = serde_json::from_value(serde_json::json!({
            "name": "AskUserQuestion",
            "input": {
                "questions": [
                    {
                        "question": "Which auth?",
                        "header": "Auth method",
                        "multiSelect": false,
                        "options": [{"label": "JWT"}, {"label": "Cookies"}]
                    },
                    {
                        "question": "Which datastores?",
                        "header": "Storage",
                        "multiSelect": true,
                        "options": [{"label": "Postgres"}, {"label": "Redis"}, {"label": "S3"}]
                    }
                ]
            },
        }))
        .expect("batched AskUserQuestion should deserialize");

        let action_type = ClaudeLogProcessor::extract_action_type(&tool_data, "/tmp/worktree");
        let ActionType::UserQuestion { questions } = action_type else {
            panic!("expected UserQuestion, got {action_type:?}");
        };
        assert_eq!(questions.len(), 2);
        assert_eq!(questions[0].header, "Auth method");
        assert!(!questions[0].multi_select);
        assert_eq!(questions[1].header, "Storage");
        assert!(questions[1].multi_select);
        assert_eq!(questions[1].options.len(), 3);
        assert_eq!(questions[1].options[2].label, "S3");
    }

    /// The original bug: LR passed `--disallowedTools=AskUserQuestion` and only
    /// enabled the stdio permission channel in plan/approvals mode, so questions
    /// could never reach the user. Both halves are asserted here because either
    /// one regressing silently breaks question answering entirely.
    #[tokio::test]
    async fn test_question_channel_is_enabled_in_every_mode() {
        for (label, plan, approvals, skip) in [
            ("auto-approve", None, None, Some(true)),
            ("approvals", None, Some(true), None),
            ("plan", Some(true), None, None),
        ] {
            let mut exec = test_executor(plan, approvals);
            exec.dangerously_skip_permissions = skip;
            let args = exec
                .build_command_builder()
                .await
                .expect("builder")
                .build_initial()
                .expect("args")
                .args()
                .to_vec();

            assert!(
                args.iter().any(|a| a == "--permission-prompt-tool=stdio"),
                "{label} mode must enable the stdio permission channel, or \
                 AskUserQuestion runs headlessly and self-answers; got {args:?}"
            );
            assert!(
                !args.iter().any(|a| a.contains("AskUserQuestion")),
                "{label} mode must not disallow AskUserQuestion; got {args:?}"
            );
        }
    }

    /// Builds a ClaudeCode with the given plan/approvals settings and otherwise
    /// default options.
    fn test_executor(plan: Option<bool>, approvals: Option<bool>) -> ClaudeCode {
        ClaudeCode {
            claude_code_router: Some(false),
            plan,
            approvals,
            model: None,
            dangerously_skip_permissions: None,
            cmd: crate::command::CmdOverrides {
                base_command_override: None,
                additional_params: None,
                env: None,
            },
            approvals_service: None,
            disable_api_key: None,
        }
    }

    #[test]
    fn test_ask_user_question_is_hooked_in_every_mode() {
        let executor = test_executor;

        // Auto-approve mode hooks questions and nothing else, so permission
        // behaviour for other tools is unchanged.
        let auto = executor(None, None);
        let hooks = auto.get_hooks(false).expect("hooks");
        let pre_tool_use = hooks["PreToolUse"].as_array().expect("PreToolUse");
        assert_eq!(pre_tool_use.len(), 1);
        assert_eq!(pre_tool_use[0]["matcher"], "^AskUserQuestion$");

        // Plan mode routes questions to approval rather than auto-approving them.
        let plan = executor(Some(true), None);
        let hooks = plan.get_hooks(false).expect("hooks");
        let matchers: Vec<String> = hooks["PreToolUse"]
            .as_array()
            .expect("PreToolUse")
            .iter()
            .map(|h| h["matcher"].as_str().unwrap_or_default().to_string())
            .collect();
        assert!(matchers.iter().any(|m| m.contains("AskUserQuestion")));
        // The auto-approve catch-all must exclude questions, or they get swallowed.
        assert!(
            matchers
                .iter()
                .any(|m| m.starts_with("^(?!") && m.contains("AskUserQuestion"))
        );
    }

    #[test]
    fn test_glob_tool_content_extraction() {
        // Test Glob with pattern and path
        let glob_data = ClaudeToolData::Glob {
            pattern: "**/*.ts".to_string(),
            path: Some("/tmp/test-worktree/src".to_string()),
            limit: None,
        };

        let action_type = ClaudeLogProcessor::extract_action_type(&glob_data, "/tmp/test-worktree");
        let result = ClaudeLogProcessor::generate_concise_content(
            &glob_data,
            &action_type,
            "/tmp/test-worktree",
        );

        assert_eq!(result, "**/*.ts");
    }

    #[test]
    fn test_glob_tool_pattern_only() {
        // Test Glob with pattern only
        let glob_data = ClaudeToolData::Glob {
            pattern: "*.js".to_string(),
            path: None,
            limit: None,
        };

        let action_type = ClaudeLogProcessor::extract_action_type(&glob_data, "/tmp/test-worktree");
        let result = ClaudeLogProcessor::generate_concise_content(
            &glob_data,
            &action_type,
            "/tmp/test-worktree",
        );

        assert_eq!(result, "*.js");
    }

    #[test]
    fn test_ls_tool_content_extraction() {
        // Test LS with path
        let ls_data = ClaudeToolData::LS {
            path: "/tmp/test-worktree/components".to_string(),
        };

        let action_type = ClaudeLogProcessor::extract_action_type(&ls_data, "/tmp/test-worktree");
        let result = ClaudeLogProcessor::generate_concise_content(
            &ls_data,
            &action_type,
            "/tmp/test-worktree",
        );

        assert_eq!(result, "List directory: components");
    }

    #[test]
    fn test_path_relative_conversion() {
        // Test with relative path (should remain unchanged)
        let relative_result = make_path_relative("src/main.rs", "/tmp/test-worktree");
        assert_eq!(relative_result, "src/main.rs");

        // Test with absolute path (should become relative if possible)
        let test_worktree = "/tmp/test-worktree";
        let absolute_path = format!("{test_worktree}/src/main.rs");
        let absolute_result = make_path_relative(&absolute_path, test_worktree);
        assert_eq!(absolute_result, "src/main.rs");
    }

    impl ClaudeCode {
        fn default_for_tests() -> Self {
            ClaudeCode {
                claude_code_router: Some(false),
                plan: None,
                approvals: None,
                model: None,
                dangerously_skip_permissions: None,
                cmd: crate::command::CmdOverrides {
                    base_command_override: None,
                    additional_params: None,
                    env: None,
                },
                approvals_service: None,
                disable_api_key: None,
            }
        }
    }

    #[tokio::test]
    async fn test_streaming_patch_generation() {
        use std::sync::Arc;

        use workspace_utils::msg_store::MsgStore;

        let executor = ClaudeCode {
            claude_code_router: Some(false),
            plan: None,
            approvals: None,
            model: None,
            dangerously_skip_permissions: None,
            cmd: crate::command::CmdOverrides {
                base_command_override: None,
                additional_params: None,
                env: None,
            },
            approvals_service: None,
            disable_api_key: None,
        };
        let msg_store = Arc::new(MsgStore::new());
        let current_dir = std::path::PathBuf::from("/tmp/test-worktree");

        // Push some test messages
        msg_store.push_stdout(
            r#"{"type":"system","subtype":"init","session_id":"test123"}"#.to_string(),
        );
        msg_store.push_stdout(r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"Hello"}]}}"#.to_string());
        msg_store.push_finished();

        // Start normalization (this spawns async task)
        executor.normalize_logs(msg_store.clone(), &current_dir);

        // Give some time for async processing
        tokio::time::sleep(tokio::time::Duration::from_millis(100)).await;

        // Check that the history now contains patch messages
        let history = msg_store.get_history();
        let patch_count = history
            .iter()
            .filter(|msg| matches!(msg, workspace_utils::log_msg::LogMsg::JsonPatch(_)))
            .count();
        assert!(
            patch_count > 0,
            "Expected JsonPatch messages to be generated from streaming processing"
        );
    }

    /// Rebuilding a finished conversation from its stored log: everything is
    /// in the store before normalization starts. Stderr written after the
    /// agent's output must come after it in the conversation — LR's own
    /// "Stopped: no output for 30 minutes" notice is written there, and used
    /// to land at the top of the response, above everything the agent did.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn stderr_keeps_its_place_when_a_finished_log_is_replayed() {
        use std::sync::Arc;

        use workspace_utils::{log_msg::LogMsg, msg_store::MsgStore};

        let msg_store = Arc::new(MsgStore::new());
        for i in 0..2000 {
            msg_store.push_stdout(format!(
                "{{\"type\":\"assistant\",\"message\":{{\"role\":\"assistant\",\"content\":[{{\"type\":\"text\",\"text\":\"step {i}\"}}]}}}}\n"
            ));
        }
        msg_store.push_stderr("Stopped: the agent produced no output for 30 minutes.");
        msg_store.push_finished();

        ClaudeCode::default_for_tests()
            .normalize_logs(msg_store.clone(), &std::path::PathBuf::from("/tmp/wt"));
        tokio::time::sleep(tokio::time::Duration::from_millis(1500)).await;

        // Entry index of every added entry, by kind.
        let mut assistant = Vec::new();
        let mut errors = Vec::new();
        for msg in msg_store.get_history() {
            let LogMsg::JsonPatch(patch) = msg else {
                continue;
            };
            for op in patch.iter() {
                let json_patch::PatchOperation::Add(add) = op else {
                    continue;
                };
                let Some(index) = add
                    .path
                    .as_str()
                    .strip_prefix("/entries/")
                    .and_then(|n| n.parse::<usize>().ok())
                else {
                    continue;
                };
                match add
                    .value
                    .pointer("/content/entry_type/type")
                    .and_then(|t| t.as_str())
                {
                    Some("assistant_message") => assistant.push(index),
                    Some("error_message") => errors.push(index),
                    _ => {}
                }
            }
        }
        assert_eq!(assistant.len(), 2000, "all assistant messages normalized");
        assert_eq!(errors.len(), 1, "the stderr line normalized once");
        let last_assistant = *assistant.iter().max().unwrap();
        assert!(
            errors[0] > last_assistant,
            "stderr entry {} placed before the agent's last message {}",
            errors[0],
            last_assistant
        );
    }

    #[test]
    fn test_session_id_extraction() {
        let system_json = r#"{"type":"system","session_id":"test-session-123"}"#;
        let parsed: ClaudeJson = serde_json::from_str(system_json).unwrap();

        // System messages no longer extract session_id
        assert_eq!(ClaudeLogProcessor::extract_session_id(&parsed), None);

        let tool_use_json =
            r#"{"type":"tool_use","tool_name":"read","input":{},"session_id":"another-session"}"#;
        let parsed_tool: ClaudeJson = serde_json::from_str(tool_use_json).unwrap();

        assert_eq!(
            ClaudeLogProcessor::extract_session_id(&parsed_tool),
            Some("another-session".to_string())
        );
    }

    #[test]
    fn test_amp_tool_aliases_create_file_and_edit_file() {
        // Amp "create_file" should deserialize into Write with alias field "path"
        let assistant_with_create = r#"{
            "type":"assistant",
            "message":{
                "role":"assistant",
                "content":[
                    {"type":"tool_use","id":"t1","name":"create_file","input":{"path":"/tmp/work/src/new.txt","content":"hello"}}
                ]
            }
        }"#;
        let parsed: ClaudeJson = serde_json::from_str(assistant_with_create).unwrap();
        let entries = normalize(&parsed, "/tmp/work");
        assert_eq!(entries.len(), 1);
        match &entries[0].entry_type {
            NormalizedEntryType::ToolUse { action_type, .. } => match action_type {
                ActionType::FileEdit { path, .. } => assert_eq!(path, "src/new.txt"),
                other => panic!("Expected FileEdit, got {other:?}"),
            },
            other => panic!("Expected ToolUse, got {other:?}"),
        }

        // Amp "edit_file" should deserialize into Edit with aliases for path/old_str/new_str
        let assistant_with_edit = r#"{
            "type":"assistant",
            "message":{
                "role":"assistant",
                "content":[
                    {"type":"tool_use","id":"t2","name":"edit_file","input":{"path":"/tmp/work/README.md","old_str":"foo","new_str":"bar"}}
                ]
            }
        }"#;
        let parsed_edit: ClaudeJson = serde_json::from_str(assistant_with_edit).unwrap();
        let entries = normalize(&parsed_edit, "/tmp/work");
        assert_eq!(entries.len(), 1);
        match &entries[0].entry_type {
            NormalizedEntryType::ToolUse { action_type, .. } => match action_type {
                ActionType::FileEdit { path, .. } => assert_eq!(path, "README.md"),
                other => panic!("Expected FileEdit, got {other:?}"),
            },
            other => panic!("Expected ToolUse, got {other:?}"),
        }
    }

    #[test]
    fn test_amp_tool_aliases_oracle_mermaid_codebase_undo() {
        // Oracle with task
        let oracle_json = r#"{
            "type":"assistant",
            "message":{
                "role":"assistant",
                "content":[
                    {"type":"tool_use","id":"t1","name":"oracle","input":{"task":"Assess project status"}}
                ]
            }
        }"#;
        let parsed: ClaudeJson = serde_json::from_str(oracle_json).unwrap();
        let entries = normalize(&parsed, "/tmp/work");
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].content, "Oracle: `Assess project status`");

        // Mermaid with code
        let mermaid_json = r#"{
            "type":"assistant",
            "message":{
                "role":"assistant",
                "content":[
                    {"type":"tool_use","id":"t2","name":"mermaid","input":{"code":"graph TD; A-->B;"}}
                ]
            }
        }"#;
        let parsed: ClaudeJson = serde_json::from_str(mermaid_json).unwrap();
        let entries = normalize(&parsed, "/tmp/work");
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].content, "Mermaid diagram");

        // CodebaseSearchAgent with query
        let csa_json = r#"{
            "type":"assistant",
            "message":{
                "role":"assistant",
                "content":[
                    {"type":"tool_use","id":"t3","name":"codebase_search_agent","input":{"query":"TODO markers"}}
                ]
            }
        }"#;
        let parsed: ClaudeJson = serde_json::from_str(csa_json).unwrap();
        let entries = normalize(&parsed, "/tmp/work");
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].content, "Codebase search: `TODO markers`");

        // UndoEdit shows file path when available
        let undo_json = r#"{
            "type":"assistant",
            "message":{
                "role":"assistant",
                "content":[
                    {"type":"tool_use","id":"t4","name":"undo_edit","input":{"path":"README.md"}}
                ]
            }
        }"#;
        let parsed: ClaudeJson = serde_json::from_str(undo_json).unwrap();
        let entries = normalize(&parsed, "/tmp/work");
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].content, "Undo edit: `README.md`");
    }

    #[test]
    fn test_amp_bash_and_task_content() {
        // Bash with alias field cmd
        let bash_json = r#"{
            "type":"assistant",
            "message":{
                "role":"assistant",
                "content":[
                    {"type":"tool_use","id":"t1","name":"bash","input":{"cmd":"echo hello"}}
                ]
            }
        }"#;
        let parsed: ClaudeJson = serde_json::from_str(bash_json).unwrap();
        let entries = normalize(&parsed, "/tmp/work");
        assert_eq!(entries.len(), 1);
        // Content should display the command
        assert_eq!(entries[0].content, "echo hello");

        // Task content should include description/prompt wrapped in backticks
        let task_json = r#"{
            "type":"assistant",
            "message":{
                "role":"assistant",
                "content":[
                    {"type":"tool_use","id":"t2","name":"task","input":{"subagent_type":"Task","prompt":"Add header to README"}}
                ]
            }
        }"#;
        let parsed: ClaudeJson = serde_json::from_str(task_json).unwrap();
        let entries = normalize(&parsed, "/tmp/work");
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].content, "Task: `Add header to README`");
    }

    #[test]
    fn test_task_description_or_prompt_backticks() {
        // When description present, use it
        let with_desc = r#"{
            "type":"assistant",
            "message":{
                "role":"assistant",
                "content":[
                    {"type":"tool_use","id":"t3","name":"Task","input":{
                        "subagent_type":"Task",
                        "prompt":"Fallback prompt",
                        "description":"Primary description"
                    }}
                ]
            }
        }"#;
        let parsed: ClaudeJson = serde_json::from_str(with_desc).unwrap();
        let entries = normalize(&parsed, "/tmp/work");
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].content, "Task: `Primary description`");

        // When description missing, fall back to prompt
        let no_desc = r#"{
            "type":"assistant",
            "message":{
                "role":"assistant",
                "content":[
                    {"type":"tool_use","id":"t4","name":"Task","input":{
                        "subagent_type":"Task",
                        "prompt":"Only prompt"
                    }}
                ]
            }
        }"#;
        let parsed: ClaudeJson = serde_json::from_str(no_desc).unwrap();
        let entries = normalize(&parsed, "/tmp/work");
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].content, "Task: `Only prompt`");
    }

    #[test]
    fn test_tool_result_parsing_ignored() {
        let tool_result_json = r#"{"type":"tool_result","result":"File content here","is_error":false,"session_id":"test123"}"#;
        let parsed: ClaudeJson = serde_json::from_str(tool_result_json).unwrap();

        // Test session ID extraction from ToolResult still works
        assert_eq!(
            ClaudeLogProcessor::extract_session_id(&parsed),
            Some("test123".to_string())
        );

        // ToolResult messages should be ignored (produce no entries) until proper support is added
        let entries = normalize(&parsed, "");
        assert_eq!(entries.len(), 0);
    }

    #[test]
    fn test_content_item_tool_result_ignored() {
        let assistant_with_tool_result = r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"tool_result","tool_use_id":"tool_123","content":"Operation completed","is_error":false}]}}"#;
        let parsed: ClaudeJson = serde_json::from_str(assistant_with_tool_result).unwrap();

        // ToolResult content items should be ignored (produce no entries) until proper support is added
        let entries = normalize(&parsed, "");
        assert_eq!(entries.len(), 0);
    }

    #[test]
    fn test_requesting_status_suppressed_other_statuses_kept() {
        let requesting =
            r#"{"type":"system","subtype":"status","status":"Requesting","session_id":"abc123"}"#;
        let parsed: ClaudeJson = serde_json::from_str(requesting).unwrap();
        assert_eq!(normalize(&parsed, "").len(), 0);

        let other = r#"{"type":"system","subtype":"status","status":"Compacting conversation","session_id":"abc123"}"#;
        let parsed_other: ClaudeJson = serde_json::from_str(other).unwrap();
        let entries = normalize(&parsed_other, "");
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].content, "Compacting conversation");
    }

    #[test]
    fn test_rate_limit_event_ignored() {
        let rate_limit_json = r#"{"rate_limit_info":{"status":"allowed","resetsAt":1785997200,"rateLimitType":"five_hour","overageStatus":"rejected","isUsingOverage":false},"uuid":"b99ced48-dc04-444e-aaa2-c0cc4b0364f4","session_id":"test123","type":"rate_limit_event"}"#;
        let parsed: ClaudeJson = serde_json::from_str(rate_limit_json).unwrap();

        assert!(matches!(parsed, ClaudeJson::RateLimitEvent { .. }));
        assert_eq!(
            ClaudeLogProcessor::extract_session_id(&parsed),
            Some("test123".to_string())
        );
        assert_eq!(normalize(&parsed, "").len(), 0);
    }

    #[test]
    fn test_unknown_message_produces_no_entries() {
        let unknown_json = r#"{"type":"some_future_event","payload":{"a":1}}"#;
        let parsed: ClaudeJson = serde_json::from_str(unknown_json).unwrap();

        assert!(matches!(parsed, ClaudeJson::Unknown { .. }));
        assert_eq!(normalize(&parsed, "").len(), 0);
    }

    #[test]
    fn test_api_key_source_warning() {
        // Test with ANTHROPIC_API_KEY - should generate warning
        let system_with_env_key = r#"{"type":"system","subtype":"init","apiKeySource":"ANTHROPIC_API_KEY","session_id":"test123"}"#;
        let parsed: ClaudeJson = serde_json::from_str(system_with_env_key).unwrap();
        let entries = normalize(&parsed, "");

        assert_eq!(entries.len(), 1);
        assert!(matches!(
            entries[0].entry_type,
            NormalizedEntryType::ErrorMessage {
                error_type: NormalizedEntryError::Other,
            },
        ));
        assert_eq!(
            entries[0].content,
            "Claude Code + ANTHROPIC_API_KEY detected. Usage will be billed via Anthropic pay-as-you-go instead of your Claude subscription. If this is unintended, please select the `disable_api_key` checkbox in the conding-agent-configurations settings page."
        );

        // Test with managed API key source - should not generate warning
        let system_with_managed_key = r#"{"type":"system","subtype":"init","apiKeySource":"/login managed key","session_id":"test123"}"#;
        let parsed_managed: ClaudeJson = serde_json::from_str(system_with_managed_key).unwrap();
        let entries_managed = normalize(&parsed_managed, "");

        assert_eq!(entries_managed.len(), 0); // No warning for managed key

        // Test with other apiKeySource values - should not generate warning
        let system_other_key = r#"{"type":"system","subtype":"init","apiKeySource":"OTHER_KEY","session_id":"test123"}"#;
        let parsed_other: ClaudeJson = serde_json::from_str(system_other_key).unwrap();
        let entries_other = normalize(&parsed_other, "");

        assert_eq!(entries_other.len(), 0); // No warning for other keys

        // Test with missing apiKeySource - should not generate warning
        let system_no_key = r#"{"type":"system","subtype":"init","session_id":"test123"}"#;
        let parsed_no_key: ClaudeJson = serde_json::from_str(system_no_key).unwrap();
        let entries_no_key = normalize(&parsed_no_key, "");

        assert_eq!(entries_no_key.len(), 0); // No warning when field is missing
    }

    #[test]
    fn test_mixed_content_with_thinking_ignores_tool_result() {
        let complex_assistant_json = r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"thinking","thinking":"I need to read the file first"},{"type":"text","text":"I'll help you with that"},{"type":"tool_result","tool_use_id":"tool_789","content":"Success","is_error":false}]}}"#;
        let parsed: ClaudeJson = serde_json::from_str(complex_assistant_json).unwrap();

        let entries = normalize(&parsed, "");
        // Only thinking and text entries should be processed, tool_result ignored
        assert_eq!(entries.len(), 2);

        // Check thinking entry
        assert!(matches!(
            entries[0].entry_type,
            NormalizedEntryType::Thinking
        ));
        assert_eq!(entries[0].content, "I need to read the file first");

        // Check assistant message
        assert!(matches!(
            entries[1].entry_type,
            NormalizedEntryType::AssistantMessage
        ));
        assert_eq!(entries[1].content, "I'll help you with that");

        // ToolResult entry is ignored - no third entry
    }

    #[test]
    fn test_control_request_with_permission_suggestions() {
        let control_request_json = r#"{"type":"control_request","request_id":"f559d907-b139-475b-addd-79c05591eb99","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"./gradlew :web:testApi","timeout":300000,"description":"Run API tests"},"permission_suggestions":[{"type":"addRules","rules":[{"toolName":"Bash","ruleContent":"./gradlew :web:testApi:"}],"behavior":"allow","destination":"localSettings"}],"tool_use_id":"toolu_014PR3WXsJfiftSCbjcjEbeM"}}"#;
        let parsed: ClaudeJson = serde_json::from_str(control_request_json).unwrap();
        assert!(matches!(parsed, ClaudeJson::ControlRequest { .. }));
    }
}

#[cfg(test)]
mod wire_format_tests {
    use super::*;

    #[test]
    fn real_tool_use_content_block_normalizes_to_user_question() {
        // Verbatim tool_use content block captured from the LR execution log,
        // including the `caller` field the CLI adds.
        let raw = r#"{"type":"tool_use","id":"toolu_013xxCXyTaghk3fPUynTguqG","name":"AskUserQuestion","input":{"questions":[{"question":"Which executor should I wire up next?","header":"Next executor","multiSelect":false,"options":[{"label":"OpenCode","description":"d1"},{"label":"ACP agents","description":"d2"}]}]},"caller":{"type":"direct"}}"#;
        let item: ClaudeContentItem =
            serde_json::from_str(raw).expect("content block should deserialize");
        let ClaudeContentItem::ToolUse { tool_data, .. } = &item else {
            panic!("expected ToolUse, got {item:?}");
        };
        println!("get_name = {}", tool_data.get_name());
        let action = ClaudeLogProcessor::extract_action_type(tool_data, "/tmp/wt");
        println!("action = {action:?}");
        assert!(
            matches!(action, ActionType::UserQuestion { .. }),
            "expected UserQuestion, got {action:?}"
        );
    }
}

/// Real sessions recorded from the pinned CLI by `crate::recording`, replayed
/// through the normalizer. Re-record when the pin moves.
#[cfg(test)]
mod recorded_sessions {
    use std::path::Path;

    use super::*;
    use crate::logs::{
        CommandExitStatus, CommandRunResult,
        utils::test_support::{NormalizedRun, run_normalizer},
    };

    async fn replay(fixture: &str) -> NormalizedRun {
        let executor: ClaudeCode = serde_json::from_value(serde_json::json!({})).unwrap();
        let lines: Vec<&str> = fixture.lines().collect();
        run_normalizer(&lines, |store| {
            executor.normalize_logs(store, Path::new(crate::recording::WT))
        })
        .await
    }

    /// An expired login: the CLI starts, then answers the prompt with a
    /// `<synthetic>` assistant message carrying `error: authentication_failed`
    /// and a `result` repeating it. That is one setup-required error (which
    /// is what makes the UI offer to set the agent up), not a reply from a
    /// model called `<synthetic>`.
    #[tokio::test]
    async fn an_expired_login_is_one_setup_required_error() {
        let run = replay(include_str!("claude/fixtures/auth_expired.jsonl")).await;
        assert_eq!(run.session_ids.len(), 1);
        assert!(run.of_type("assistant_message").is_empty());
        assert!(
            run.of_type("system_message")
                .iter()
                .all(|e| !e.content.contains("<synthetic>"))
        );
        let errors = run.of_type("error_message");
        assert_eq!(errors.len(), 1);
        assert_eq!(
            errors[0].content,
            "Failed to authenticate: OAuth session expired and could not be refreshed"
        );
        assert!(matches!(
            errors[0].entry_type,
            NormalizedEntryType::ErrorMessage {
                error_type: NormalizedEntryError::SetupRequired
            }
        ));
    }

    const TOOLS: &str = include_str!("claude/fixtures/tools.jsonl");
    const FOLLOW_UP: &str = include_str!("claude/fixtures/follow_up.jsonl");
    const QUESTION: &str = include_str!("claude/fixtures/question.jsonl");

    fn tool_uses(run: &NormalizedRun) -> Vec<(&str, &ActionType, &ToolStatus)> {
        run.entries
            .iter()
            .filter_map(|e| match &e.entry_type {
                NormalizedEntryType::ToolUse {
                    tool_name,
                    action_type,
                    status,
                } => Some((tool_name.as_str(), action_type, status)),
                _ => None,
            })
            .collect()
    }

    fn commands(run: &NormalizedRun) -> Vec<(&str, &CommandRunResult, &ToolStatus)> {
        tool_uses(run)
            .into_iter()
            .filter_map(|(_, action, status)| match action {
                ActionType::CommandRun {
                    command,
                    result: Some(result),
                } => Some((command.as_str(), result, status)),
                _ => None,
            })
            .collect()
    }

    /// What the prompt asked for, checked by effect rather than by the
    /// model's choice of tool: CLI 2.1.311 has no Grep, Glob or TodoWrite, so
    /// searching and listing go through Bash.
    #[tokio::test]
    async fn a_real_session_shows_reads_edits_and_commands() {
        let run = replay(TOOLS).await;
        assert_eq!(run.session_ids.len(), 1);
        let tools = tool_uses(&run);

        assert!(
            tools.iter().any(
                |(_, a, _)| matches!(a, ActionType::FileRead { path } if path == "src/calc.py")
            ),
            "{tools:#?}"
        );
        let edit = tools
            .iter()
            .find_map(|(name, a, _)| match a {
                ActionType::FileEdit { path, changes } if *name == "Edit" => Some((path, changes)),
                _ => None,
            })
            .expect("an edit");
        assert_eq!(edit.0, "src/calc.py");
        assert!(
            matches!(edit.1.as_slice(), [FileChange::Edit { unified_diff, .. }] if unified_diff.contains("+def mul(a, b):"))
        );
        assert!(tools.iter().any(|(name, a, _)| *name == "Write"
            && matches!(a, ActionType::FileEdit { path, changes } if path == "NOTES.md"
                && matches!(changes.as_slice(), [FileChange::Write { content }] if content.trim() == "recorded"))));

        let commands = commands(&run);
        let (_, ok, ok_status) = commands
            .iter()
            .find(|(c, ..)| c.contains("calc.mul(6, 7)"))
            .expect("the python command");
        assert_eq!(ok.output.as_deref().map(str::trim), Some("42"));
        assert_eq!(**ok_status, ToolStatus::Success);
        let (_, failed, failed_status) = commands
            .iter()
            .find(|(c, ..)| *c == "ls does-not-exist")
            .expect("the failing command");
        assert!(matches!(
            failed.exit_status,
            Some(CommandExitStatus::Success { success: false })
        ));
        assert!(
            failed
                .output
                .as_deref()
                .unwrap()
                .contains("No such file or directory")
        );
        assert_eq!(**failed_status, ToolStatus::Failed);

        let replies = run.of_type("assistant_message");
        assert!(replies.last().unwrap().content.contains("mul"));
        assert_eq!(run.of_type("system_message").len(), 1);
        assert!(run.of_type("error_message").is_empty());
    }

    /// Haiku 5.5's thinking arrives hidden: an empty block with only a
    /// signature, streamed as empty deltas. It must not become empty rows.
    #[tokio::test]
    async fn hidden_thinking_adds_no_entries() {
        assert!(TOOLS.contains(r#""thinking":"","signature":"#));
        for fixture in [TOOLS, FOLLOW_UP, QUESTION] {
            let run = replay(fixture).await;
            for (i, versions) in &run.versions {
                for entry in versions {
                    assert!(
                        !matches!(entry.entry_type, NormalizedEntryType::Thinking)
                            || !entry.content.trim().is_empty(),
                        "empty thinking at {i}"
                    );
                }
            }
        }
    }

    /// `--resume` continues the same session; the history Claude replays is
    /// not shown again.
    #[tokio::test]
    async fn a_follow_up_resumes_the_session_and_shows_only_new_work() {
        let first = replay(TOOLS).await;
        let run = replay(FOLLOW_UP).await;
        assert_eq!(run.session_ids, first.session_ids);
        let tools = tool_uses(&run);
        assert_eq!(tools.len(), 1, "{tools:#?}");
        assert!(matches!(
            tools[0].1,
            ActionType::FileEdit { path, changes } if path == "src/calc.py"
                && matches!(changes.as_slice(), [FileChange::Edit { unified_diff, .. }] if unified_diff.contains("+def subtract(a, b):"))
        ));
        assert!(run.of_type("user_message").is_empty());
    }

    /// The agent asks with `AskUserQuestion`; the answer goes back through
    /// the control channel and is saved in the log. Replaying the log (as a
    /// finished run is, on reload) must show the question as answered.
    #[tokio::test]
    async fn a_real_question_replays_as_answered() {
        let run = replay(QUESTION).await;
        let tools = tool_uses(&run);
        assert_eq!(tools.len(), 1, "{tools:#?}");
        let (name, action, status) = tools[0];
        assert_eq!(name, "AskUserQuestion");
        let ActionType::UserQuestion { questions } = action else {
            panic!("not a question: {action:?}");
        };
        assert_eq!(questions.len(), 1);
        let labels: Vec<&str> = questions[0]
            .options
            .iter()
            .map(|o| o.label.as_str())
            .collect();
        assert_eq!(labels, ["No", "Yes"]);
        assert!(
            matches!(status, ToolStatus::Answered { answer } if answer.contains("No")),
            "{status:?}"
        );
        let reply = &run.of_type("assistant_message").last().unwrap().content;
        assert!(reply.contains("No"), "{reply}");
        assert!(run.of_type("error_message").is_empty());
    }
}
