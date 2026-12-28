//! OpenCode slash command parsing, execution, and result formatting.
//!
//! This module is the central place for all slash command handling in OpenCode.
//! It defines the command enum, parses prompts, executes commands via the SDK,
//! and formats results as markdown.

use std::{
    collections::{HashMap, HashSet},
    future::Future,
    io,
    path::Path,
    pin::Pin,
};

use serde_json::Value;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::{
    sdk::{
        self, AgentInfo, CommandInfo, ConfigProvidersResponse, ConfigResponse, ControlEvent,
        EventListenerConfig, FormatterStatus, LogWriter, LspStatus, ProviderListResponse,
        RunConfig,
    },
    types::OpencodeExecutorEvent,
};
use crate::{
    env::{ExecutionEnv, RepoContext},
    executors::{
        BaseCodingAgent, ExecutorError, SlashCommandDescription,
        opencode::Opencode,
        utils::{
            SlashCommandCache, SlashCommandCacheKey, SlashCommandCall, parse_slash_command,
            reorder_slash_commands,
        },
    },
};

/// OpenCode slash command with known variants and custom fallback.
#[derive(Debug, Clone)]
pub enum OpencodeSlashCommand {
    Compact,
    Commands,
    Models {
        provider: Option<String>,
    },
    Agents,
    Status,
    Mcp,
    /// A custom command not in the built-in list.
    Custom {
        name: String,
        arguments: String,
    },
}

impl Opencode {
    pub async fn discover_slash_commands(
        &self,
        current_dir: &Path,
    ) -> Result<Vec<SlashCommandDescription>, ExecutorError> {
        let key = SlashCommandCacheKey::new(current_dir, &BaseCodingAgent::Opencode);
        if let Some(cached) = SlashCommandCache::instance().get(&key) {
            return Ok((*cached).clone());
        }

        let env = ExecutionEnv::new(RepoContext::default(), false, String::new());
        let server = self.spawn_server(current_dir, &env).await?;
        let commands =
            merge_discovered_commands(sdk::discover_commands(&server, current_dir).await?);

        SlashCommandCache::instance().put(key, commands.clone());

        Ok(commands)
    }
}

impl OpencodeSlashCommand {
    /// Parse a prompt string into a slash command.
    pub fn parse(prompt: &str) -> Option<Self> {
        parse_slash_command(prompt)
    }

    /// Returns true if this command requires an existing session.
    pub fn requires_existing_session(&self) -> bool {
        matches!(self, Self::Compact)
    }

    /// Returns true if this command should fork the session.
    pub fn should_fork_session(&self) -> bool {
        true
    }
}

impl<'a> From<SlashCommandCall<'a>> for OpencodeSlashCommand {
    fn from(call: SlashCommandCall<'a>) -> Self {
        match call.name.as_str() {
            "compact" | "summarize" => Self::Compact,
            "commands" => Self::Commands,
            "models" => Self::Models {
                provider: call.arguments.split_whitespace().next().map(String::from),
            },
            "agents" => Self::Agents,
            "status" => Self::Status,
            "mcp" => Self::Mcp,
            _ => Self::Custom {
                name: call.name,
                arguments: call.arguments.to_string(),
            },
        }
    }
}

/// Combine the commands the OpenCode server reports with the hardcoded ones:
/// leading slashes are dropped, the hardcoded entry wins over a discovered
/// command of the same name, duplicates are removed, and `compact`/`review`
/// are moved to the front.
fn merge_discovered_commands(discovered: Vec<CommandInfo>) -> Vec<SlashCommandDescription> {
    let defaults = hardcoded_slash_commands();
    let mut seen: HashSet<String> = defaults.iter().map(|cmd| cmd.name.clone()).collect();

    let commands = discovered
        .into_iter()
        .map(|cmd| {
            let name = cmd.name.trim_start_matches('/').to_string();
            SlashCommandDescription {
                name,
                description: cmd.description,
            }
        })
        .filter(|cmd| seen.insert(cmd.name.clone()))
        .chain(defaults)
        .collect::<Vec<_>>();

    reorder_slash_commands(commands)
}

