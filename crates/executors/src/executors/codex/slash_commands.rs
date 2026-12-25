use std::path::Path;

use serde::Deserialize;
use serde_json::Value;

use super::{
    Codex,
    client::{AppServerClient, LogWriter},
    normalize_logs::StaticReply,
    protocol::{McpAuthStatus, McpServerStatus},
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
        let Some(command) = CodexSlashCommand::parse(prompt) else {
            return self
                .spawn_agent_with_prompt(current_dir, prompt, session_id, env)
                .await;
        };
        match command {
            CodexSlashCommand::Init => {
                if current_dir.join(DEFAULT_PROJECT_DOC_FILENAME).exists() {
                    let message = format!(
                        "`{DEFAULT_PROJECT_DOC_FILENAME}` already exists. Skipping `/init` to avoid overwriting it."
                    );
                    self.return_static_reply(Ok(message)).await
                } else {
                    self.spawn_agent_with_prompt(current_dir, CODEX_INIT_PROMPT, session_id, env)
                        .await
                }
            }
            CodexSlashCommand::Compact { instructions } => match session_id {
                Some(session_id) => {
                    self.spawn_compaction(current_dir, session_id, instructions, env)
                        .await
                }
                None => {
                    self.return_static_reply(Ok("_No active session to compact._".to_string()))
                        .await
                }
            },
            CodexSlashCommand::Status => {
                let message = self
                    .build_status_message(session_id)
                    .map_err(|err| format!("Status unavailable: {err}"));
                self.return_static_reply(message).await
            }
            CodexSlashCommand::Mcp => self.spawn_mcp_status(current_dir, env).await,
        }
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
        let action = super::CodexSessionAction::Chat {
            prompt: prompt.to_string(),
        };
        self.spawn_inner(current_dir, command_parts, action, session_id, env)
            .await
    }

    /// Compact a fork of the session, so the session itself stays as it was
    /// (like any other follow-up). The run ends with Codex's `turn/completed`.
    async fn spawn_compaction(
        &self,
        current_dir: &Path,
        session_id: &str,
        instructions: Option<String>,
        env: &ExecutionEnv,
    ) -> Result<SpawnedChild, ExecutorError> {
        let command_parts = self.build_command_builder()?.build_follow_up(&[])?;
        let mut settings = self.thread_settings(current_dir);
        if let Some(instructions) = instructions {
            settings
                .config
                .get_or_insert_with(Default::default)
                .insert("compact_prompt".to_string(), Value::String(instructions));
        }
        let session_id = session_id.to_string();
        self.spawn_app_server(
            current_dir,
            command_parts,
            env,
            move |client, _| async move {
                let thread_id = Self::open_thread(&client, settings, Some(session_id)).await?;
                client.start_compaction(&thread_id).await
            },
        )
        .await
    }

    async fn spawn_mcp_status(
        &self,
        current_dir: &Path,
        env: &ExecutionEnv,
    ) -> Result<SpawnedChild, ExecutorError> {
        let command_parts = self.build_command_builder()?.build_initial()?;
        self.spawn_app_server(
            current_dir,
            command_parts,
            env,
            move |client, exit_signal_tx| async move {
                let message = fetch_mcp_status_message(&client).await?;
                log_static_reply(client.log_writer(), StaticReply::Message { message }).await?;
                // No turn runs, so no turn/completed will end the session.
                exit_signal_tx
                    .send_exit_signal(ExecutorExitResult::Success)
                    .await;
                Ok(())
            },
        )
        .await
    }

    /// A run that only writes `message` to the log, without starting Codex.
    pub async fn return_static_reply(
        &self,
        message: Result<String, String>,
    ) -> Result<SpawnedChild, ExecutorError> {
        let reply = match message {
            Ok(message) => StaticReply::Message { message },
            Err(message) => StaticReply::Failure { message },
        };
        let (mut spawned, writer) = spawn_local_output_process()?;
        let log_writer = LogWriter::new(writer);
        let (exit_signal_tx, exit_signal_rx) = tokio::sync::oneshot::channel();

        tokio::spawn(async move {
            let exit_result = match log_static_reply(&log_writer, reply).await {
                Ok(()) => ExecutorExitResult::Success,
                Err(err) => {
                    tracing::error!("Failed to emit slash command output: {err}");
                    ExecutorExitResult::Failure
                }
            };
            let _ = exit_signal_tx.send(exit_result);
        });

        spawned.exit_signal = Some(exit_signal_rx);
        Ok(spawned)
    }

    fn build_status_message(&self, session_id: Option<&str>) -> Result<String, ExecutorError> {
        let mut model = self.model.clone();
        let mut approval_policy = self
            .ask_for_approval
            .as_ref()
            .map(|policy| policy.as_ref().to_string());
        let mut sandbox = self.sandbox.as_ref().map(|mode| mode.as_ref().to_string());
        let mut reasoning = None;
        let mut token_usage = None;

        if let Some(session_id) = session_id {
            let rollout = SessionHandler::find_rollout_file_path(session_id)
                .and_then(|path| {
                    std::fs::read_to_string(&path).map_err(|err| {
                        super::session::SessionError::Io(format!(
                            "Failed to read {}: {err}",
                            path.display()
                        ))
                    })
                })
                .map_err(|err| ExecutorError::Io(std::io::Error::other(err.to_string())))?;
            let status = RolloutStatus::read(&rollout);
            if let Some(context) = status.turn_context {
                model = context.model.or(model);
                approval_policy = context.approval_policy.or(approval_policy);
                sandbox = context.sandbox.or(sandbox);
                reasoning = Some(format!(
                    "effort: {} summary: {}",
                    context.effort.unwrap_or_else(|| "default".to_string()),
                    context.summary.unwrap_or_else(|| "default".to_string())
                ));
            }
            token_usage = status.token_usage;
        }

        let mut lines = vec![
            "# Session Status\n".to_string(),
            "## Configuration".to_string(),
        ];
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

        lines.push("\n## Token Usage".to_string());
        match token_usage {
            Some(usage) => lines.extend(usage.to_markdown()),
            None => lines.push("_Token usage unavailable_".to_string()),
        }
        Ok(lines.join("\n"))
    }
}

