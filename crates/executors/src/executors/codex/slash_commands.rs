use std::path::Path;

use codex_app_server_protocol::JSONRPCNotification;
use codex_core::{
    AuthManager, RolloutRecorder, ThreadManager,
    config::{Config, ConfigOverrides},
    protocol::{
        AgentMessageEvent, ErrorEvent, Event, EventMsg, Op as CoreOp, RolloutItem, SessionSource,
        TokenUsageInfo, TurnContextItem,
    },
};
use codex_protocol::{
    config_types::SandboxMode as CodexSandboxMode, protocol::AskForApproval as CodexAskForApproval,
};
use serde_json::json;

use super::{
    AskForApproval, Codex, SandboxMode,
    client::{AppServerClient, LogWriter},
    session::SessionHandler,
};
use crate::{
    env::ExecutionEnv,
    executors::{
        ExecutorError, ExecutorExitResult, SpawnedChild,
        utils::{SlashCommandCall, parse_slash_command},
    },
    stdout_dup::spawn_local_output_process,
};

const CODEX_INIT_PROMPT: &str = include_str!("init_prompt.md");
const DEFAULT_PROJECT_DOC_FILENAME: &str = "AGENTS.md";

#[derive(Debug, Clone)]
pub enum CodexSlashCommand {
    Init,
    Compact { instructions: Option<String> },
    Status,
    Mcp,
}

impl CodexSlashCommand {
    pub fn parse(prompt: &str) -> Option<Self> {
        let cmd: SlashCommandCall<'_> = parse_slash_command(prompt)?;
        match cmd.name.as_str() {
            "init" => Some(Self::Init),
            "compact" => Some(Self::Compact {
                instructions: if cmd.arguments.is_empty() {
                    None
                } else {
                    Some(cmd.arguments.to_string())
                },
            }),
            "status" => Some(Self::Status),
            "mcp" => Some(Self::Mcp),
            _ => None,
        }
    }
}

impl Codex {
    pub async fn spawn_slash_command(
        &self,
        current_dir: &Path,
        prompt: &str,
        session_id: Option<&str>,
        env: &ExecutionEnv,
    ) -> Result<SpawnedChild, ExecutorError> {
        if let Some(command) = CodexSlashCommand::parse(prompt) {
            return match command {
                CodexSlashCommand::Init => {
                    let init_target = current_dir.join(DEFAULT_PROJECT_DOC_FILENAME);
                    if init_target.exists() {
                        let message = format!(
                            "`{DEFAULT_PROJECT_DOC_FILENAME}` already exists. Skipping `/init` to avoid overwriting it."
                        );
                        self.return_static_reply(current_dir, Ok(message)).await
                    } else {
                        self.spawn_agent_with_prompt(
                            current_dir,
                            CODEX_INIT_PROMPT,
                            session_id,
                            env,
                        )
                        .await
                    }
                }
                CodexSlashCommand::Compact { instructions } => match session_id {
                    Some(session_id) => {
                        self.perform_compact(current_dir, session_id, instructions, env)
                            .await
                    }
                    None => {
                        self.return_static_reply(
                            current_dir,
                            Ok("_No active session to compact._".to_string()),
                        )
                        .await
                    }
                },
                CodexSlashCommand::Status => {
                    self.return_static_reply(
                        current_dir,
                        self.build_status_message(session_id)
                            .await
                            .map_err(|err| format!("Status unavailable: {err}")),
                    )
                    .await
                }
                CodexSlashCommand::Mcp => {
                    self.handle_app_server_slash_command(current_dir, command, env)
                        .await
                }
            };
        }

        self.spawn_agent_with_prompt(current_dir, prompt, session_id, env)
            .await
    }

    async fn spawn_agent_with_prompt(
        &self,
        current_dir: &Path,
        prompt: &str,
        session_id: Option<&str>,
        env: &ExecutionEnv,
    ) -> Result<SpawnedChild, ExecutorError> {
        let command_parts = match session_id {
            Some(_) => self.build_command_builder()?.build_follow_up(&[])?,
            None => self.build_command_builder()?.build_initial()?,
        };
        let prompt = prompt.to_string();
        let action = super::CodexSessionAction::Chat { prompt };
        self.spawn_inner(current_dir, command_parts, action, session_id, env)
            .await
    }