/// Build the list of hardcoded slash commands for discovery.
pub fn hardcoded_slash_commands() -> Vec<SlashCommandDescription> {
    vec![
        SlashCommandDescription {
            name: "compact".to_string(),
            description: Some("compact the session".to_string()),
        },
        SlashCommandDescription {
            name: "commands".to_string(),
            description: Some("show all commands".to_string()),
        },
        SlashCommandDescription {
            name: "models".to_string(),
            description: Some("list models".to_string()),
        },
        SlashCommandDescription {
            name: "agents".to_string(),
            description: Some("list agents".to_string()),
        },
        SlashCommandDescription {
            name: "status".to_string(),
            description: Some("show status".to_string()),
        },
        SlashCommandDescription {
            name: "mcp".to_string(),
            description: Some("show MCP status".to_string()),
        },
    ]
}

/// Format a list of commands as markdown.
fn format_commands(commands: &[CommandInfo]) -> String {
    if commands.is_empty() {
        return "_No commands available._".to_string();
    }

    // Sort by the name as shown: some commands are reported with a leading
    // slash and some without.
    let shown = |c: &CommandInfo| c.name.strip_prefix('/').unwrap_or(&c.name).to_string();
    let mut sorted = commands.to_vec();
    sorted.sort_by_key(shown);

    let mut lines = vec!["## Available Commands".to_string(), String::new()];
    for command in sorted {
        let name = shown(&command);
        let desc = command
            .description
            .as_ref()
            .filter(|d| !d.trim().is_empty())
            .map(|d| format!(" — {d}"))
            .unwrap_or_default();
        lines.push(format!("- `/{name}`{desc}"));
    }
    lines.join("\n")
}

/// Format a list of agents as markdown.
fn format_agents(agents: &[AgentInfo]) -> String {
    if agents.is_empty() {
        return "_No agents available._".to_string();
    }

    let mut sorted = agents.to_vec();
    sorted.sort_by(|a, b| a.name.cmp(&b.name));

    let mut lines = vec!["## Available Agents".to_string(), String::new()];
    for agent in sorted {
        let desc = agent
            .description
            .as_ref()
            .filter(|d| !d.trim().is_empty())
            .map(|d| format!(" — {d}"))
            .unwrap_or_default();
        lines.push(format!("- **{}**{desc}", agent.name));
    }
    lines.join("\n")
}

/// Format models list as markdown.
fn format_models(
    config_providers: &ConfigProvidersResponse,
    provider_list: Option<&ProviderListResponse>,
    provider_filter: Option<&str>,
) -> String {
    let mut providers: Vec<_> = config_providers.providers.iter().collect();
    providers.sort_by(|a, b| a.id.cmp(&b.id));

    if providers.is_empty() {
        return "_No models available._".to_string();
    }

    if let Some(filter) = provider_filter
        && !providers.iter().any(|p| p.id == filter)
    {
        return format!("_Provider not found: `{filter}`_");
    }

    let mut lines = vec!["## Models".to_string(), String::new()];

    for provider in providers {
        if let Some(filter) = provider_filter
            && provider.id != filter
        {
            continue;
        }

        let default_note = config_providers
            .default
            .get(&provider.id)
            .map(|m| format!(" (default: `{m}`)"))
            .unwrap_or_default();
        lines.push(format!("### {}{default_note}", provider.id));
        lines.push(String::new());

        let mut model_ids: Vec<_> = provider.models.keys().cloned().collect();
        model_ids.sort();
        for model_id in model_ids {
            lines.push(format!("- `{}/{model_id}`", provider.id));
        }
        lines.push(String::new());
    }

    if let Some(list) = provider_list
        && !list.connected.is_empty()
    {
        let mut connected = list.connected.clone();
        connected.sort();
        lines.push(format!("**Connected:** {}", connected.join(", ")));
    }

    lines.join("\n").trim_end().to_string()
}

/// Format status information as markdown.
fn format_status(
    mcp: &HashMap<String, Value>,
    lsp: &[LspStatus],
    formatter: &[FormatterStatus],
    config: &ConfigResponse,
) -> String {
    let mut sections = Vec::new();

    sections.push(format_mcp_section(mcp));
    sections.push(format_lsp_section(lsp));
    sections.push(format_formatter_section(formatter));

    let plugins = if config.plugin.is_empty() {
        "**Plugins:** _none_".to_string()
    } else {
        format!("**Plugins:** {}", config.plugin.join(", "))
    };
    sections.push(plugins);

    sections.join("\n\n")
}

/// Format MCP status as markdown.
fn format_mcp(mcp: &HashMap<String, Value>) -> String {
    format_mcp_section(mcp)
}