/// What `/status` reads from a session's rollout file. Read leniently: the
/// file is Codex's private format, and only a few fields are wanted.
#[derive(Debug, Default)]
struct RolloutStatus {
    turn_context: Option<TurnContext>,
    token_usage: Option<TokenUsage>,
}

#[derive(Debug, Default)]
struct TurnContext {
    model: Option<String>,
    approval_policy: Option<String>,
    sandbox: Option<String>,
    effort: Option<String>,
    summary: Option<String>,
}

#[derive(Debug, Deserialize)]
struct TokenUsage {
    total_token_usage: TokenBreakdown,
    last_token_usage: TokenBreakdown,
    #[serde(default)]
    model_context_window: Option<u64>,
}

#[derive(Debug, Default, Deserialize)]
struct TokenBreakdown {
    #[serde(default)]
    total_tokens: u64,
    #[serde(default)]
    input_tokens: u64,
    #[serde(default)]
    cached_input_tokens: u64,
    #[serde(default)]
    output_tokens: u64,
    #[serde(default)]
    reasoning_output_tokens: u64,
}

impl RolloutStatus {
    /// The latest turn context and token count in a rollout file.
    fn read(rollout: &str) -> Self {
        let mut status = Self::default();
        for line in rollout.lines() {
            let Ok(record) = serde_json::from_str::<Value>(line) else {
                continue;
            };
            let payload = &record["payload"];
            match (record["type"].as_str(), payload["type"].as_str()) {
                (Some("turn_context"), _) => {
                    let text = |key: &str| payload[key].as_str().map(str::to_string);
                    status.turn_context = Some(TurnContext {
                        model: text("model"),
                        approval_policy: text("approval_policy"),
                        sandbox: payload["sandbox_policy"]
                            .as_str()
                            .or_else(|| payload["sandbox_policy"]["type"].as_str())
                            .map(str::to_string),
                        effort: text("effort"),
                        summary: text("summary"),
                    });
                }
                (Some("event_msg"), Some("token_count")) => {
                    if let Ok(usage) = serde_json::from_value::<TokenUsage>(payload["info"].clone())
                    {
                        status.token_usage = Some(usage);
                    }
                }
                _ => {}
            }
        }
        status
    }
}