    async fn perform_compact(
        &self,
        current_dir: &Path,
        session_id: &str,
        instructions: Option<String>,
        _env: &ExecutionEnv,
    ) -> Result<SpawnedChild, ExecutorError> {
        let (mut spawned, writer) = spawn_local_output_process()?;
        let log_writer = LogWriter::new(writer);
        let (exit_signal_tx, exit_signal_rx) = tokio::sync::oneshot::channel();

        let codex = self.clone();
        let session_id = session_id.to_string();
        let current_dir = current_dir.to_path_buf();
        tokio::spawn(async move {
            let result = codex
                .compact_inner(&current_dir, &session_id, instructions, &log_writer)
                .await;
            let exit_result = match result {
                Ok(()) => ExecutorExitResult::Success,
                Err(err) => {
                    let message = format!("Compact failed: {err}");
                    let _ = codex
                        .log_event(
                            &log_writer,
                            EventMsg::Error(ErrorEvent {
                                message,
                                codex_error_info: None,
                            }),
                        )
                        .await;
                    ExecutorExitResult::Failure
                }
            };
            let _ = exit_signal_tx.send(exit_result);
        });

        spawned.exit_signal = Some(exit_signal_rx);
        Ok(spawned)
    }

    async fn compact_inner(
        &self,
        current_dir: &Path,
        session_id: &str,
        instructions: Option<String>,
        log_writer: &LogWriter,
    ) -> Result<(), ExecutorError> {
        let rollout_path = SessionHandler::find_rollout_file_path(session_id)
            .map_err(|err| ExecutorError::Io(std::io::Error::other(err.to_string())))?;
        let config = self.build_core_config(current_dir, instructions).await?;
        let auth_manager = AuthManager::shared(
            config.codex_home.clone(),
            true,
            config.cli_auth_credentials_store_mode,
        );
        let thread_manager = ThreadManager::new(
            config.codex_home.clone(),
            auth_manager.clone(),
            SessionSource::Exec,
        );
        let new_thread = thread_manager
            .resume_thread_from_rollout(config, rollout_path, auth_manager)
            .await
            .map_err(|err| ExecutorError::Io(std::io::Error::other(err.to_string())))?;
        let thread = new_thread.thread;
        thread
            .submit(CoreOp::Compact)
            .await
            .map_err(|err| ExecutorError::Io(std::io::Error::other(err.to_string())))?;

        loop {
            let event: Event = thread
                .next_event()
                .await
                .map_err(|err| ExecutorError::Io(std::io::Error::other(err.to_string())))?;
            self.log_event(log_writer, event.msg.clone()).await?;
            if matches!(event.msg, EventMsg::TurnComplete(_)) {
                break;
            }
        }

        let _ = thread.submit(CoreOp::Shutdown).await;
        while let Ok(event) = thread.next_event().await {
            if matches!(event.msg, EventMsg::ShutdownComplete) {
                break;
            }
        }

        Ok(())
    }

    // Handle slash commands that require interaction with the app server
    async fn handle_app_server_slash_command(
        &self,
        current_dir: &Path,
        command: CodexSlashCommand,
        env: &ExecutionEnv,
    ) -> Result<SpawnedChild, ExecutorError> {
        let command_parts = self.build_command_builder()?.build_initial()?;

        self.spawn_app_server(
            current_dir,
            command_parts,
            env,
            move |client, exit_signal_tx| async move {
                match command {
                    CodexSlashCommand::Mcp => {
                        let message = fetch_mcp_status_message(&client).await?;
                        log_event_raw(client.log_writer(), message).await?;
                    }
                    _ => {
                        return Err(ExecutorError::Io(std::io::Error::other(
                            "Unsupported Codex slash command",
                        )));
                    }
                }

                // singal completion because the app server doesn't produce codex/event/task_complete for these API calls
                exit_signal_tx
                    .send_exit_signal(ExecutorExitResult::Success)
                    .await;

                Ok(())
            },
        )
        .await
    }

    pub async fn return_static_reply(
        &self,
        current_dir: &Path,
        message: Result<String, String>,
    ) -> Result<SpawnedChild, ExecutorError> {
        self.spawn_static_reply_helper(
            current_dir,
            vec![match message {
                Ok(message) => EventMsg::AgentMessage(AgentMessageEvent { message }),
                Err(message) => EventMsg::Error(ErrorEvent {
                    message,
                    codex_error_info: None,
                }),
            }],
        )
        .await
    }