fn format_mcp_section(mcp: &HashMap<String, Value>) -> String {
    let mut lines = vec!["### MCP Servers".to_string(), String::new()];

    if mcp.is_empty() {
        lines.push("_No MCP servers configured._".to_string());
    } else {
        let mut names: Vec<_> = mcp.keys().cloned().collect();
        names.sort();

        for name in names {
            let entry = mcp.get(&name).unwrap_or(&Value::Null);
            let status = entry
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("unknown");

            let error_note = entry
                .get("error")
                .and_then(Value::as_str)
                .map(|e| format!(" — _{e}_"))
                .unwrap_or_default();

            lines.push(format!("- **{name}**: {status}{error_note}"));
        }
    }

    lines.join("\n")
}

fn format_lsp_section(lsp: &[LspStatus]) -> String {
    let mut lines = vec!["### LSP Servers".to_string(), String::new()];

    if lsp.is_empty() {
        lines.push("_No LSP servers active._".to_string());
    } else {
        let mut entries = lsp.to_vec();
        entries.sort_by(|a, b| a.name.cmp(&b.name));

        for entry in entries {
            lines.push(format!(
                "- **{}** ({}) — `{}`",
                entry.name, entry.status, entry.root
            ));
        }
    }

    lines.join("\n")
}

fn format_formatter_section(formatter: &[FormatterStatus]) -> String {
    let mut lines = vec!["### Formatters".to_string(), String::new()];

    if formatter.is_empty() {
        lines.push("_No formatters configured._".to_string());
    } else {
        let mut entries = formatter.to_vec();
        entries.sort_by(|a, b| a.name.cmp(&b.name));

        for entry in entries {
            let status = if entry.enabled { "enabled" } else { "disabled" };
            let extensions = if entry.extensions.is_empty() {
                String::new()
            } else {
                format!(" — {}", entry.extensions.join(", "))
            };
            lines.push(format!("- **{}** [{status}]{extensions}", entry.name));
        }
    }

    lines.join("\n")
}

/// Format a "command not found" message.
fn format_command_not_found(name: &str) -> String {
    format!("_Command not found: `/{name}`_")
}

/// Format a "no session" message.
fn format_no_session() -> String {
    "_No session available to run this command yet._".to_string()
}

/// Log a slash command result as an event.
async fn log_result(log_writer: &LogWriter, message: String) -> Result<(), ExecutorError> {
    log_writer.log_slash_command_result(message).await
}

/// Log completion of a slash command.
async fn log_done(log_writer: &LogWriter) -> Result<(), ExecutorError> {
    log_writer.log_event(&OpencodeExecutorEvent::Done).await
}

/// Log a result and mark as done.
async fn log_result_and_done(log_writer: &LogWriter, message: String) -> Result<(), ExecutorError> {
    log_result(log_writer, message).await?;
    log_done(log_writer).await
}