impl TokenUsage {
    fn to_markdown(&self) -> Vec<String> {
        let breakdown = |label: &str, b: &TokenBreakdown| {
            [
                format!("{label}: `{}`", b.total_tokens),
                format!(
                    "  - Input: `{}` | Output: `{}` | Reasoning: `{}` | Cached: `{}`",
                    b.input_tokens,
                    b.output_tokens,
                    b.reasoning_output_tokens,
                    b.cached_input_tokens,
                ),
            ]
        };
        let mut lines = Vec::new();
        lines.extend(breakdown("**Total**", &self.total_token_usage));
        lines.extend(breakdown("\n**Last Turn**", &self.last_token_usage));
        if let Some(window) = self.model_context_window {
            lines.push(format!("\n**Context Window**: `{window}`"));
        }
        lines
    }
}

async fn log_static_reply(log_writer: &LogWriter, reply: StaticReply) -> Result<(), ExecutorError> {
    log_writer.log_raw(&reply.raw()).await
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

fn names(values: &[Value]) -> Vec<String> {
    let mut names: Vec<String> = values
        .iter()
        .filter_map(|v| v["name"].as_str().map(str::to_string))
        .collect();
    names.sort();
    names
}

fn format_mcp_status(servers: &[McpServerStatus]) -> String {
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

        let resources = names(&server.resources);
        if !resources.is_empty() {
            lines.push(format!("- **Resources**: `{}`", resources.join("`, `")));
        }

        let templates = names(&server.resource_templates);
        if !templates.is_empty() {
            lines.push(format!(
                "- **Resource Templates**: `{}`",
                templates.join("`, `")
            ));
        }

        lines.push(String::new()); // Empty line between servers
    }
    lines.join("\n")
}