    // Helper to spawn a process whose sole purpose is to channel back a static reply
    pub async fn spawn_static_reply_helper(
        &self,
        _current_dir: &Path,
        events: Vec<EventMsg>,
    ) -> Result<SpawnedChild, ExecutorError> {
        let (mut spawned, writer) = spawn_local_output_process()?;
        let log_writer = LogWriter::new(writer);
        let (exit_signal_tx, exit_signal_rx) = tokio::sync::oneshot::channel();

        tokio::spawn(async move {
            let mut exit_result = ExecutorExitResult::Success;
            for event in events {
                if let Err(err) = log_event_notification(&log_writer, event).await {
                    tracing::error!("Failed to emit slash command output: {err}");
                    exit_result = ExecutorExitResult::Failure;
                    break;
                }
            }
            let _ = exit_signal_tx.send(exit_result);
        });

        spawned.exit_signal = Some(exit_signal_rx);
        Ok(spawned)
    }

    pub async fn build_core_config(
        &self,
        current_dir: &Path,
        compact_prompt_override: Option<String>,
    ) -> Result<Config, ExecutorError> {
        let approval_policy = match self.ask_for_approval.as_ref() {
            Some(policy) => Some(Self::map_ask_for_approval(policy)),
            None if matches!(self.sandbox.as_ref(), None | Some(SandboxMode::Auto)) => {
                Some(CodexAskForApproval::OnRequest)
            }
            None => None,
        };
        let sandbox_mode = match self.sandbox.as_ref() {
            None | Some(SandboxMode::Auto) => Some(CodexSandboxMode::WorkspaceWrite),
            Some(SandboxMode::ReadOnly) => Some(CodexSandboxMode::ReadOnly),
            Some(SandboxMode::WorkspaceWrite) => Some(CodexSandboxMode::WorkspaceWrite),
            Some(SandboxMode::DangerFullAccess) => Some(CodexSandboxMode::DangerFullAccess),
        };

        let overrides = ConfigOverrides {
            cwd: Some(current_dir.to_path_buf()),
            model: self.model.clone(),
            model_provider: self.model_provider.clone(),
            config_profile: self.profile.clone(),
            approval_policy,
            sandbox_mode,
            base_instructions: self.base_instructions.clone(),
            developer_instructions: self.developer_instructions.clone(),
            compact_prompt: compact_prompt_override.or_else(|| self.compact_prompt.clone()),
            include_apply_patch_tool: self.include_apply_patch_tool,
            ..Default::default()
        };

        Config::load_with_cli_overrides_and_harness_overrides(Vec::new(), overrides)
            .await
            .map_err(|err| ExecutorError::Io(std::io::Error::other(err.to_string())))
    }

    async fn build_status_message(
        &self,
        session_id: Option<&str>,
    ) -> Result<String, ExecutorError> {
        let mut model = self.model.clone();
        let mut approval_policy = self
            .ask_for_approval
            .as_ref()
            .map(|policy| policy.as_ref().to_string());
        let mut sandbox = self.sandbox.as_ref().map(|mode| mode.as_ref().to_string());
        let mut reasoning = None;
        let mut token_usage = None;

        if let Some(session_id) = session_id {
            let items = Self::load_rollout_items(session_id).await?;
            if let Some(context) = Self::latest_turn_context(&items) {
                model = Some(context.model);
                approval_policy = Some(context.approval_policy.to_string());
                sandbox = Some(context.sandbox_policy.to_string());
                reasoning = Some(format!(
                    "effort: {} summary: {}",
                    context
                        .effort
                        .map(|effort| effort.to_string())
                        .unwrap_or_else(|| "default".to_string()),
                    context.summary
                ));
            }
            token_usage = Self::latest_token_usage(&items);
        }

        let mut lines = Vec::new();
        lines.push("# Session Status\n".to_string());

        // Configuration section
        lines.push("## Configuration".to_string());
        lines.push(format!(
            "- **Model**: `{}`",
            model.unwrap_or_else(|| "unknown".to_string())
        ));
        if let Some(approval_policy) = approval_policy {
            lines.push(format!("- **Approvals**: `{approval_policy}`"));
        }
        if let Some(sandbox) = sandbox {
            lines.push(format!("- **Sandbox**: `{sandbox}`"));
        }
        if let Some(reasoning) = reasoning {
            lines.push(format!("- **Reasoning**: {reasoning}"));
        }

        // Token usage section
        lines.push("\n## Token Usage".to_string());
        if let Some(token_usage) = token_usage {
            lines.extend(Self::format_token_usage(&token_usage));
        } else {
            lines.push("_Token usage unavailable_".to_string());
        }

        Ok(lines.join("\n"))
    }

