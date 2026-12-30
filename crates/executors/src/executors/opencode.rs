use std::{path::Path, sync::Arc, time::Duration};

use async_trait::async_trait;
use command_group::{AsyncCommandGroup, AsyncGroupChild};
use derivative::Derivative;
use futures::StreamExt;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use tokio::{io::AsyncBufReadExt, process::Command};
use ts_rs::TS;
use workspace_utils::msg_store::MsgStore;

use crate::{
    approvals::ExecutorApprovalService,
    command::{CmdOverrides, CommandBuildError, CommandBuilder, apply_overrides},
    env::ExecutionEnv,
    executors::{
        AvailabilityInfo, CodingAgent, DiscoveredModel, ExecutorError, ExecutorExitResult,
        ModelDiscovery, SpawnedChild, StandardCodingAgentExecutor,
        opencode::types::OpencodeExecutorEvent,
    },
    logs::utils::patch,
    stdout_dup::create_stdout_pipe_writer,
};

mod models;
mod normalize_logs;
mod sdk;
mod slash_commands;
mod types;

#[cfg(test)]
mod fake_server;

use sdk::{LogWriter, RunConfig, generate_server_password, run_session, run_slash_command};
use slash_commands::{OpencodeSlashCommand, hardcoded_slash_commands};

pub(crate) const OPENCODE_BASE_COMMAND: &str = "npx -y opencode-ai@1.18.15";

/// Parse the output of `opencode models`, one `provider/model` per line.
///
/// OpenCode lists every model of every configured provider — hundreds of
/// entries, including non-coding ones — so the UI selector is searchable rather
/// than a flat dropdown. Deliberately no provider allow-list here: filtering
/// would reintroduce exactly the hand-maintained staleness runtime discovery
/// exists to remove.
fn parse_model_lines(output: &str) -> Vec<DiscoveredModel> {
    let mut models = Vec::new();
    let mut seen = std::collections::HashSet::new();

    // NO_COLOR is set for the probe, but honouring it is the CLI's choice; an id
    // with escape bytes in it would be passed to `--model` verbatim.
    let output = crate::model_discovery::strip_ansi(output);

    for line in output.lines() {
        let line = line.trim();
        // Entries are always `provider/model`; anything else is a banner,
        // warning or npx noise.
        if line.is_empty() || !line.contains('/') || line.contains(char::is_whitespace) {
            continue;
        }
        if !seen.insert(line.to_string()) {
            continue;
        }
        models.push(DiscoveredModel::from_id(line));
    }

    models
}

#[derive(Derivative, Clone, Serialize, Deserialize, TS, JsonSchema)]
#[derivative(Debug, PartialEq)]
pub struct Opencode {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variant: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none", alias = "mode")]
    pub agent: Option<String>,
    /// Auto-approve agent actions
    #[serde(default = "default_to_true")]
    pub auto_approve: bool,
    /// Enable auto-compaction when the context length approaches the model's context window limit
    #[serde(default = "default_to_true")]
    pub auto_compact: bool,
    #[serde(flatten)]
    pub cmd: CmdOverrides,
    #[serde(skip)]
    #[ts(skip)]
    #[derivative(Debug = "ignore", PartialEq = "ignore")]
    pub approvals: Option<Arc<dyn ExecutorApprovalService>>,
}

/// Represents a spawned OpenCode server with its base URL
struct OpencodeServer {
    #[allow(unused)]
    child: Option<AsyncGroupChild>,
    base_url: String,
    server_password: ServerPassword,
}

impl Drop for OpencodeServer {
    fn drop(&mut self) {
        // kill the process properly using the kill helper as the native kill_on_drop doesn't work reliably causing orphaned processes and memory leaks
        if let Some(mut child) = self.child.take() {
            tokio::spawn(async move {
                let _ = workspace_utils::process::kill_process_group(&mut child).await;
            });
        }
    }
}

type ServerPassword = String;

impl Opencode {
    fn build_command_builder(&self) -> Result<CommandBuilder, CommandBuildError> {
        let builder = CommandBuilder::new(OPENCODE_BASE_COMMAND)
            // Pass hostname/port as separate args so OpenCode treats them as explicitly set
            // (it checks `process.argv.includes(\"--port\")` / `\"--hostname\"`).
            .extend_params(["serve", "--hostname", "127.0.0.1", "--port", "0"]);
        apply_overrides(builder, &self.cmd)
    }

    /// Compute a cache key for model context windows based on configuration that can affect the list of available models.
    fn compute_models_cache_key(&self) -> String {
        serde_json::to_string(&self.cmd).unwrap_or_default()
    }

    /// Common boilerplate for spawning an OpenCode server process.
    async fn spawn_server_process(
        &self,
        current_dir: &Path,
        env: &ExecutionEnv,
    ) -> Result<(AsyncGroupChild, ServerPassword), ExecutorError> {
        let command_parts = self.build_command_builder()?.build_initial()?;
        let (program_path, args) = command_parts.into_resolved().await?;

        let server_password = generate_server_password();

        let mut command = Command::new(program_path);
        command
            .kill_on_drop(true)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .current_dir(current_dir)
            .env("NPM_CONFIG_LOGLEVEL", "error")
            .env("NODE_NO_WARNINGS", "1")
            .env("NO_COLOR", "1")
            .env("OPENCODE_SERVER_USERNAME", "opencode")
            .env("OPENCODE_SERVER_PASSWORD", &server_password)
            .args(&args);

        env.clone()
            .with_profile(&self.cmd)
            .apply_to_command(&mut command);

        let child = command.group_spawn()?;

        Ok((child, server_password))
    }

    /// Handles process spawning, waiting for the server URL
    async fn spawn_server(
        &self,
        current_dir: &Path,
        env: &ExecutionEnv,
    ) -> Result<OpencodeServer, ExecutorError> {
        let (mut child, server_password) = self.spawn_server_process(current_dir, env).await?;
        let server_stdout = child.inner().stdout.take().ok_or_else(|| {
            ExecutorError::Io(std::io::Error::other("OpenCode server missing stdout"))
        })?;

        let base_url = wait_for_server_url(server_stdout, None).await?;

        Ok(OpencodeServer {
            child: Some(child),
            base_url,
            server_password,
        })
    }