/// Execute a slash command using the OpenCode SDK.
pub async fn execute(
    config: RunConfig,
    command: OpencodeSlashCommand,
    log_writer: LogWriter,
    client: reqwest::Client,
    cancel: CancellationToken,
) -> Result<(), ExecutorError> {
    tokio::select! {
        _ = cancel.cancelled() => return Ok(()),
        res = sdk::wait_for_health(&client, &config.base_url) => res?,
    }

    // Handle commands that don't require a session first
    match &command {
        OpencodeSlashCommand::Commands => {
            let commands = sdk::list_commands(&client, &config.base_url, &config.directory).await?;
            log_result_and_done(&log_writer, format_commands(&commands)).await?;
            return Ok(());
        }
        OpencodeSlashCommand::Models { provider } => {
            let config_providers =
                sdk::list_config_providers(&client, &config.base_url, &config.directory).await?;
            let provider_list = sdk::list_providers(&client, &config.base_url, &config.directory)
                .await
                .ok();
            log_result_and_done(
                &log_writer,
                format_models(
                    &config_providers,
                    provider_list.as_ref(),
                    provider.as_deref(),
                ),
            )
            .await?;
            return Ok(());
        }
        OpencodeSlashCommand::Agents => {
            let agents = sdk::list_agents(&client, &config.base_url, &config.directory).await?;
            log_result_and_done(&log_writer, format_agents(&agents)).await?;
            return Ok(());
        }
        OpencodeSlashCommand::Status => {
            let mcp = sdk::mcp_status(&client, &config.base_url, &config.directory).await?;
            let lsp = sdk::lsp_status(&client, &config.base_url, &config.directory).await?;
            let formatter =
                sdk::formatter_status(&client, &config.base_url, &config.directory).await?;
            let cfg = sdk::config_get(&client, &config.base_url, &config.directory).await?;
            log_result_and_done(&log_writer, format_status(&mcp, &lsp, &formatter, &cfg)).await?;
            return Ok(());
        }
        OpencodeSlashCommand::Mcp => {
            let mcp = sdk::mcp_status(&client, &config.base_url, &config.directory).await?;
            log_result_and_done(&log_writer, format_mcp(&mcp)).await?;
            return Ok(());
        }
        // Session-dependent commands handled below
        OpencodeSlashCommand::Compact | OpencodeSlashCommand::Custom { .. } => {}
    }

    // Validate custom commands exist
    if let OpencodeSlashCommand::Custom { name, .. } = &command {
        let available = sdk::list_commands(&client, &config.base_url, &config.directory).await?;
        let normalized = name.trim_start_matches('/');
        if !available
            .iter()
            .any(|cmd| cmd.name.trim_start_matches('/') == normalized)
        {
            log_result_and_done(&log_writer, format_command_not_found(normalized)).await?;
            return Ok(());
        }
    }

    if command.requires_existing_session() && config.resume_session_id.is_none() {
        log_writer
            .log_slash_command_result(format_no_session())
            .await?;
        log_writer.log_event(&OpencodeExecutorEvent::Done).await?;
        return Ok(());
    }

    let session_id = match config.resume_session_id.as_deref() {
        Some(existing) if command.should_fork_session() => {
            tokio::select! {
                _ = cancel.cancelled() => return Ok(()),
                res = sdk::fork_session(&client, &config.base_url, &config.directory, existing) => res?,
            }
        }
        Some(existing) => existing.to_string(),
        None => tokio::select! {
            _ = cancel.cancelled() => return Ok(()),
            res = sdk::create_session(&client, &config.base_url, &config.directory) => res?,
        },
    };

    log_writer
        .log_event(&OpencodeExecutorEvent::SessionStart {
            session_id: session_id.clone(),
        })
        .await?;

    let is_compact = matches!(&command, OpencodeSlashCommand::Compact);
    let compaction_model = if is_compact {
        Some(
            sdk::resolve_compaction_model(
                &client,
                &config.base_url,
                &config.directory,
                config.model.as_deref(),
            )
            .await?,
        )
    } else {
        None
    };

    let (control_tx, mut control_rx) = mpsc::unbounded_channel::<ControlEvent>();
    let event_resp = tokio::select! {
        _ = cancel.cancelled() => return Ok(()),
        res = sdk::connect_event_stream(&client, &config.base_url, &config.directory, None) => res?,
    };
    let event_handle = tokio::spawn(sdk::spawn_event_listener(
        EventListenerConfig {
            client: client.clone(),
            base_url: config.base_url.clone(),
            directory: config.directory.clone(),
            session_id: session_id.clone(),
            log_writer: log_writer.clone(),
            approvals: config.approvals.clone(),
            auto_approve: config.auto_approve,
            control_tx,
            models_cache_key: config.models_cache_key.clone(),
            cancel: cancel.clone(),
        },
        event_resp,
    ));

    let request_client = client.clone();
    let request_base_url = config.base_url.clone();
    let request_directory = config.directory.clone();
    let request_session_id = session_id.clone();
    let request_agent = config.agent.clone();
    let request_model = config.model.clone();
    let request_model_variant = config.model_variant.clone();

    let request_fut: Pin<Box<dyn Future<Output = Result<(), ExecutorError>> + Send>> = match command
    {
        OpencodeSlashCommand::Compact => {
            let model = compaction_model.ok_or_else(|| {
                ExecutorError::Io(io::Error::other("OpenCode compaction model missing"))
            })?;
            Box::pin(async move {
                sdk::session_summarize(
                    &request_client,
                    &request_base_url,
                    &request_directory,
                    &request_session_id,
                    model,
                )
                .await
            })
        }
        OpencodeSlashCommand::Custom { name, arguments } => Box::pin(async move {
            sdk::session_command(
                &request_client,
                &request_base_url,
                &request_directory,
                &request_session_id,
                name,
                arguments,
                request_agent,
                request_model,
                request_model_variant,
            )
            .await
        }),
        _ => unreachable!("handled non-session commands earlier"),
    };

    let request_result =
        sdk::run_request_with_control(request_fut, &mut control_rx, cancel.clone()).await;

    if cancel.is_cancelled() {
        sdk::send_abort(&client, &config.base_url, &config.directory, &session_id).await;
        event_handle.abort();
        return Ok(());
    }

    event_handle.abort();

    request_result?;
    log_writer.log_event(&OpencodeExecutorEvent::Done).await?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use tokio::io::AsyncReadExt;

    use super::*;
    use crate::logs::utils::test_support::{entry_kind, run_normalizer};

    fn describe(cmd: OpencodeSlashCommand) -> String {
        match cmd {
            OpencodeSlashCommand::Compact => "Compact".into(),
            OpencodeSlashCommand::Commands => "Commands".into(),
            OpencodeSlashCommand::Models { provider } => format!("Models({provider:?})"),
            OpencodeSlashCommand::Agents => "Agents".into(),
            OpencodeSlashCommand::Status => "Status".into(),
            OpencodeSlashCommand::Mcp => "Mcp".into(),
            OpencodeSlashCommand::Custom { name, arguments } => {
                format!("Custom({name}, {arguments:?})")
            }
        }
    }

    #[test]
    fn parse_builtin_and_custom_commands() {
        let cases: &[(&str, Option<&str>)] = &[
            ("/compact", Some("Compact")),
            ("/summarize", Some("Compact")),
            ("  /COMPACT now", Some("Compact")),
            ("/commands", Some("Commands")),
            ("/models", Some("Models(None)")),
            (
                "/models anthropic extra",
                Some("Models(Some(\"anthropic\"))"),
            ),
            ("/agents", Some("Agents")),
            ("/status", Some("Status")),
            ("/mcp", Some("Mcp")),
            ("/review", Some("Custom(review, \"\")")),
            (
                "/Fix-Issue  123 and more ",
                Some("Custom(fix-issue, \"123 and more\")"),
            ),
            ("compact", None),
            ("/", None),
            ("", None),
        ];
        for (prompt, expected) in cases {
            let got = OpencodeSlashCommand::parse(prompt).map(describe);
            assert_eq!(got.as_deref(), *expected, "prompt {prompt:?}");
        }
    }

    #[test]
    fn only_compact_requires_a_session_and_all_fork() {
        let all = [
            OpencodeSlashCommand::Compact,
            OpencodeSlashCommand::Commands,
            OpencodeSlashCommand::Models { provider: None },
            OpencodeSlashCommand::Agents,
            OpencodeSlashCommand::Status,
            OpencodeSlashCommand::Mcp,
            OpencodeSlashCommand::Custom {
                name: "x".into(),
                arguments: String::new(),
            },
        ];
        let requiring: Vec<_> = all
            .iter()
            .filter(|c| c.requires_existing_session())
            .cloned()
            .map(describe)
            .collect();
        assert_eq!(requiring, vec!["Compact"]);
        assert!(all.iter().all(OpencodeSlashCommand::should_fork_session));
    }

    fn command(name: &str, description: Option<&str>) -> CommandInfo {
        CommandInfo {
            name: name.to_string(),
            description: description.map(str::to_string),
        }
    }

    #[test]
    fn discovered_commands_merge_with_hardcoded_ones() {
        let merged = merge_discovered_commands(vec![
            command("/init", Some("create AGENTS.md")),
            command("review", Some("review changes")),
            command("/compact", Some("server's compact")),
            command("init", Some("duplicate")),
            command("status", None),
        ]);
        let names: Vec<_> = merged.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "compact", "review", "init", "commands", "models", "agents", "status", "mcp"
            ]
        );
        let describe = |name: &str| {
            merged
                .iter()
                .find(|c| c.name == name)
                .and_then(|c| c.description.clone())
        };
        // Hardcoded descriptions win; the first discovered duplicate wins.
        assert_eq!(describe("compact").as_deref(), Some("compact the session"));
        assert_eq!(describe("status").as_deref(), Some("show status"));
        assert_eq!(describe("init").as_deref(), Some("create AGENTS.md"));

        let defaults_only = merge_discovered_commands(vec![]);
        assert_eq!(defaults_only.len(), hardcoded_slash_commands().len());
        assert_eq!(defaults_only[0].name, "compact");
    }

    #[test]
    fn commands_markdown() {
        assert_eq!(format_commands(&[]), "_No commands available._");
        assert_eq!(
            format_commands(&[
                command("/review", Some("review changes")),
                command("/init", Some("  ")),
            ]),
            "## Available Commands\n\n- `/init`\n- `/review` — review changes"
        );
    }

    /// Names come with or without a leading slash; the list is sorted by the
    /// name as displayed.
    #[test]
    fn commands_sort_by_displayed_name() {
        assert_eq!(
            format_commands(&[command("/review", None), command("init", None)]),
            "## Available Commands\n\n- `/init`\n- `/review`"
        );
    }

    #[test]
    fn agents_markdown() {
        let agent = |name: &str, description: Option<&str>| AgentInfo {
            name: name.to_string(),
            description: description.map(str::to_string),
        };
        assert_eq!(format_agents(&[]), "_No agents available._");
        assert_eq!(
            format_agents(&[agent("plan", Some("read-only")), agent("build", None)]),
            "## Available Agents\n\n- **build**\n- **plan** — read-only"
        );
    }

    fn providers() -> ConfigProvidersResponse {
        serde_json::from_value(json!({
            "providers": [
                { "id": "openai", "name": "OpenAI", "models": { "gpt-5": {}, "gpt-4.1": {} } },
                { "id": "anthropic", "name": "Anthropic", "models": { "claude-sonnet-4-5": {} } }
            ],
            "default": { "anthropic": "claude-sonnet-4-5" }
        }))
        .unwrap()
    }

    #[test]
    fn models_markdown() {
        let list: ProviderListResponse = serde_json::from_value(json!({
            "all": [],
            "default": {},
            "connected": ["openai", "anthropic"]
        }))
        .unwrap();

        assert_eq!(
            format_models(&providers(), Some(&list), None),
            [
                "## Models",
                "",
                "### anthropic (default: `claude-sonnet-4-5`)",
                "",
                "- `anthropic/claude-sonnet-4-5`",
                "",
                "### openai",
                "",
                "- `openai/gpt-4.1`",
                "- `openai/gpt-5`",
                "",
                "**Connected:** anthropic, openai",
            ]
            .join("\n")
        );

        let filtered = format_models(&providers(), None, Some("openai"));
        assert!(filtered.contains("### openai"), "{filtered}");
        assert!(!filtered.contains("anthropic"), "{filtered}");
        assert!(!filtered.contains("Connected"), "{filtered}");

        assert_eq!(
            format_models(&providers(), None, Some("mistral")),
            "_Provider not found: `mistral`_"
        );

        let empty: ConfigProvidersResponse =
            serde_json::from_value(json!({ "providers": [], "default": {} })).unwrap();
        assert_eq!(format_models(&empty, None, None), "_No models available._");
    }

    #[test]
    fn status_markdown() {
        let mcp: HashMap<String, Value> = serde_json::from_value(json!({
            "vibe_kanban": { "status": "connected" },
            "github": { "status": "failed", "error": "401 Unauthorized" },
            "weird": {}
        }))
        .unwrap();
        let lsp: Vec<LspStatus> = serde_json::from_value(json!([
            { "name": "typescript", "root": "/tmp/wt", "status": "connected" },
            { "name": "rust-analyzer", "root": "/tmp/wt", "status": "starting" }
        ]))
        .unwrap();
        let formatter: Vec<FormatterStatus> = serde_json::from_value(json!([
            { "name": "prettier", "extensions": [".ts", ".tsx"], "enabled": true },
            { "name": "black", "extensions": [], "enabled": false }
        ]))
        .unwrap();
        let config: ConfigResponse =
            serde_json::from_value(json!({ "plugin": ["a", "b"] })).unwrap();

        assert_eq!(
            format_status(&mcp, &lsp, &formatter, &config),
            [
                "### MCP Servers",
                "",
                "- **github**: failed — _401 Unauthorized_",
                "- **vibe_kanban**: connected",
                "- **weird**: unknown",
                "",
                "### LSP Servers",
                "",
                "- **rust-analyzer** (starting) — `/tmp/wt`",
                "- **typescript** (connected) — `/tmp/wt`",
                "",
                "### Formatters",
                "",
                "- **black** [disabled]",
                "- **prettier** [enabled] — .ts, .tsx",
                "",
                "**Plugins:** a, b",
            ]
            .join("\n")
        );

        let none: ConfigResponse = serde_json::from_value(json!({})).unwrap();
        assert_eq!(
            format_status(&HashMap::new(), &[], &[], &none),
            [
                "### MCP Servers",
                "",
                "_No MCP servers configured._",
                "",
                "### LSP Servers",
                "",
                "_No LSP servers active._",
                "",
                "### Formatters",
                "",
                "_No formatters configured._",
                "",
                "**Plugins:** _none_",
            ]
            .join("\n")
        );
        assert_eq!(
            format_mcp(&HashMap::new()),
            format_mcp_section(&HashMap::new())
        );
    }

    #[test]
    fn fixed_messages() {
        assert_eq!(
            format_command_not_found("deploy"),
            "_Command not found: `/deploy`_"
        );
        assert_eq!(
            format_no_session(),
            "_No session available to run this command yet._"
        );
    }

    /// What `execute` writes for a command result must come back out of the
    /// OpenCode normalizer as an assistant message.
    #[tokio::test]
    async fn logged_result_round_trips_through_the_normalizer() {
        let (writer, mut reader) = tokio::io::duplex(64 * 1024);
        let log_writer = LogWriter::new(writer);
        log_result_and_done(&log_writer, format_command_not_found("deploy"))
            .await
            .unwrap();
        drop(log_writer);
        let mut raw = String::new();
        reader.read_to_string(&mut raw).await.unwrap();
        let lines: Vec<&str> = raw.lines().collect();
        assert_eq!(lines.len(), 2, "{raw}");

        let run = run_normalizer(&lines, |store| {
            crate::executors::opencode::normalize_logs::normalize_logs(store, Path::new("/tmp/wt"))
        })
        .await;
        let got: Vec<_> = run
            .entries
            .iter()
            .map(|e| (entry_kind(e), e.content.as_str()))
            .collect();
        assert_eq!(
            got,
            vec![(
                "assistant_message".to_string(),
                "_Command not found: `/deploy`_"
            )]
        );
    }
}