    async fn load_rollout_items(session_id: &str) -> Result<Vec<RolloutItem>, ExecutorError> {
        let rollout_path = SessionHandler::find_rollout_file_path(session_id)
            .map_err(|err| ExecutorError::Io(std::io::Error::other(err.to_string())))?;
        let history = RolloutRecorder::get_rollout_history(&rollout_path)
            .await
            .map_err(|err| ExecutorError::Io(std::io::Error::other(err.to_string())))?;
        Ok(history.get_rollout_items())
    }

    fn latest_turn_context(items: &[RolloutItem]) -> Option<TurnContextItem> {
        items.iter().rev().find_map(|item| match item {
            RolloutItem::TurnContext(context) => Some(context.clone()),
            _ => None,
        })
    }

    fn latest_token_usage(items: &[RolloutItem]) -> Option<TokenUsageInfo> {
        items.iter().rev().find_map(|item| match item {
            RolloutItem::EventMsg(EventMsg::TokenCount(payload)) => payload.info.clone(),
            _ => None,
        })
    }

    fn format_token_usage(info: &TokenUsageInfo) -> Vec<String> {
        let total = &info.total_token_usage;
        let last = &info.last_token_usage;
        let mut lines = Vec::new();

        // Total tokens
        lines.push(format!("**Total**: `{}`", total.total_tokens));
        lines.push(format!(
            "  - Input: `{}` | Output: `{}` | Reasoning: `{}` | Cached: `{}`",
            total.input_tokens,
            total.output_tokens,
            total.reasoning_output_tokens,
            total.cached_input_tokens,
        ));

        // Last turn tokens
        lines.push(format!("\n**Last Turn**: `{}`", last.total_tokens));
        lines.push(format!(
            "  - Input: `{}` | Output: `{}` | Reasoning: `{}` | Cached: `{}`",
            last.input_tokens,
            last.output_tokens,
            last.reasoning_output_tokens,
            last.cached_input_tokens,
        ));

        // Context window
        if let Some(window) = info.model_context_window {
            lines.push(format!("\n**Context Window**: `{window}`"));
        }

        lines
    }

    fn map_ask_for_approval(value: &AskForApproval) -> CodexAskForApproval {
        match value {
            AskForApproval::UnlessTrusted => CodexAskForApproval::UnlessTrusted,
            AskForApproval::OnFailure => CodexAskForApproval::OnFailure,
            AskForApproval::OnRequest => CodexAskForApproval::OnRequest,
            AskForApproval::Never => CodexAskForApproval::Never,
        }
    }

    pub async fn log_event(
        &self,
        log_writer: &LogWriter,
        event: EventMsg,
    ) -> Result<(), ExecutorError> {
        log_event_notification(log_writer, event).await
    }
}

pub async fn log_event_notification(
    log_writer: &LogWriter,
    event: EventMsg,
) -> Result<(), ExecutorError> {
    let event = match event {
        EventMsg::SessionConfigured(mut configured) => {
            configured.initial_messages = None;
            EventMsg::SessionConfigured(configured)
        }
        other => other,
    };
    let notification = JSONRPCNotification {
        method: "codex/event".to_string(),
        params: Some(json!({ "msg": event })),
    };
    let raw = serde_json::to_string(&notification)
        .map_err(|err| ExecutorError::Io(std::io::Error::other(err.to_string())))?;
    log_writer.log_raw(&raw).await
}

pub async fn log_event_raw(log_writer: &LogWriter, message: String) -> Result<(), ExecutorError> {
    log_event_notification(
        log_writer,
        EventMsg::AgentMessage(AgentMessageEvent { message }),
    )
    .await
}