    async fn spawn_inner(
        &self,
        current_dir: &Path,
        prompt: &str,
        resume_session: Option<&str>,
        env: &ExecutionEnv,
    ) -> Result<SpawnedChild, ExecutorError> {
        let slash_command = OpencodeSlashCommand::parse(prompt);
        let prompt = prompt.to_string();

        let (mut child, server_password) = self.spawn_server_process(current_dir, env).await?;
        let server_stdout = child.inner().stdout.take().ok_or_else(|| {
            ExecutorError::Io(std::io::Error::other("OpenCode server missing stdout"))
        })?;

        let stdout = create_stdout_pipe_writer(&mut child)?;
        let log_writer = LogWriter::new(stdout);

        let (exit_signal_tx, exit_signal_rx) = tokio::sync::oneshot::channel();
        let cancel = tokio_util::sync::CancellationToken::new();

        // Prepare config values that will be moved into the spawned task
        let directory = current_dir.to_string_lossy().to_string();
        // auto_approve only skips tool-permission prompts. Dropping the service
        // here also drops question.asked: the card renders with no answer
        // buttons and the call is rejected as unavailable.
        let approvals = approvals_for_session(self.auto_approve, self.approvals.clone());
        let model = self.model.clone();
        let model_variant = self.variant.clone();
        let agent = self.agent.clone();
        let auto_approve = self.auto_approve;
        let resume_session_id = resume_session.map(|s| s.to_string());
        let models_cache_key = self.compute_models_cache_key();
        let cancel_for_task = cancel.clone();
        let commit_reminder = env.commit_reminder;
        let commit_reminder_prompt = env.commit_reminder_prompt.clone();
        let repo_context = env.repo_context.clone();

        tokio::spawn(async move {
            // Wait for server to print listening URL
            let base_url = match wait_for_server_url(server_stdout, Some(log_writer.clone())).await
            {
                Ok(url) => url,
                Err(err) => {
                    let _ = log_writer
                        .log_error(format!("OpenCode startup error: {err}"))
                        .await;
                    let _ = exit_signal_tx.send(ExecutorExitResult::Failure);
                    return;
                }
            };

            let config = RunConfig {
                base_url,
                directory,
                prompt,
                resume_session_id,
                model,
                model_variant,
                agent,
                approvals,
                auto_approve,
                server_password,
                models_cache_key,
                commit_reminder,
                commit_reminder_prompt,
                repo_context,
            };

            let result = match slash_command {
                Some(command) => {
                    run_slash_command(config, log_writer.clone(), command, cancel_for_task).await
                }
                None => run_session(config, log_writer.clone(), cancel_for_task).await,
            };
            let exit_result = match result {
                Ok(()) => ExecutorExitResult::Success,
                Err(err) => {
                    let _ = log_writer
                        .log_error(format!("OpenCode executor error: {err}"))
                        .await;
                    ExecutorExitResult::Failure
                }
            };
            let _ = exit_signal_tx.send(exit_result);
        });

        Ok(SpawnedChild {
            child,
            exit_signal: Some(exit_signal_rx),
            cancel: Some(cancel),
        })
    }
}

fn format_tail(captured: Vec<String>) -> String {
    captured
        .into_iter()
        .rev()
        .take(12)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect::<Vec<_>>()
        .join("\n")
}

async fn wait_for_server_url(
    stdout: tokio::process::ChildStdout,
    log_writer: Option<LogWriter>,
) -> Result<String, ExecutorError> {
    let mut lines = tokio::io::BufReader::new(stdout).lines();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(180);
    let mut captured: Vec<String> = Vec::new();

    loop {
        if tokio::time::Instant::now() > deadline {
            return Err(ExecutorError::Io(std::io::Error::other(format!(
                "Timed out waiting for OpenCode server to print listening URL.\nServer output tail:\n{}",
                format_tail(captured)
            ))));
        }

        let line = match tokio::time::timeout_at(deadline, lines.next_line()).await {
            Ok(Ok(Some(line))) => line,
            Ok(Ok(None)) => {
                return Err(ExecutorError::Io(std::io::Error::other(format!(
                    "OpenCode server exited before printing listening URL.\nServer output tail:\n{}",
                    format_tail(captured)
                ))));
            }
            Ok(Err(err)) => return Err(ExecutorError::Io(err)),
            Err(_) => continue,
        };

        if let Some(log_writer) = &log_writer {
            log_writer
                .log_event(&OpencodeExecutorEvent::StartupLog {
                    message: line.clone(),
                })
                .await?;
        }
        if captured.len() < 64 {
            captured.push(line.clone());
        }

        if let Some(url) = line.trim().strip_prefix("opencode server listening on ") {
            // Keep draining stdout to avoid backpressure on the server, but don't block startup.
            tokio::spawn(async move {
                let mut lines = tokio::io::BufReader::new(lines.into_inner()).lines();
                while let Ok(Some(_)) = lines.next_line().await {}
            });
            return Ok(url.trim().to_string());
        }
    }
}

#[async_trait]
impl StandardCodingAgentExecutor for Opencode {
    fn use_approvals(&mut self, approvals: Arc<dyn ExecutorApprovalService>) {
        self.approvals = Some(approvals);
    }

    async fn available_slash_commands(
        &self,
        current_dir: &Path,
    ) -> Result<futures::stream::BoxStream<'static, json_patch::Patch>, ExecutorError> {
        let defaults = hardcoded_slash_commands();
        let this = self.clone();
        let current_dir = current_dir.to_path_buf();

        let initial = patch::slash_commands(defaults.clone(), true, None);

        let discovery_stream = futures::stream::once(async move {
            match this.discover_slash_commands(&current_dir).await {
                Ok(commands) => patch::slash_commands(commands, false, None),
                Err(e) => {
                    tracing::warn!("Failed to discover OpenCode slash commands: {}", e);
                    patch::slash_commands(defaults, false, Some(e.to_string()))
                }
            }
        });