/// `execute` against the in-process fake server.
#[cfg(test)]
mod execute_tests {
    use std::time::Duration;

    use serde_json::json;

    use super::*;
    use crate::executors::opencode::fake_server::{CapturedLog, FakeOpencode, Reply, kinds, sse};

    fn config(server: &FakeOpencode, resume: Option<&str>) -> RunConfig {
        RunConfig {
            base_url: server.base_url.clone(),
            directory: "/tmp/wt".into(),
            prompt: String::new(),
            resume_session_id: resume.map(str::to_string),
            model: Some("xai/grok-4.5".into()),
            model_variant: None,
            agent: None,
            approvals: None,
            auto_approve: true,
            server_password: "pw".into(),
            models_cache_key: "k".into(),
            commit_reminder: false,
            commit_reminder_prompt: String::new(),
            repo_context: RepoContext::default(),
        }
    }

    async fn server() -> FakeOpencode {
        let server = FakeOpencode::start().await;
        server.on(
            "GET /global/health",
            Reply::Json(200, json!({ "healthy": true, "version": "x" })),
        );
        server
    }

    async fn run(
        server: &FakeOpencode,
        prompt: &str,
        resume: Option<&str>,
    ) -> (Result<(), ExecutorError>, Vec<Value>) {
        let mut log = CapturedLog::new();
        let command = OpencodeSlashCommand::parse(prompt).expect("a slash command");
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let result = tokio::time::timeout(
            Duration::from_secs(10),
            execute(
                config(server, resume),
                command,
                log.writer.clone(),
                client,
                CancellationToken::new(),
            ),
        )
        .await
        .expect("execute hung");
        (result, log.lines().await)
    }