async fn fetch_mcp_status_message(client: &AppServerClient) -> Result<String, ExecutorError> {
    let mut cursor = None;
    let mut servers = Vec::new();
    loop {
        let response = client.list_mcp_server_status(cursor).await?;
        servers.extend(response.data);
        cursor = response.next_cursor;
        if cursor.is_none() {
            break;
        }
    }
    Ok(format_mcp_status(&servers))
}

fn format_mcp_status(servers: &[codex_app_server_protocol::McpServerStatus]) -> String {
    if servers.is_empty() {
        return "_No MCP servers configured._".to_string();
    }
    let mut lines = vec![format!("# MCP Servers ({})\n", servers.len())];
    for server in servers {
        let auth = format_mcp_auth_status(&server.auth_status);
        lines.push(format!("## {}", server.name));
        lines.push(format!("- **Auth**: `{auth}`"));

        let mut tools: Vec<String> = server.tools.keys().cloned().collect();
        tools.sort();
        if tools.is_empty() {
            lines.push("- **Tools**: _none_".to_string());
        } else {
            lines.push(format!("- **Tools**: `{}`", tools.join("`, `")));
        }

        if !server.resources.is_empty() {
            let mut names: Vec<String> = server
                .resources
                .iter()
                .map(|res| res.name.clone())
                .collect();
            names.sort();
            lines.push(format!("- **Resources**: `{}`", names.join("`, `")));
        }

        if !server.resource_templates.is_empty() {
            let mut names: Vec<String> = server
                .resource_templates
                .iter()
                .map(|template| template.name.clone())
                .collect();
            names.sort();
            lines.push(format!(
                "- **Resource Templates**: `{}`",
                names.join("`, `")
            ));
        }

        lines.push(String::new()); // Empty line between servers
    }
    lines.join("\n")
}