fn format_mcp_auth_status(status: &McpAuthStatus) -> &'static str {
    match status {
        McpAuthStatus::Unsupported => "unsupported",
        McpAuthStatus::NotLoggedIn => "not logged in",
        McpAuthStatus::BearerToken => "bearer token",
        McpAuthStatus::OAuth => "oauth",
        McpAuthStatus::Unknown => "unknown",
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use serde_json::json;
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

    /// An `mcpServerStatus/list` entry, shaped as Codex 0.180 sends it.
    fn server(name: &str, auth_status: &str, with_extras: bool) -> McpServerStatus {
        let (tools, resources, templates) = if with_extras {
            (
                json!({
                    "zeta": { "name": "zeta", "inputSchema": { "type": "object" } },
                    "alpha": { "name": "alpha", "inputSchema": { "type": "object" } }
                }),
                json!([
                    { "name": "readme", "uri": "file:///r" },
                    { "name": "docs", "uri": "file:///d" }
                ]),
                json!([{ "name": "issue", "uriTemplate": "gh://{id}" }]),
            )
        } else {
            (json!({}), json!([]), json!([]))
        };
        serde_json::from_value(json!({
            "name": name,
            "runtimeStatus": null,
            "pluginId": null,
            "tools": tools,
            "toolsError": null,
            "resources": resources,
            "resourceTemplates": templates,
            "authStatus": auth_status
        }))
        .unwrap()
    }

    #[test]
    fn mcp_status_markdown() {
        assert_eq!(format_mcp_status(&[]), "_No MCP servers configured._");

        let text = format_mcp_status(&[
            server("github", "oAuth", true),
            server("local", "notLoggedIn", false),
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
            ("unsupported", "unsupported"),
            ("notLoggedIn", "not logged in"),
            ("bearerToken", "bearer token"),
            ("oAuth", "oauth"),
            ("unknown", "unknown"),
            ("somethingNew", "unknown"),
        ];
        for (wire, label) in cases {
            let status: McpAuthStatus = serde_json::from_value(json!(wire)).unwrap();
            assert_eq!(format_mcp_auth_status(&status), label, "{wire}");
        }
    }

    fn turn_context(model: &str) -> String {
        json!({
            "type": "turn_context",
            "payload": {
                "cwd": "/tmp/wt",
                "approval_policy": "on-request",
                "sandbox_policy": { "type": "read-only" },
                "model": model,
                "effort": "high",
                "summary": "auto"
            }
        })
        .to_string()
    }

    fn token_count(total: u64, last: u64, window: Option<u64>) -> String {
        let usage = |t: u64| {
            json!({
                "input_tokens": t - 3,
                "cached_input_tokens": 1,
                "output_tokens": 2,
                "reasoning_output_tokens": 1,
                "total_tokens": t
            })
        };
        json!({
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
        })
        .to_string()
    }

    #[test]
    fn rollout_status_picks_the_latest_turn_context_and_token_count() {
        let rollout = [
            turn_context("gpt-5"),
            token_count(100, 100, Some(1000)),
            "not json".to_string(),
            turn_context("gpt-6-luna"),
            token_count(250, 150, Some(1000)),
            json!({"type": "event_msg", "payload": {"type": "token_count", "info": null}})
                .to_string(),
        ]
        .join("\n");
        let status = RolloutStatus::read(&rollout);
        let context = status.turn_context.expect("turn context");
        assert_eq!(context.model.as_deref(), Some("gpt-6-luna"));
        assert_eq!(context.sandbox.as_deref(), Some("read-only"));
        assert_eq!(context.approval_policy.as_deref(), Some("on-request"));
        let usage = status.token_usage.expect("usage");
        assert_eq!(usage.total_token_usage.total_tokens, 250);
        assert_eq!(usage.last_token_usage.total_tokens, 150);

        let empty = RolloutStatus::read("");
        assert!(empty.turn_context.is_none() && empty.token_usage.is_none());
    }

    #[test]
    fn token_usage_markdown() {
        let status = RolloutStatus::read(&token_count(250, 150, Some(1000)));
        assert_eq!(
            status.token_usage.unwrap().to_markdown(),
            vec![
                "**Total**: `250`".to_string(),
                "  - Input: `247` | Output: `2` | Reasoning: `1` | Cached: `1`".to_string(),
                "\n**Last Turn**: `150`".to_string(),
                "  - Input: `147` | Output: `2` | Reasoning: `1` | Cached: `1`".to_string(),
                "\n**Context Window**: `1000`".to_string(),
            ]
        );
        let no_window = RolloutStatus::read(&token_count(5, 5, None));
        assert!(
            !no_window
                .token_usage
                .unwrap()
                .to_markdown()
                .iter()
                .any(|l| l.contains("Context Window"))
        );
    }

    /// Write replies the way a slash command does, then feed what was written
    /// to the Codex normalizer: the two must agree.
    #[tokio::test]
    async fn static_replies_round_trip_through_the_normalizer() {
        let (writer, mut reader) = tokio::io::duplex(64 * 1024);
        let log_writer = LogWriter::new(writer);
        for reply in [
            StaticReply::Message {
                message: "# Session Status".to_string(),
            },
            StaticReply::Failure {
                message: "Status unavailable: no rollout".to_string(),
            },
        ] {
            log_static_reply(&log_writer, reply).await.unwrap();
        }
        drop(log_writer);
        let mut out = String::new();
        reader.read_to_string(&mut out).await.unwrap();
        let lines: Vec<&str> = out.lines().collect();

        let run = run_normalizer(&lines, |store| {
            crate::executors::codex::normalize_logs::normalize_logs(store, Path::new("/tmp/wt"))
        })
        .await;
        let got: Vec<_> = run
            .entries
            .iter()
            .map(|e| (entry_kind(e), e.content.clone()))
            .collect();
        assert_eq!(
            got[0],
            (
                "assistant_message".to_string(),
                "# Session Status".to_string()
            )
        );
        assert!(matches!(
            run.entries[1].entry_type,
            NormalizedEntryType::ErrorMessage { .. }
        ));
        assert_eq!(got[1].1, "Status unavailable: no rollout");
        assert_eq!(got.len(), 2);
    }
}