    fn result_text(lines: &[Value]) -> String {
        lines
            .iter()
            .find(|l| l["type"] == "slash_command_result")
            .and_then(|l| l["message"].as_str())
            .unwrap_or_default()
            .to_string()
    }

    #[tokio::test]
    async fn listing_commands_need_no_session() {
        let server = server().await;
        server
            .on("GET /command", Reply::Json(200, json!([{ "name": "review" }])))
            .on(
                "GET /config/providers",
                Reply::Json(200, json!({ "providers": [{ "id": "xai", "models": { "grok-4.5": {} } }], "default": {} })),
            )
            .on("GET /provider", Reply::Text(500, "down".into()))
            .on("GET /agent", Reply::Json(200, json!([{ "name": "plan" }])))
            .on("GET /mcp", Reply::Json(200, json!({ "vibe_kanban": { "status": "connected" } })))
            .on("GET /lsp", Reply::Json(200, json!([])))
            .on("GET /formatter", Reply::Json(200, json!([])))
            .on("GET /config", Reply::Json(200, json!({})));

        let cases = [
            ("/commands", "- `/review`"),
            ("/models xai", "- `xai/grok-4.5`"),
            ("/agents", "- **plan**"),
            ("/status", "**Plugins:** _none_"),
            ("/mcp", "- **vibe_kanban**: connected"),
        ];
        for (prompt, expected) in cases {
            let (result, lines) = run(&server, prompt, None).await;
            result.unwrap();
            assert_eq!(
                kinds(&lines),
                vec!["slash_command_result", "done"],
                "{prompt}"
            );
            assert!(
                result_text(&lines).contains(expected),
                "{prompt}: {}",
                result_text(&lines)
            );
        }
        assert!(server.requests_to("POST /session").is_empty());
    }