fn format_mcp_auth_status(status: &codex_app_server_protocol::McpAuthStatus) -> &'static str {
    match status {
        codex_app_server_protocol::McpAuthStatus::Unsupported => "unsupported",
        codex_app_server_protocol::McpAuthStatus::NotLoggedIn => "not logged in",
        codex_app_server_protocol::McpAuthStatus::BearerToken => "bearer token",
        codex_app_server_protocol::McpAuthStatus::OAuth => "oauth",
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use codex_app_server_protocol::{McpAuthStatus, McpServerStatus};
    use codex_core::protocol::{SessionConfiguredEvent, TokenCountEvent};
    use serde_json::Value;
    use tokio::io::AsyncReadExt;

    use super::*;
    use crate::logs::{
        NormalizedEntryType,
        utils::test_support::{entry_kind, run_normalizer},
    };

    #[test]
    fn parse_recognizes_codex_commands() {
        let cases: &[(&str, Option<&str>)] = &[
            ("/init", Some("Init")),
            ("  /INIT  ", Some("Init")),
            ("/status", Some("Status")),
            ("/mcp", Some("Mcp")),
            ("/compact", Some("Compact(None)")),
            ("/compact   ", Some("Compact(None)")),
            ("/compact x", Some("Compact(x)")),
            (
                "/compact keep the API notes\nand tests",
                Some("Compact(keep the API notes\nand tests)"),
            ),
            ("/review", None),
            ("/unknown arg", None),
            ("init", None),
            ("please /init", None),
            ("/", None),
            ("/ init", None),
            ("", None),
        ];
        for (prompt, expected) in cases {
            let got = CodexSlashCommand::parse(prompt).map(|cmd| match cmd {
                CodexSlashCommand::Init => "Init".to_string(),
                CodexSlashCommand::Status => "Status".to_string(),
                CodexSlashCommand::Mcp => "Mcp".to_string(),
                CodexSlashCommand::Compact { instructions: None } => "Compact(None)".to_string(),
                CodexSlashCommand::Compact {
                    instructions: Some(i),
                } => format!("Compact({i})"),
            });
            assert_eq!(got.as_deref(), *expected, "prompt {prompt:?}");
        }
    }

    fn server(name: &str, auth_status: McpAuthStatus, with_extras: bool) -> McpServerStatus {
        let mut tools = std::collections::HashMap::new();
        if with_extras {
            for tool in ["zeta", "alpha"] {
                tools.insert(
                    tool.to_string(),
                    serde_json::from_value(serde_json::json!({
                        "name": tool,
                        "inputSchema": { "type": "object" }
                    }))
                    .unwrap(),
                );
            }
        }
        let resources = if with_extras {
            vec![
                serde_json::from_value(serde_json::json!({ "name": "readme", "uri": "file:///r" }))
                    .unwrap(),
                serde_json::from_value(serde_json::json!({ "name": "docs", "uri": "file:///d" }))
                    .unwrap(),
            ]
        } else {
            vec![]
        };
        let resource_templates = if with_extras {
            vec![
                serde_json::from_value(
                    serde_json::json!({ "name": "issue", "uriTemplate": "gh://{id}" }),
                )
                .unwrap(),
            ]
        } else {
            vec![]
        };
        McpServerStatus {
            name: name.to_string(),
            tools,
            resources,
            resource_templates,
            auth_status,
        }
    }

    #[test]
    fn mcp_status_markdown() {
        assert_eq!(format_mcp_status(&[]), "_No MCP servers configured._");

        let text = format_mcp_status(&[
            server("github", McpAuthStatus::OAuth, true),
            server("local", McpAuthStatus::NotLoggedIn, false),
        ]);
        let expected = [
            "# MCP Servers (2)\n",
            "## github",
            "- **Auth**: `oauth`",
            "- **Tools**: `alpha`, `zeta`",
            "- **Resources**: `docs`, `readme`",
            "- **Resource Templates**: `issue`",
            "",
            "## local",
            "- **Auth**: `not logged in`",
            "- **Tools**: _none_",
            "",
        ]
        .join("\n");
        assert_eq!(text, expected);
    }

    #[test]
    fn mcp_auth_status_labels() {
        let cases = [
            (McpAuthStatus::Unsupported, "unsupported"),
            (McpAuthStatus::NotLoggedIn, "not logged in"),
            (McpAuthStatus::BearerToken, "bearer token"),
            (McpAuthStatus::OAuth, "oauth"),
        ];
        for (status, label) in cases {
            assert_eq!(format_mcp_auth_status(&status), label);
        }
    }

    #[test]
    fn ask_for_approval_maps_to_codex_policy() {
        let cases = [
            (
                AskForApproval::UnlessTrusted,
                CodexAskForApproval::UnlessTrusted,
            ),
            (AskForApproval::OnFailure, CodexAskForApproval::OnFailure),
            (AskForApproval::OnRequest, CodexAskForApproval::OnRequest),
            (AskForApproval::Never, CodexAskForApproval::Never),
        ];
        for (ours, theirs) in cases {
            assert_eq!(Codex::map_ask_for_approval(&ours), theirs);
        }
    }

    fn rollout_item(value: Value) -> RolloutItem {
        serde_json::from_value(value).expect("rollout item")
    }

    fn turn_context(model: &str) -> RolloutItem {
        rollout_item(serde_json::json!({
            "type": "turn_context",
            "payload": {
                "cwd": "/tmp/wt",
                "approval_policy": "on-request",
                "sandbox_policy": { "type": "read-only" },
                "model": model,
                "effort": "high",
                "summary": "auto"
            }
        }))
    }

    fn token_count(total: i64, last: i64, window: Option<i64>) -> RolloutItem {
        let usage = |t: i64| {
            serde_json::json!({
                "input_tokens": t - 3,
                "cached_input_tokens": 1,
                "output_tokens": 2,
                "reasoning_output_tokens": 1,
                "total_tokens": t
            })
        };
        rollout_item(serde_json::json!({
            "type": "event_msg",
            "payload": {
                "type": "token_count",
                "info": {
                    "total_token_usage": usage(total),
                    "last_token_usage": usage(last),
                    "model_context_window": window
                },
                "rate_limits": null
            }
        }))
    }

    #[test]
    fn latest_turn_context_and_token_usage_pick_the_last_one() {
        let items = vec![
            turn_context("gpt-5"),
            token_count(100, 100, Some(1000)),
            turn_context("gpt-5-codex"),
            token_count(250, 150, Some(1000)),
            rollout_item(serde_json::json!({
                "type": "event_msg",
                "payload": { "type": "token_count", "info": null, "rate_limits": null }
            })),
        ];
        assert_eq!(
            Codex::latest_turn_context(&items).map(|c| c.model),
            Some("gpt-5-codex".to_string())
        );
        let usage = Codex::latest_token_usage(&items).expect("usage");
        assert_eq!(usage.total_token_usage.total_tokens, 250);
        assert_eq!(usage.last_token_usage.total_tokens, 150);

        assert!(Codex::latest_turn_context(&[]).is_none());
        assert!(Codex::latest_token_usage(&[turn_context("m")]).is_none());
    }

    #[test]
    fn token_usage_markdown() {
        let RolloutItem::EventMsg(EventMsg::TokenCount(TokenCountEvent {
            info: Some(info), ..
        })) = token_count(250, 150, Some(1000))
        else {
            panic!("expected token count");
        };
        assert_eq!(
            Codex::format_token_usage(&info),
            vec![
                "**Total**: `250`".to_string(),
                "  - Input: `247` | Output: `2` | Reasoning: `1` | Cached: `1`".to_string(),
                "\n**Last Turn**: `150`".to_string(),
                "  - Input: `147` | Output: `2` | Reasoning: `1` | Cached: `1`".to_string(),
                "\n**Context Window**: `1000`".to_string(),
            ]
        );

        let RolloutItem::EventMsg(EventMsg::TokenCount(TokenCountEvent {
            info: Some(info), ..
        })) = token_count(5, 5, None)
        else {
            panic!("expected token count");
        };
        assert!(
            !Codex::format_token_usage(&info)
                .iter()
                .any(|l| l.contains("Context Window"))
        );
    }

    /// Write events the way a slash command's static reply does, then feed
    /// what was written to the Codex normalizer: the two must agree.
    async fn written_lines(events: Vec<EventMsg>) -> Vec<String> {
        let (writer, mut reader) = tokio::io::duplex(64 * 1024);
        let log_writer = LogWriter::new(writer);
        for event in events {
            log_event_notification(&log_writer, event).await.unwrap();
        }
        drop(log_writer);
        let mut out = String::new();
        reader.read_to_string(&mut out).await.unwrap();
        out.lines().map(str::to_string).collect()
    }

    #[tokio::test]
    async fn static_replies_round_trip_through_the_normalizer() {
        let session: SessionConfiguredEvent = serde_json::from_value(serde_json::json!({
            "session_id": "0199a213-81c0-7800-8aa1-bbab2a035a53",
            "model": "gpt-5-codex",
            "model_provider_id": "openai",
            "approval_policy": "on-request",
            "sandbox_policy": { "type": "read-only" },
            "cwd": "/tmp/wt",
            "history_log_id": 0,
            "history_entry_count": 0,
            "initial_messages": [{ "type": "agent_message", "message": "old history" }],
            "rollout_path": "/tmp/rollout.jsonl"
        }))
        .unwrap();

        let lines = written_lines(vec![
            EventMsg::SessionConfigured(session),
            EventMsg::AgentMessage(AgentMessageEvent {
                message: "# Session Status".to_string(),
            }),
            EventMsg::Error(ErrorEvent {
                message: "Status unavailable: no rollout".to_string(),
                codex_error_info: None,
            }),
        ])
        .await;

        assert_eq!(lines.len(), 3);
        assert!(
            !lines[0].contains("old history"),
            "initial_messages must be stripped: {}",
            lines[0]
        );

        let run = run_normalizer(&lines, |store| {
            crate::executors::codex::normalize_logs::normalize_logs(store, Path::new("/tmp/wt"))
        })
        .await;
        assert_eq!(
            run.session_ids,
            vec!["0199a213-81c0-7800-8aa1-bbab2a035a53".to_string()]
        );
        let got: Vec<_> = run
            .entries
            .iter()
            .map(|e| (entry_kind(e), e.content.clone()))
            .collect();
        assert_eq!(got.len(), 3, "{got:?}");
        assert_eq!(got[0].1, "model: gpt-5-codex");
        assert_eq!(
            got[1],
            (
                "assistant_message".to_string(),
                "# Session Status".to_string()
            )
        );
        assert!(matches!(
            run.entries[2].entry_type,
            NormalizedEntryType::ErrorMessage { .. }
        ));
        assert!(got[2].1.contains("Status unavailable: no rollout"));
    }
}