        Ok(Box::pin(
            futures::stream::once(async move { initial }).chain(discovery_stream),
        ))
    }

    async fn spawn(
        &self,
        current_dir: &Path,
        prompt: &str,
        env: &ExecutionEnv,
    ) -> Result<SpawnedChild, ExecutorError> {
        let env = setup_permissions_env(self.auto_approve, env);
        let env = setup_compaction_env(self.auto_compact, &env);
        let env = setup_mcp_timeout_env(&env);
        self.spawn_inner(current_dir, prompt, None, &env).await
    }

    async fn spawn_follow_up(
        &self,
        current_dir: &Path,
        prompt: &str,
        session_id: &str,
        _reset_to_message_id: Option<&str>,
        env: &ExecutionEnv,
    ) -> Result<SpawnedChild, ExecutorError> {
        let env = setup_permissions_env(self.auto_approve, env);
        let env = setup_compaction_env(self.auto_compact, &env);
        let env = setup_mcp_timeout_env(&env);
        self.spawn_inner(current_dir, prompt, Some(session_id), &env)
            .await
    }

    fn normalize_logs(&self, msg_store: Arc<MsgStore>, worktree_path: &Path) {
        normalize_logs::normalize_logs(msg_store, worktree_path);
    }

    fn default_mcp_config_path(&self) -> Option<std::path::PathBuf> {
        #[cfg(not(windows))]
        {
            let base_dirs = xdg::BaseDirectories::with_prefix("opencode");
            // First try opencode.json, then opencode.jsonc
            base_dirs
                .get_config_file("opencode.json")
                .filter(|p| p.exists())
                .or_else(|| base_dirs.get_config_file("opencode.jsonc"))
        }
        #[cfg(windows)]
        {
            let config_dir = std::env::var("XDG_CONFIG_HOME")
                .map(std::path::PathBuf::from)
                .ok()
                .or_else(|| dirs::home_dir().map(|p| p.join(".config")))
                .map(|p| p.join("opencode"))?;

            let path = Some(config_dir.join("opencode.json"))
                .filter(|p| p.exists())
                .unwrap_or_else(|| config_dir.join("opencode.jsonc"));
            Some(path)
        }
    }

    async fn discover_models(&self) -> Result<Option<ModelDiscovery>, ExecutorError> {
        let builder = apply_overrides(
            CommandBuilder::new(OPENCODE_BASE_COMMAND).extend_params(["models"]),
            &self.cmd,
        )?;
        let output = crate::model_discovery::capture_listing(
            builder.build_initial()?,
            self.cmd.env.as_ref(),
        )
        .await?;
        let models = parse_model_lines(&output);
        if models.is_empty() {
            return Ok(None);
        }
        // OpenCode resolves provider credentials from its own config, so the
        // list it prints is already the authoritative one for this machine.
        Ok(Some(ModelDiscovery::new(models, true)))
    }

    fn config_for_model(
        &self,
        model: &DiscoveredModel,
        _effort: Option<&str>,
    ) -> Option<CodingAgent> {
        Some(CodingAgent::Opencode(Self {
            model: Some(model.id.clone()),
            ..self.clone()
        }))
    }

    fn get_availability_info(&self) -> AvailabilityInfo {
        let mcp_config_found = self
            .default_mcp_config_path()
            .map(|p| p.exists())
            .unwrap_or(false);

        // Check multiple installation indicator paths:
        // 1. XDG config dir: $XDG_CONFIG_HOME/opencode
        // 2. XDG data dir: $XDG_DATA_HOME/opencode
        // 3. XDG state dir: $XDG_STATE_HOME/opencode
        // 4. OpenCode CLI home: ~/.opencode
        #[cfg(not(windows))]
        let installation_indicator_found = {
            let base_dirs = xdg::BaseDirectories::with_prefix("opencode");

            let config_dir_exists = base_dirs
                .get_config_home()
                .map(|config| config.exists())
                .unwrap_or(false);

            let data_dir_exists = base_dirs
                .get_data_home()
                .map(|data| data.exists())
                .unwrap_or(false);

            let state_dir_exists = base_dirs
                .get_state_home()
                .map(|state| state.exists())
                .unwrap_or(false);

            config_dir_exists || data_dir_exists || state_dir_exists
        };

        #[cfg(windows)]
        let installation_indicator_found = std::env::var("XDG_CONFIG_HOME")
            .ok()
            .map(std::path::PathBuf::from)
            .and_then(|p| p.join("opencode").exists().then_some(()))
            .or_else(|| {
                dirs::home_dir()
                    .and_then(|p| p.join(".config").join("opencode").exists().then_some(()))
            })
            .is_some();

        let home_opencode_exists = dirs::home_dir()
            .map(|home| home.join(".opencode").exists())
            .unwrap_or(false);

        if mcp_config_found || installation_indicator_found || home_opencode_exists {
            AvailabilityInfo::InstallationFound
        } else {
            AvailabilityInfo::NotFound
        }
    }
}

fn default_to_true() -> bool {
    true
}

fn approvals_for_session(
    auto_approve: bool,
    approvals: Option<Arc<dyn ExecutorApprovalService>>,
) -> Option<Arc<dyn ExecutorApprovalService>> {
    let _ = auto_approve;
    approvals
}

fn setup_permissions_env(auto_approve: bool, env: &ExecutionEnv) -> ExecutionEnv {
    let mut env = env.clone();

    let permissions = match env.get("OPENCODE_PERMISSION") {
        Some(existing) => merge_question_ask(existing),
        None => build_default_permissions(auto_approve),
    };

    env.insert("OPENCODE_PERMISSION", &permissions);
    env
}

/// Older OpenCode builds route the question tool through `permission.asked`.
/// It must be `ask`, not `deny`: on `deny` OpenCode rejects the call internally
/// and LR never sees an event. On `ask`, LR can redirect to the MCP tool.
/// OpenCode 1.18+ emits `question.asked` instead; that path is answered directly.
const QUESTION_PERMISSION: &str = "ask";