    #[tokio::test]
    async fn listing_failures_fail_the_command() {
        let server = server().await;
        let (result, lines) = run(&server, "/agents", None).await;
        assert!(
            result
                .unwrap_err()
                .to_string()
                .contains("agent.list failed")
        );
        assert!(lines.is_empty());
    }

    #[tokio::test]
    async fn unknown_custom_commands_are_reported_not_sent() {
        let server = server().await;
        server.on(
            "GET /command",
            Reply::Json(200, json!([{ "name": "/review" }])),
        );
        let (result, lines) = run(&server, "/deploy now", None).await;
        result.unwrap();
        assert_eq!(result_text(&lines), "_Command not found: `/deploy`_");
        assert!(server.requests_to("POST /session").is_empty());
    }

    #[tokio::test]
    async fn custom_commands_run_in_a_new_session() {
        let server = server().await;
        server
            .on(
                "GET /command",
                Reply::Json(200, json!([{ "name": "/review" }])),
            )
            .on("POST /session", Reply::Json(200, json!({ "id": "ses_c" })))
            .on(
                "GET /event",
                Reply::SseAfter {
                    route: "POST /session/ses_c/command".into(),
                    count: 1,
                    frames: vec![sse(
                        &json!({ "type": "session.idle", "properties": { "sessionID": "ses_c" } }),
                    )],
                },
            )
            .on(
                "POST /session/ses_c/command",
                Reply::Json(200, json!({ "info": {}, "parts": [] })),
            );
        let (result, lines) = run(&server, "/review HEAD~2", None).await;
        result.unwrap();
        assert_eq!(kinds(&lines), vec!["session_start", "sdk_event", "done"]);
        let body = &server.requests_to("POST /session/ses_c/command")[0].body;
        assert_eq!(
            body,
            &json!({ "command": "review", "arguments": "HEAD~2", "model": "xai/grok-4.5" })
        );
    }

    #[tokio::test]
    async fn compact_needs_a_session_and_summarizes_a_fork_of_it() {
        let server = server().await;
        let (result, lines) = run(&server, "/compact", None).await;
        result.unwrap();
        assert_eq!(kinds(&lines), vec!["slash_command_result", "done"]);
        assert_eq!(result_text(&lines), format_no_session());

        server
            .on(
                "POST /session/ses_old/fork",
                Reply::Json(200, json!({ "id": "ses_f" })),
            )
            .on(
                "GET /event",
                Reply::SseAfter {
                    route: "POST /session/ses_f/summarize".into(),
                    count: 1,
                    frames: vec![sse(
                        &json!({ "type": "session.idle", "properties": { "sessionID": "ses_f" } }),
                    )],
                },
            )
            .on(
                "POST /session/ses_f/summarize",
                Reply::Json(200, json!(true)),
            );
        let (result, lines) = run(&server, "/compact", Some("ses_old")).await;
        result.unwrap();
        assert_eq!(lines[0]["session_id"], "ses_f");
        assert_eq!(kinds(&lines).last().map(String::as_str), Some("done"));
        assert_eq!(
            server.requests_to("POST /session/ses_f/summarize")[0].body,
            json!({ "providerID": "xai", "modelID": "grok-4.5", "auto": false })
        );
    }
}