fn build_default_permissions(auto_approve: bool) -> String {
    if auto_approve {
        format!(r#"{{"question":"{QUESTION_PERMISSION}"}}"#)
    } else {
        format!(
            r#"{{"edit":"ask","bash":"ask","webfetch":"ask","doom_loop":"ask","external_directory":"ask","question":"{QUESTION_PERMISSION}"}}"#
        )
    }
}

fn merge_question_ask(existing_json: &str) -> String {
    let mut permissions: Map<String, serde_json::Value> =
        serde_json::from_str(existing_json.trim()).unwrap_or_default();

    permissions.insert(
        "question".to_string(),
        serde_json::Value::String(QUESTION_PERMISSION.to_string()),
    );

    serde_json::to_string(&permissions)
        .unwrap_or_else(|_| format!(r#"{{"question":"{QUESTION_PERMISSION}"}}"#))
}

/// OpenCode's MCP client defaults to 60s and kills `ask_user_question` before a
/// person can answer. One hour is long enough to wait without leaving the call
/// open forever.
const OPENCODE_MCP_TIMEOUT_MS: u64 = 60 * 60 * 1000;

fn setup_mcp_timeout_env(env: &ExecutionEnv) -> ExecutionEnv {
    let mut env = env.clone();
    let merged = merge_mcp_timeout(env.get("OPENCODE_CONFIG_CONTENT").map(String::as_str));
    env.insert("OPENCODE_CONFIG_CONTENT", merged);
    env
}

fn merge_mcp_timeout(existing_json: Option<&str>) -> String {
    let mut config: Map<String, Value> = existing_json
        .and_then(|value| serde_json::from_str(value.trim()).ok())
        .unwrap_or_default();
    let mut experimental = config
        .remove("experimental")
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default();
    experimental.insert(
        "mcp_timeout".to_string(),
        Value::from(OPENCODE_MCP_TIMEOUT_MS),
    );
    config.insert("experimental".to_string(), Value::Object(experimental));
    serde_json::to_string(&config)
        .unwrap_or_else(|_| r#"{"experimental":{"mcp_timeout":3600000}}"#.to_string())
}

fn setup_compaction_env(auto_compact: bool, env: &ExecutionEnv) -> ExecutionEnv {
    if !auto_compact {
        return env.clone();
    }

    let mut env = env.clone();
    let merged = merge_compaction_config(env.get("OPENCODE_CONFIG_CONTENT").map(String::as_str));
    env.insert("OPENCODE_CONFIG_CONTENT", merged);
    env
}

fn merge_compaction_config(existing_json: Option<&str>) -> String {
    let mut config: Map<String, Value> = existing_json
        .and_then(|value| serde_json::from_str(value.trim()).ok())
        .unwrap_or_default();

    let mut compaction = config
        .remove("compaction")
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default();
    compaction.insert("auto".to_string(), Value::Bool(true));
    config.insert("compaction".to_string(), Value::Object(compaction));

    serde_json::to_string(&config).unwrap_or_else(|_| r#"{"compaction":{"auto":true}}"#.to_string())
}

#[cfg(test)]
mod model_discovery_tests {
    use super::*;

    /// Excerpt captured verbatim from `opencode models` (opencode-ai 1.18.15).
    const SAMPLE: &str = "opencode/big-pickle
opencode/deepseek-v4-flash-free
xai/grok-4.5
xai/grok-imagine-video-1.5
";

    #[test]
    fn parses_provider_slash_model_lines() {
        let models = parse_model_lines(SAMPLE);
        let ids: Vec<&str> = models.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(
            ids,
            vec![
                "opencode/big-pickle",
                "opencode/deepseek-v4-flash-free",
                "xai/grok-4.5",
                // No allow-list: non-coding models come through too, and the
                // searchable selector is what makes that usable.
                "xai/grok-imagine-video-1.5",
            ]
        );
    }

    #[test]
    fn ignores_banners_blank_lines_and_duplicates() {
        let models = parse_model_lines(
            "\nFetching models...\nAvailable:\nxai/grok-4.5\nxai/grok-4.5\nnot-a-model\n",
        );
        let ids: Vec<&str> = models.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, vec!["xai/grok-4.5"]);
    }

    #[test]
    fn opencode_models_have_no_effort_dimension() {
        // OpenCode selects models by full `provider/model` id; effort isn't a
        // separate axis, so variants must not be crossed with effort levels.
        let models = parse_model_lines(SAMPLE);
        assert!(models.iter().all(|m| m.effort_levels.is_empty()));
    }

    // -----------------------------------------------------------------------
    // Divergence: the listing format will change
    // -----------------------------------------------------------------------

    #[test]
    fn parses_the_shared_real_fixture() {
        // Captured from `opencode models` on 2026-10-07.
        use crate::model_discovery::fixtures::OPENCODE_MODELS;

        let models = parse_model_lines(OPENCODE_MODELS);
        assert_eq!(models.len(), 6);
        assert!(
            models.iter().all(|m| m.id.contains('/')),
            "every id is provider-qualified: {models:?}"
        );
        assert_eq!(models[0].id, "opencode/big-pickle");
        assert_eq!(models[5].id, "github-copilot/gpt-5.2");
    }

    #[test]
    fn a_labelled_format_would_not_produce_junk_ids() {
        // If opencode starts annotating lines the way cursor-agent does, the
        // whitespace guard drops them rather than inventing ids with spaces.
        // Losing models is recoverable (static list stands); fabricating
        // unusable variants is not.
        let models = parse_model_lines(
            "anthropic/claude-sonnet-5 - Claude Sonnet 5\nxai/grok-4.5 (default)\n",
        );
        assert!(
            models.iter().all(|m| !m.id.contains(char::is_whitespace)),
            "got {models:?}"
        );
    }

    #[test]
    fn a_json_listing_yields_nothing_rather_than_garbage() {
        // JSON is the likeliest future format. Brace and quote tokens contain no
        // whitespace, so this checks they can't slip past the filter as ids.
        let models = parse_model_lines("{\n\"models\":[\n\"anthropic/claude-sonnet-5\"\n]\n}\n");
        assert!(
            models
                .iter()
                .all(|m| !m.id.contains('{') && !m.id.contains('}')),
            "punctuation must not become a model id: {models:?}"
        );
    }

    #[test]
    fn ansi_decorated_output_does_not_leak_escape_codes_into_ids() {
        // The probe sets NO_COLOR, but a future release might colour anyway.
        // An id carrying escape bytes would be passed to --model verbatim.
        let models = parse_model_lines("\u{1b}[32manthropic/claude-sonnet-5\u{1b}[0m\n");
        for model in &models {
            assert!(
                !model.id.contains('\u{1b}'),
                "escape sequence leaked into id {:?}",
                model.id
            );
        }
    }

    #[test]
    fn an_empty_listing_yields_no_models() {
        assert!(parse_model_lines("").is_empty());
        assert!(parse_model_lines("\n\n  \n").is_empty());
    }
}

/// Live smoke test against the installed OpenCode CLI. Ignored by default; run with
/// `cargo test -p executors opencode_models_live -- --ignored --nocapture`.
#[cfg(test)]
mod live_tests {
    use super::*;
    use crate::model_discovery::{expand_variants, variant_key};

    #[tokio::test]
    #[ignore = "spawns the real opencode CLI"]
    async fn opencode_models_live() {
        let agent = Opencode {
            model: None,
            variant: None,
            agent: None,
            auto_approve: true,
            auto_compact: true,
            cmd: Default::default(),
            approvals: None,
        };

        let discovery = agent
            .discover_models()
            .await
            .expect("discovery runs")
            .expect("opencode supports discovery");
        assert!(!discovery.models.is_empty());

        let variants = expand_variants(&CodingAgent::Opencode(agent), &discovery.models);
        assert_eq!(variants.len(), discovery.models.len());

        println!(
            "{} models -> {} variants",
            discovery.models.len(),
            variants.len()
        );
        for variant in variants.iter().take(5) {
            println!(
                "  {} = {} ({})",
                variant.key, variant.label, variant.model_id
            );
        }

        // Synthesized keys must be fixed points of the load-time normalisation,
        // or they would be silently rewritten and stop matching their configs.
        for variant in &variants {
            assert_eq!(variant.key, variant_key(&variant.model_id, None));
            assert_ne!(variant.key, "DEFAULT");
        }
    }
}

/// Measures how OpenCode behaves under LR, for
/// docs/design/agent-run-lifecycle.md. Drives LR's real executor: spawns it as
/// LR does, prints the log LR would store and the server's process tree over
/// time, waits for the executor's "run finished" signal, then kills the process
/// group the way LR's exit monitor does and reports what survives.
///
/// `LR_PROBE_PROMPT='…' cargo test -p executors --lib opencode_run_probe -- --ignored --nocapture`
/// Put the word `probe-marker` in any command you want followed after the kill.
#[cfg(all(test, target_os = "linux"))]
mod run_probe {
    use std::time::{Duration, Instant};

    use tokio::io::{AsyncBufReadExt, BufReader};

    use super::*;
    use crate::env::{ExecutionEnv, RepoContext};

    fn snapshot(root: u32, marker: &str) -> String {
        let out = std::process::Command::new("ps")
            .args(["-eo", "pid,ppid,pgid,sid,etimes,args"])
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout).to_string();
        let rows: Vec<Vec<&str>> = text
            .lines()
            .skip(1)
            .map(|l| l.split_whitespace().collect::<Vec<_>>())
            .filter(|f| f.len() >= 6)
            .collect();
        // `root == 0` means "only processes carrying the marker".
        let mut members = if root == 0 {
            vec![]
        } else {
            vec![root.to_string()]
        };
        loop {
            let before = members.len();
            for r in &rows {
                if members.iter().any(|m| m == r[1]) && !members.iter().any(|m| m == r[0]) {
                    members.push(r[0].to_string());
                }
            }
            if members.len() == before {
                break;
            }
        }
        rows.iter()
            .filter(|r| members.iter().any(|m| m == r[0]) || r[5..].join(" ").contains(marker))
            .map(|r| {
                format!(
                    "    pid={} ppid={} pgid={} sid={} age={}s  {}",
                    r[0],
                    r[1],
                    r[2],
                    r[3],
                    r[4],
                    r[5..].join(" ").chars().take(150).collect::<String>()
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "spawns the real opencode CLI and spends a model request"]
    async fn opencode_run_probe() {
        let prompt = std::env::var("LR_PROBE_PROMPT").expect("set LR_PROBE_PROMPT");
        let repo =
            std::path::PathBuf::from(format!("/var/tmp/lr-oc-probe-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&repo).unwrap();
        std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(&repo)
            .status()
            .unwrap();

        let agent: Opencode =
            serde_json::from_value(serde_json::json!({ "auto_approve": true })).unwrap();
        // Tagged and tracked the way LR's container does it.
        let execution_id = uuid::Uuid::new_v4();
        let workspace_id = uuid::Uuid::new_v4();
        let mut env =
            ExecutionEnv::new(RepoContext::new(repo.clone(), vec![]), false, String::new());
        env.insert(
            workspace_utils::background_processes::EXECUTION_ID_ENV,
            execution_id.to_string(),
        );
        let tracker = workspace_utils::background_processes::BackgroundProcessTracker::new();
        tracker.spawn_poller();
        let t0 = Instant::now();
        let mut spawned = agent.spawn(&repo, &prompt, &env).await.expect("spawn");
        let pid = spawned.child.inner().id().unwrap();
        tracker.register_agent(execution_id, workspace_id, pid as i32);
        println!("{:7.1}s  server pid {pid}", t0.elapsed().as_secs_f32());

        let stdout = spawned.child.inner().stdout.take().unwrap();
        let reader = tokio::spawn(async move {
            let mut lines = BufReader::new(stdout).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                println!("{:7.1}s  LOG {line}", t0.elapsed().as_secs_f32());
            }
        });

        let mut exit = spawned
            .exit_signal
            .take()
            .expect("opencode has an exit signal");
        let mut next_snap = Duration::from_secs(10);
        let result = loop {
            tokio::select! {
                r = &mut exit => break Some(r),
                _ = tokio::time::sleep(Duration::from_millis(500)) => {
                    if t0.elapsed() >= next_snap {
                        println!("{:7.1}s  PS\n{}", t0.elapsed().as_secs_f32(), snapshot(pid, "probe-marker"));
                        next_snap += Duration::from_secs(15);
                    }
                    if t0.elapsed() > Duration::from_secs(420) { break None; }
                }
            }
        };
        println!(
            "{:7.1}s  EXIT SIGNAL {result:?}",
            t0.elapsed().as_secs_f32()
        );
        println!(
            "{:7.1}s  PS at exit signal\n{}",
            t0.elapsed().as_secs_f32(),
            snapshot(pid, "probe-marker")
        );

        // What LR's exit monitor does next.
        tracker.scan().await;
        let _ = workspace_utils::process::kill_process_group(&mut spawned.child).await;
        tracker.unregister_agent(&execution_id);
        tokio::time::sleep(Duration::from_secs(5)).await;
        tracker.scan().await;
        tokio::time::sleep(Duration::from_secs(10)).await; // past the 10 s listing age
        println!(
            "{:7.1}s  TRACKER after the run: {:?} (has jobs: {})",
            t0.elapsed().as_secs_f32(),
            tracker.list(workspace_id),
            tracker.has_jobs(execution_id)
        );
        println!(
            "{:7.1}s  PS 5s after group kill (marker only)\n{}",
            t0.elapsed().as_secs_f32(),
            snapshot(0, "probe-marker")
        );
        reader.abort();
        let _ = std::fs::remove_dir_all(&repo);
    }
}

#[cfg(test)]
mod question_permission_tests {
    use super::*;

    /// `deny` makes OpenCode reject its question tool internally, so LR never
    /// sees an event and cannot redirect the agent to the MCP tool. `ask` is what
    /// routes the call to LR.
    #[test]
    fn auto_approve_keeps_the_approval_service_so_questions_can_be_answered() {
        use crate::approvals::NoopExecutorApprovalService;

        let service: Arc<dyn ExecutorApprovalService> = Arc::new(NoopExecutorApprovalService);
        assert!(
            approvals_for_session(true, Some(service.clone())).is_some(),
            "auto-approve must not drop the service; question.asked needs it"
        );
        assert!(approvals_for_session(false, Some(service)).is_some());
        assert!(approvals_for_session(true, None).is_none());
    }

    #[test]
    fn the_question_tool_is_routed_to_lr_not_denied() {
        for auto_approve in [true, false] {
            let permissions: Map<String, serde_json::Value> =
                serde_json::from_str(&build_default_permissions(auto_approve)).expect("json");
            assert_eq!(
                permissions.get("question").and_then(|v| v.as_str()),
                Some("ask"),
                "auto_approve={auto_approve}"
            );
        }
    }

    #[test]
    fn a_users_own_permissions_are_preserved_apart_from_question() {
        let merged = merge_question_ask(r#"{"edit":"allow","question":"deny"}"#);
        let permissions: Map<String, serde_json::Value> =
            serde_json::from_str(&merged).expect("json");

        // The user's unrelated choices survive...
        assert_eq!(
            permissions.get("edit").and_then(|v| v.as_str()),
            Some("allow")
        );
        // ...but `question` is taken over, because a denied question tool leaves
        // the agent with no way to reach the user at all.
        assert_eq!(
            permissions.get("question").and_then(|v| v.as_str()),
            Some("ask")
        );
    }

    #[test]
    fn unparseable_permissions_still_route_the_question_tool() {
        let permissions: Map<String, serde_json::Value> =
            serde_json::from_str(&merge_question_ask("not json at all")).expect("json");
        assert_eq!(
            permissions.get("question").and_then(|v| v.as_str()),
            Some("ask")
        );
    }
}

#[cfg(test)]
mod config_tests {
    use super::*;
    use crate::env::RepoContext;

    fn agent(json: Value) -> Opencode {
        serde_json::from_value(json).expect("opencode config")
    }

    fn env() -> ExecutionEnv {
        ExecutionEnv::new(RepoContext::default(), false, String::new())
    }

    fn json_of(s: &str) -> Value {
        serde_json::from_str(s).expect("json")
    }

    #[test]
    fn config_defaults_and_the_mode_alias() {
        let a = agent(serde_json::json!({}));
        assert!(a.auto_approve && a.auto_compact);
        assert_eq!(a.agent, None);

        let a = agent(serde_json::json!({
            "model": "xai/grok-4.5", "variant": "high", "mode": "plan",
            "auto_approve": false, "auto_compact": false,
            "additional_params": ["--print-logs"]
        }));
        assert_eq!(a.agent.as_deref(), Some("plan"));
        assert!(!a.auto_approve && !a.auto_compact);
        // Serialised back under the current name, without unset fields.
        let back = serde_json::to_value(&a).unwrap();
        assert_eq!(back["agent"], "plan");
        assert!(back.get("mode").is_none());
        assert_eq!(
            back["additional_params"],
            serde_json::json!(["--print-logs"])
        );
    }

    #[test]
    fn server_command_listens_on_a_random_local_port() {
        let parts = agent(serde_json::json!({}))
            .build_command_builder()
            .unwrap()
            .build_initial()
            .unwrap();
        let debug = format!("{parts:?}");
        for arg in [
            "opencode-ai@",
            "serve",
            "--hostname",
            "127.0.0.1",
            "--port",
            "\"0\"",
        ] {
            assert!(debug.contains(arg), "{arg} missing from {debug}");
        }

        let parts = agent(serde_json::json!({
            "base_command_override": "/opt/opencode",
            "additional_params": ["--log-level", "DEBUG"]
        }))
        .build_command_builder()
        .unwrap()
        .build_initial()
        .unwrap();
        let debug = format!("{parts:?}");
        assert!(
            debug.contains("/opt/opencode") && !debug.contains("npx"),
            "{debug}"
        );
        assert!(debug.contains("DEBUG"), "{debug}");
    }

    #[test]
    fn models_cache_key_tracks_the_command_overrides() {
        let plain = agent(serde_json::json!({})).compute_models_cache_key();
        let with_env = agent(serde_json::json!({ "env": { "OPENAI_API_KEY": "x" } }))
            .compute_models_cache_key();
        // Model choice does not change which models exist.
        let other_model =
            agent(serde_json::json!({ "model": "xai/grok-4.5" })).compute_models_cache_key();
        assert_ne!(plain, with_env);
        assert_eq!(plain, other_model);
    }

    #[test]
    fn config_for_model_only_swaps_the_model() {
        let base = agent(serde_json::json!({ "variant": "high", "auto_approve": false }));
        let model = DiscoveredModel::from_id("xai/grok-4.5");
        match base.config_for_model(&model, Some("ignored")) {
            Some(CodingAgent::Opencode(o)) => {
                assert_eq!(o.model.as_deref(), Some("xai/grok-4.5"));
                assert_eq!(o.variant.as_deref(), Some("high"));
                assert!(!o.auto_approve);
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn default_permissions_ask_for_risky_tools_unless_auto_approved() {
        let strict = json_of(&build_default_permissions(false));
        for key in [
            "edit",
            "bash",
            "webfetch",
            "doom_loop",
            "external_directory",
            "question",
        ] {
            assert_eq!(strict[key], "ask", "{key}");
        }
        assert_eq!(
            json_of(&build_default_permissions(true)),
            serde_json::json!({ "question": "ask" })
        );

        let set = setup_permissions_env(false, &env());
        assert_eq!(
            json_of(set.get("OPENCODE_PERMISSION").unwrap())["bash"],
            "ask"
        );

        let mut user = env();
        user.insert("OPENCODE_PERMISSION", r#"{"bash":"allow"}"#);
        let merged = setup_permissions_env(false, &user);
        assert_eq!(
            json_of(merged.get("OPENCODE_PERMISSION").unwrap()),
            serde_json::json!({ "bash": "allow", "question": "ask" })
        );
    }

    #[test]
    fn config_content_gains_compaction_and_mcp_timeout_without_losing_user_settings() {
        assert_eq!(
            json_of(&merge_compaction_config(None)),
            serde_json::json!({ "compaction": { "auto": true } })
        );
        assert_eq!(
            json_of(&merge_compaction_config(Some(
                r#" {"theme":"dark","compaction":{"auto":false,"prune":true}} "#
            ))),
            serde_json::json!({ "theme": "dark", "compaction": { "auto": true, "prune": true } })
        );
        // Non-object compaction or unparseable content is replaced.
        assert_eq!(
            json_of(&merge_compaction_config(Some(r#"{"compaction":7}"#))),
            serde_json::json!({ "compaction": { "auto": true } })
        );
        assert_eq!(
            json_of(&merge_compaction_config(Some("not json"))),
            serde_json::json!({ "compaction": { "auto": true } })
        );

        assert_eq!(
            json_of(&merge_mcp_timeout(Some(r#"{"experimental":{"x":1}}"#))),
            serde_json::json!({ "experimental": { "x": 1, "mcp_timeout": 3_600_000 } })
        );
        assert_eq!(
            json_of(&merge_mcp_timeout(None)),
            serde_json::json!({ "experimental": { "mcp_timeout": 3_600_000 } })
        );

        // Both layers stack in OPENCODE_CONFIG_CONTENT.
        let mut user = env();
        user.insert("OPENCODE_CONFIG_CONTENT", r#"{"theme":"dark"}"#);
        let stacked = setup_mcp_timeout_env(&setup_compaction_env(true, &user));
        assert_eq!(
            json_of(stacked.get("OPENCODE_CONFIG_CONTENT").unwrap()),
            serde_json::json!({
                "theme": "dark",
                "compaction": { "auto": true },
                "experimental": { "mcp_timeout": 3_600_000 }
            })
        );
        // auto_compact off leaves the user's config alone.
        let untouched = setup_compaction_env(false, &user);
        assert_eq!(
            untouched.get("OPENCODE_CONFIG_CONTENT").map(String::as_str),
            Some(r#"{"theme":"dark"}"#)
        );
    }

    #[test]
    fn output_tail_keeps_the_last_twelve_lines() {
        let lines: Vec<String> = (1..=20).map(|i| format!("line{i}")).collect();
        let tail = format_tail(lines);
        assert!(tail.starts_with("line9\n"), "{tail}");
        assert!(tail.ends_with("line20"), "{tail}");
        assert_eq!(tail.lines().count(), 12);
        assert_eq!(format_tail(vec!["only".into()]), "only");
    }
}

/// Spawning: a shell script stands in for `opencode serve` (prints the
/// listening line, echoes what it was given), pointed at the in-process fake
/// server.
#[cfg(all(test, unix))]
mod spawn_tests {
    use std::time::Duration;

    use serde_json::json;
    use tokio::io::{AsyncBufReadExt, BufReader};

    use super::*;
    use crate::{
        env::RepoContext,
        executors::opencode::fake_server::{FakeOpencode, Reply, sse},
    };

    /// `opencode serve` stand-in: prints its environment of interest and the
    /// listening line, then stays up like the real server.
    fn fake_server_command(url: &str) -> String {
        format!(
            "sh -c 'echo \"pw=$OPENCODE_SERVER_PASSWORD\"; echo \"perm=$OPENCODE_PERMISSION\"; \
             echo \"opencode server listening on {url}\"; exec sleep 30' fake-opencode"
        )
    }

    fn agent_for(command: String) -> Opencode {
        serde_json::from_value(json!({
            "auto_approve": false,
            "base_command_override": command,
        }))
        .unwrap()
    }

    fn workdir() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("lr-oc-spawn-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn env() -> ExecutionEnv {
        ExecutionEnv::new(RepoContext::default(), false, String::new())
    }

    /// Run a spawned child to its exit signal; return the result and its log.
    async fn finish(mut spawned: SpawnedChild) -> (ExecutorExitResult, Vec<Value>) {
        let stdout = spawned.child.inner().stdout.take().unwrap();
        let reader = tokio::spawn(async move {
            let mut lines = BufReader::new(stdout).lines();
            let mut out = Vec::new();
            while let Ok(Ok(Some(line))) =
                tokio::time::timeout(Duration::from_millis(500), lines.next_line()).await
            {
                out.push(serde_json::from_str::<Value>(&line).expect("log line is json"));
            }
            out
        });
        let result =
            tokio::time::timeout(Duration::from_secs(10), spawned.exit_signal.take().unwrap())
                .await
                .expect("exit signal")
                .expect("exit result");
        let _ = workspace_utils::process::kill_process_group(&mut spawned.child).await;
        (result, reader.await.unwrap())
    }

    fn types(lines: &[Value]) -> Vec<&str> {
        lines.iter().map(|l| l["type"].as_str().unwrap()).collect()
    }

    #[tokio::test]
    async fn spawn_runs_a_prompt_through_the_server_it_started() {
        let server = FakeOpencode::start().await;
        server.healthy("ses_1");
        server.on(
            "GET /event",
            Reply::SseAfter {
                route: "POST /session/ses_1/message".into(),
                count: 1,
                frames: vec![sse(
                    &json!({ "type": "session.idle", "properties": { "sessionID": "ses_1" } }),
                )],
            },
        );
        server.on("GET /event", Reply::Sse(vec![]));
        server.on(
            "POST /session/ses_1/message",
            Reply::Json(200, json!({ "info": {}, "parts": [] })),
        );
        let dir = workdir();

        let spawned = agent_for(fake_server_command(&server.base_url))
            .spawn(&dir, "Rename a to b", &env())
            .await
            .unwrap();
        let (result, lines) = finish(spawned).await;
        let _ = std::fs::remove_dir_all(&dir);

        assert!(matches!(result, ExecutorExitResult::Success), "{lines:?}");
        assert_eq!(
            types(&lines),
            vec![
                "startup_log",
                "startup_log",
                "startup_log",
                "session_start",
                "sdk_event",
                "done"
            ]
        );

        // The password handed to the server is the one the client logs in with.
        let password = lines[0]["message"]
            .as_str()
            .unwrap()
            .strip_prefix("pw=")
            .unwrap();
        assert_eq!(password.len(), 32);
        let auth = &server.requests_to("POST /session")[0].headers["authorization"];
        use base64::Engine;
        let expected =
            base64::engine::general_purpose::STANDARD.encode(format!("opencode:{password}"));
        assert_eq!(auth.to_str().unwrap(), format!("Basic {expected}"));
        // Permissions env reached the server: not auto-approving, so bash asks.
        let perm = lines[1]["message"]
            .as_str()
            .unwrap()
            .strip_prefix("perm=")
            .unwrap();
        assert_eq!(serde_json::from_str::<Value>(perm).unwrap()["bash"], "ask");
        assert_eq!(
            server.requests_to("POST /session")[0].query["directory"],
            dir.to_string_lossy()
        );
    }

    #[tokio::test]
    async fn follow_ups_fork_and_slash_commands_take_their_own_path() {
        let server = FakeOpencode::start().await;
        server
            .on(
                "GET /global/health",
                Reply::Json(200, json!({ "healthy": true, "version": "x" })),
            )
            .on(
                "GET /agent",
                Reply::Json(200, json!([{ "name": "build", "description": "default" }])),
            );
        let dir = workdir();
        let spawned = agent_for(fake_server_command(&server.base_url))
            .spawn_follow_up(&dir, "/agents", "ses_old", None, &env())
            .await
            .unwrap();
        let (result, lines) = finish(spawned).await;
        let _ = std::fs::remove_dir_all(&dir);

        assert!(matches!(result, ExecutorExitResult::Success), "{lines:?}");
        let result_line = lines
            .iter()
            .find(|l| l["type"] == "slash_command_result")
            .expect("slash command result");
        assert!(
            result_line["message"]
                .as_str()
                .unwrap()
                .contains("**build** — default"),
            "{result_line}"
        );
        assert!(server.requests_to("POST /session").is_empty());
    }

    #[tokio::test]
    async fn executor_errors_are_logged_and_fail_the_run() {
        let server = FakeOpencode::start().await;
        server
            .on(
                "GET /global/health",
                Reply::Json(200, json!({ "healthy": true, "version": "x" })),
            )
            .on("POST /session", Reply::Text(500, "disk full".into()));
        let dir = workdir();
        let spawned = agent_for(fake_server_command(&server.base_url))
            .spawn(&dir, "hi", &env())
            .await
            .unwrap();
        let (result, lines) = finish(spawned).await;
        let _ = std::fs::remove_dir_all(&dir);

        assert!(matches!(result, ExecutorExitResult::Failure));
        let error = lines.iter().find(|l| l["type"] == "error").expect("error");
        let message = error["message"].as_str().unwrap();
        assert!(message.starts_with("OpenCode executor error:"), "{message}");
        assert!(
            message.contains("session.create failed: HTTP 500"),
            "{message}"
        );
    }

    #[tokio::test]
    async fn a_server_that_dies_before_listening_reports_its_output() {
        let dir = workdir();
        let spawned = agent_for(
            "sh -c 'echo \"Error: config is invalid\"; exit 1' fake-opencode".to_string(),
        )
        .spawn(&dir, "hi", &env())
        .await
        .unwrap();
        let (result, lines) = finish(spawned).await;
        let _ = std::fs::remove_dir_all(&dir);

        assert!(matches!(result, ExecutorExitResult::Failure));
        assert_eq!(types(&lines), vec!["startup_log", "error"]);
        let message = lines[1]["message"].as_str().unwrap();
        assert!(message.starts_with("OpenCode startup error:"), "{message}");
        assert!(
            message.contains("exited before printing listening URL"),
            "{message}"
        );
        assert!(message.contains("Error: config is invalid"), "{message}");
    }

    #[tokio::test]
    async fn slash_command_discovery_asks_the_server_and_falls_back_to_defaults() {
        let server = FakeOpencode::start().await;
        server
            .on(
                "GET /global/health",
                Reply::Json(200, json!({ "healthy": true, "version": "x" })),
            )
            .on(
                "GET /command",
                Reply::Json(
                    200,
                    json!([{ "name": "review", "description": "review changes" }]),
                ),
            );
        let dir = workdir();
        let patches: Vec<Value> = agent_for(fake_server_command(&server.base_url))
            .available_slash_commands(&dir)
            .await
            .unwrap()
            .map(|p| serde_json::to_value(p).unwrap())
            .collect()
            .await;
        assert_eq!(patches.len(), 2);
        // First the built-ins while discovering...
        assert_eq!(patches[0][1]["value"], true);
        assert!(!patches[0][0]["value"].to_string().contains("review"));
        // ...then the merged list.
        assert_eq!(patches[1][1]["value"], false);
        assert!(
            patches[1][0]["value"]
                .to_string()
                .contains("review changes")
        );
        assert_eq!(patches[1][2]["value"], Value::Null);
        let _ = std::fs::remove_dir_all(&dir);

        // A server that can't start: built-ins plus the error.
        let dir = workdir();
        let patches: Vec<Value> = agent_for("/nonexistent/opencode-binary".into())
            .available_slash_commands(&dir)
            .await
            .unwrap()
            .map(|p| serde_json::to_value(p).unwrap())
            .collect()
            .await;
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(patches[1][1]["value"], false);
        assert!(patches[1][0]["value"].to_string().contains("compact"));
        assert!(patches[1][2]["value"].is_string(), "{}", patches[1]);
    }
}
