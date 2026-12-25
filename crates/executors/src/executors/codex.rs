pub mod client;
pub mod jsonrpc;
pub mod model_list;
pub mod normalize_logs;
pub mod protocol;
pub mod session;
pub mod slash_commands;
use std::{
    collections::HashMap,
    env,
    path::{Path, PathBuf},
    sync::Arc,
};

/// Returns the Codex home directory.
///
/// Checks the `CODEX_HOME` environment variable first, then falls back to `~/.codex`.
/// This allows users to configure a custom location for Codex configuration and state.
pub fn codex_home() -> Option<PathBuf> {
    if let Ok(codex_home) = env::var("CODEX_HOME")
        && !codex_home.trim().is_empty()
    {
        return Some(PathBuf::from(codex_home));
    }
    dirs::home_dir().map(|home| home.join(".codex"))
}

use async_trait::async_trait;
use command_group::AsyncCommandGroup;
use derivative::Derivative;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use strum_macros::AsRefStr;
use tokio::process::Command;
use ts_rs::TS;
use workspace_utils::msg_store::MsgStore;

use self::{
    client::{AppServerClient, LogWriter},
    jsonrpc::{ExitSignalSender, JsonRpcPeer},
    normalize_logs::{Error, normalize_logs},
    protocol::{
        ApprovalPolicy as CodexApprovalPolicy, ReviewTarget, SandboxMode as CodexSandboxMode,
        ThreadSettings,
    },
};
use crate::{
    approvals::ExecutorApprovalService,
    command::{CmdOverrides, CommandBuildError, CommandBuilder, CommandParts, apply_overrides},
    env::ExecutionEnv,
    executors::{
        AvailabilityInfo, CodingAgent, DiscoveredModel, ExecutorError, ExecutorExitResult,
        ModelDiscovery, SlashCommandDescription, SpawnedChild, StandardCodingAgentExecutor,
    },
    logs::utils::patch,
    stdout_dup::create_stdout_pipe_writer,
};

/// Sandbox policy modes for Codex
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, TS, JsonSchema, AsRefStr)]
#[serde(rename_all = "kebab-case")]
#[strum(serialize_all = "kebab-case")]
pub enum SandboxMode {
    Auto,
    ReadOnly,
    WorkspaceWrite,
    DangerFullAccess,
}

/// Determines when the user is consulted to approve Codex actions.
///
/// - `UnlessTrusted`: Read-only commands are auto-approved. Everything else will
///   ask the user to approve.
/// - `OnFailure`: Codex no longer offers this; it behaves as `OnRequest`.
/// - `OnRequest`: The model decides when to ask the user for approval.
/// - `Never`: Commands never ask for approval. Commands that fail in the
///   restricted sandbox are not retried.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, TS, JsonSchema, AsRefStr)]
#[serde(rename_all = "kebab-case")]
#[strum(serialize_all = "kebab-case")]
pub enum AskForApproval {
    UnlessTrusted,
    OnFailure,
    OnRequest,
    Never,
}

/// Reasoning effort for the underlying model
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, TS, JsonSchema, AsRefStr)]
#[serde(rename_all = "kebab-case")]
#[strum(serialize_all = "kebab-case")]
pub enum ReasoningEffort {
    Low,
    Medium,
    High,
    Xhigh,
    Max,
    Ultra,
}

/// Model reasoning summary style
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, TS, JsonSchema, AsRefStr)]
#[serde(rename_all = "kebab-case")]
#[strum(serialize_all = "kebab-case")]
pub enum ReasoningSummary {
    Auto,
    Concise,
    Detailed,
    None,
}

/// Format for model reasoning summaries
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, TS, JsonSchema, AsRefStr)]
#[serde(rename_all = "kebab-case")]
#[strum(serialize_all = "kebab-case")]
pub enum ReasoningSummaryFormat {
    None,
    Experimental,
}

enum CodexSessionAction {
    Chat { prompt: String },
    Review { target: ReviewTarget },
}

#[derive(Derivative, Clone, Serialize, Deserialize, TS, JsonSchema)]
#[derivative(Debug, PartialEq)]
pub struct Codex {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox: Option<SandboxMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ask_for_approval: Option<AskForApproval>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oss: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_reasoning_effort: Option<ReasoningEffort>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_reasoning_summary: Option<ReasoningSummary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_reasoning_summary_format: Option<ReasoningSummaryFormat>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_instructions: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub include_apply_patch_tool: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compact_prompt: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub developer_instructions: Option<String>,
    #[serde(flatten)]
    pub cmd: CmdOverrides,

    #[serde(skip)]
    #[ts(skip)]
    #[derivative(Debug = "ignore", PartialEq = "ignore")]
    approvals: Option<Arc<dyn ExecutorApprovalService>>,
}

#[async_trait]
impl StandardCodingAgentExecutor for Codex {
    fn use_approvals(&mut self, approvals: Arc<dyn ExecutorApprovalService>) {
        self.approvals = Some(approvals);
    }

    async fn available_slash_commands(
        &self,
        _workdir: &Path,
    ) -> Result<futures::stream::BoxStream<'static, json_patch::Patch>, ExecutorError> {
        let commands = vec![
            SlashCommandDescription {
                name: "compact".to_string(),
                description: Some(
                    "summarize conversation to prevent hitting the context limit".to_string(),
                ),
            },
            SlashCommandDescription {
                name: "init".to_string(),
                description: Some(
                    "create an AGENTS.md file with instructions for Codex".to_string(),
                ),
            },
            SlashCommandDescription {
                name: "status".to_string(),
                description: Some("show current session configuration and token usage".to_string()),
            },
            SlashCommandDescription {
                name: "mcp".to_string(),
                description: Some("list configured MCP tools".to_string()),
            },
        ];
        Ok(Box::pin(futures::stream::once(async move {
            patch::slash_commands(commands, false, None)
        })))
    }

    async fn spawn(
        &self,
        current_dir: &Path,
        prompt: &str,
        env: &ExecutionEnv,
    ) -> Result<SpawnedChild, ExecutorError> {
        self.spawn_slash_command(current_dir, prompt, None, env)
            .await
    }

    async fn spawn_follow_up(
        &self,
        current_dir: &Path,
        prompt: &str,
        session_id: &str,
        _reset_to_message_id: Option<&str>,
        env: &ExecutionEnv,
    ) -> Result<SpawnedChild, ExecutorError> {
        self.spawn_slash_command(current_dir, prompt, Some(session_id), env)
            .await
    }

    fn normalize_logs(&self, msg_store: Arc<MsgStore>, worktree_path: &Path) {
        normalize_logs(msg_store, worktree_path);
    }

    fn default_mcp_config_path(&self) -> Option<PathBuf> {
        codex_home().map(|home| home.join("config.toml"))
    }

    fn get_availability_info(&self) -> AvailabilityInfo {
        if let Some(timestamp) = codex_home()
            .and_then(|home| std::fs::metadata(home.join("auth.json")).ok())
            .and_then(|m| m.modified().ok())
            .and_then(|modified| modified.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64)
        {
            return AvailabilityInfo::LoginDetected {
                last_auth_timestamp: timestamp,
            };
        }

        let mcp_config_found = self
            .default_mcp_config_path()
            .map(|p| p.exists())
            .unwrap_or(false);

        let installation_indicator_found = codex_home()
            .map(|home| home.join("version.json").exists())
            .unwrap_or(false);

        if mcp_config_found || installation_indicator_found {
            AvailabilityInfo::InstallationFound
        } else {
            AvailabilityInfo::NotFound
        }
    }

    async fn discover_models(&self) -> Result<Option<ModelDiscovery>, ExecutorError> {
        let command_parts = self.build_command_builder()?.build_initial()?;
        let models = model_list::fetch_models(command_parts).await?;
        if models.is_empty() {
            return Ok(None);
        }
        Ok(Some(ModelDiscovery::new(
            models,
            model_list::codex_authenticated(),
        )))
    }

    fn config_for_model(
        &self,
        model: &DiscoveredModel,
        effort: Option<&str>,
    ) -> Option<CodingAgent> {
        // Codex takes effort as a config value, so unknown levels are rejected
        // rather than silently dropped — a variant labelled "High" that doesn't
        // actually request high effort would be worse than no variant.
        let model_reasoning_effort = match effort {
            Some("low") => Some(ReasoningEffort::Low),
            Some("medium") => Some(ReasoningEffort::Medium),
            Some("high") => Some(ReasoningEffort::High),
            Some("xhigh") => Some(ReasoningEffort::Xhigh),
            Some("max") => Some(ReasoningEffort::Max),
            Some("ultra") => Some(ReasoningEffort::Ultra),
            // Anything else (`none`, `minimal`, `persistent`) isn't accepted
            // by this executor's config, so skip those combinations.
            Some(_) => return None,
            None => None,
        };
        Some(CodingAgent::Codex(Self {
            model: Some(model.id.clone()),
            model_reasoning_effort,
            ..self.clone()
        }))
    }

    async fn spawn_review(
        &self,
        current_dir: &Path,
        prompt: &str,
        session_id: Option<&str>,
        env: &ExecutionEnv,
    ) -> Result<SpawnedChild, ExecutorError> {
        let command_parts = self.build_command_builder()?.build_initial()?;
        let review_target = ReviewTarget::Custom {
            instructions: prompt.to_string(),
        };
        let action = CodexSessionAction::Review {
            target: review_target,
        };
        self.spawn_inner(current_dir, command_parts, action, session_id, env)
            .await
    }
}

impl Codex {
    pub fn base_command() -> &'static str {
        "npx -y @openai/codex@0.180.0"
    }

    fn build_command_builder(&self) -> Result<CommandBuilder, CommandBuildError> {
        let mut builder = CommandBuilder::new(Self::base_command());
        builder = builder.extend_params(["app-server"]);
        if self.oss.unwrap_or(false) {
            builder = builder.extend_params(["--oss"]);
        }

        apply_overrides(builder, &self.cmd)
    }

    fn sandbox_mode(&self) -> CodexSandboxMode {
        match self.sandbox.as_ref() {
            // match the Auto preset in codex
            None | Some(SandboxMode::Auto) => CodexSandboxMode::WorkspaceWrite,
            Some(SandboxMode::ReadOnly) => CodexSandboxMode::ReadOnly,
            Some(SandboxMode::WorkspaceWrite) => CodexSandboxMode::WorkspaceWrite,
            Some(SandboxMode::DangerFullAccess) => CodexSandboxMode::DangerFullAccess,
        }
    }

    fn approval_policy(&self) -> Option<CodexApprovalPolicy> {
        match self.ask_for_approval.as_ref() {
            // match the Auto preset in codex
            None if matches!(self.sandbox.as_ref(), None | Some(SandboxMode::Auto)) => {
                Some(CodexApprovalPolicy::OnRequest)
            }
            None => None,
            Some(AskForApproval::UnlessTrusted) => Some(CodexApprovalPolicy::Untrusted),
            // Codex dropped on-failure; on-request is the nearest policy left.
            Some(AskForApproval::OnFailure) | Some(AskForApproval::OnRequest) => {
                Some(CodexApprovalPolicy::OnRequest)
            }
            Some(AskForApproval::Never) => Some(CodexApprovalPolicy::Never),
        }
    }

    fn thread_settings(&self, cwd: &Path) -> ThreadSettings {
        ThreadSettings {
            model: self.model.clone(),
            model_provider: self.model_provider.clone(),
            cwd: Some(cwd.to_string_lossy().to_string()),
            approval_policy: self.approval_policy(),
            sandbox: Some(self.sandbox_mode()),
            config: self.build_config_overrides(),
            base_instructions: self.base_instructions.clone(),
            developer_instructions: self.developer_instructions.clone(),
        }
    }

    /// Settings that `thread/start` has no parameter for, as `config.toml`
    /// keys.
    fn build_config_overrides(&self) -> Option<HashMap<String, Value>> {
        let mut overrides = HashMap::new();

        if let Some(effort) = &self.model_reasoning_effort {
            overrides.insert(
                "model_reasoning_effort".to_string(),
                Value::String(effort.as_ref().to_string()),
            );
        }

        if let Some(summary) = &self.model_reasoning_summary {
            overrides.insert(
                "model_reasoning_summary".to_string(),
                Value::String(summary.as_ref().to_string()),
            );
        }

        if let Some(format) = &self.model_reasoning_summary_format
            && format != &ReasoningSummaryFormat::None
        {
            overrides.insert(
                "model_reasoning_summary_format".to_string(),
                Value::String(format.as_ref().to_string()),
            );
        }

        if let Some(profile) = &self.profile {
            overrides.insert("profile".to_string(), Value::String(profile.clone()));
        }

        if let Some(include) = self.include_apply_patch_tool {
            overrides.insert("include_apply_patch_tool".to_string(), Value::Bool(include));
        }

        if let Some(prompt) = &self.compact_prompt {
            overrides.insert("compact_prompt".to_string(), Value::String(prompt.clone()));
        }

        if overrides.is_empty() {
            None
        } else {
            Some(overrides)
        }
    }

    async fn spawn_inner(
        &self,
        current_dir: &Path,
        command_parts: CommandParts,
        action: CodexSessionAction,
        resume_session: Option<&str>,
        env: &ExecutionEnv,
    ) -> Result<SpawnedChild, ExecutorError> {
        let settings = self.thread_settings(current_dir);
        let resume_session = resume_session.map(|s| s.to_string());

        self.spawn_app_server(
            current_dir,
            command_parts,
            env,
            move |client, _| async move {
                let thread_id = Self::open_thread(&client, settings, resume_session).await?;
                match action {
                    CodexSessionAction::Chat { prompt } => {
                        client.start_turn(&thread_id, prompt).await?;
                    }
                    CodexSessionAction::Review { target } => {
                        client.start_review(&thread_id, target).await?;
                    }
                }
                Ok(())
            },
        )
        .await
    }

    /// Check Codex is logged in, then start a thread, or fork the previous
    /// run's thread for a follow-up. Returns the thread to work in.
    pub(crate) async fn open_thread(
        client: &AppServerClient,
        settings: ThreadSettings,
        resume_session: Option<String>,
    ) -> Result<String, ExecutorError> {
        let auth_status = client.get_auth_status().await?;
        if !auth_status.is_authenticated() {
            return Err(ExecutorError::AuthRequired(
                "Codex authentication required".to_string(),
            ));
        }
        let response = match resume_session {
            None => client.start_thread(settings).await?,
            Some(session_id) => client
                .fork_thread(&session_id, settings)
                .await
                .map_err(|e| ExecutorError::FollowUpNotSupported(e.to_string()))?,
        };
        Ok(response.thread.id)
    }

    /// Common boilerplate for spawning a Codex app server process
    /// Handles process spawning, stdout/stderr piping, exit signal handling, client initialization, and error logging.
    /// Delegates the actual Codex session logic to the provided `task` closure.
    async fn spawn_app_server<F, Fut>(
        &self,
        current_dir: &Path,
        command_parts: CommandParts,
        env: &ExecutionEnv,
        task: F,
    ) -> Result<SpawnedChild, ExecutorError>
    where
        F: FnOnce(Arc<AppServerClient>, ExitSignalSender) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = Result<(), ExecutorError>> + Send + 'static,
    {
        let (program_path, args) = command_parts.into_resolved().await?;

        let mut process = Command::new(program_path);
        process
            .kill_on_drop(true)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .current_dir(current_dir)
            .env("NPM_CONFIG_LOGLEVEL", "error")
            .env("NODE_NO_WARNINGS", "1")
            .env("NO_COLOR", "1")
            .env("RUST_LOG", "error")
            .args(&args);

        env.clone()
            .with_profile(&self.cmd)
            .apply_to_command(&mut process);

        let mut child = process.group_spawn()?;

        let child_stdout = child.inner().stdout.take().ok_or_else(|| {
            ExecutorError::Io(std::io::Error::other("Codex app server missing stdout"))
        })?;
        let child_stdin = child.inner().stdin.take().ok_or_else(|| {
            ExecutorError::Io(std::io::Error::other("Codex app server missing stdin"))
        })?;

        let new_stdout = create_stdout_pipe_writer(&mut child)?;
        let (exit_signal_tx, exit_signal_rx) = tokio::sync::oneshot::channel();
        let cancel = tokio_util::sync::CancellationToken::new();

        let auto_approve = matches!(
            (&self.sandbox, &self.ask_for_approval),
            (Some(SandboxMode::DangerFullAccess), None)
        );
        let approvals = self.approvals.clone();
        let repo_context = env.repo_context.clone();
        let commit_reminder = env.commit_reminder;
        let commit_reminder_prompt = env.commit_reminder_prompt.clone();
        let cancel_for_task = cancel.clone();

        tokio::spawn(async move {
            let exit_signal_tx = ExitSignalSender::new(exit_signal_tx);
            let log_writer = LogWriter::new(new_stdout);

            // Initialize the AppServerClient
            let client = AppServerClient::new(
                log_writer.clone(),
                approvals,
                auto_approve,
                repo_context,
                commit_reminder,
                commit_reminder_prompt,
                cancel_for_task.clone(),
            );
            let rpc_peer = JsonRpcPeer::spawn(
                child_stdin,
                child_stdout,
                client.clone(),
                exit_signal_tx.clone(),
                cancel_for_task,
            );
            client.connect(rpc_peer);

            let result = async {
                client.initialize().await?;
                task(client, exit_signal_tx.clone()).await
            }
            .await;

            if let Err(err) = result {
                match &err {
                    ExecutorError::Io(io_err)
                        if io_err.kind() == std::io::ErrorKind::BrokenPipe =>
                    {
                        // Broken pipe likely means the parent process exited, so we can ignore it
                        return;
                    }
                    ExecutorError::AuthRequired(message) => {
                        log_writer
                            .log_raw(&Error::auth_required(message.clone()).raw())
                            .await
                            .ok();
                        exit_signal_tx
                            .send_exit_signal(ExecutorExitResult::Failure)
                            .await;
                        return;
                    }
                    _ => {
                        tracing::error!("Codex spawn error: {}", err);
                        log_writer
                            .log_raw(&Error::launch_error(err.to_string()).raw())
                            .await
                            .ok();
                    }
                }
                exit_signal_tx
                    .send_exit_signal(ExecutorExitResult::Failure)
                    .await;
            }
        });

        Ok(SpawnedChild {
            child,
            exit_signal: Some(exit_signal_rx),
            cancel: Some(cancel),
        })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn codex(value: Value) -> Codex {
        serde_json::from_value(value).expect("codex config")
    }

    #[test]
    fn default_settings_match_codex_auto_preset() {
        let settings = codex(json!({})).thread_settings(Path::new("/tmp/wt"));
        assert_eq!(settings.sandbox, Some(CodexSandboxMode::WorkspaceWrite));
        assert_eq!(
            settings.approval_policy,
            Some(CodexApprovalPolicy::OnRequest)
        );
        assert_eq!(settings.cwd.as_deref(), Some("/tmp/wt"));
        assert!(settings.config.is_none());
        assert!(settings.model.is_none());
    }

    #[test]
    fn approval_policies_map_to_codex_v2() {
        let policy = |ask: &str| {
            codex(json!({ "sandbox": "workspace-write", "ask_for_approval": ask }))
                .approval_policy()
        };
        assert_eq!(
            policy("unless-trusted"),
            Some(CodexApprovalPolicy::Untrusted)
        );
        // Codex v2 has no on-failure.
        assert_eq!(policy("on-failure"), Some(CodexApprovalPolicy::OnRequest));
        assert_eq!(policy("on-request"), Some(CodexApprovalPolicy::OnRequest));
        assert_eq!(policy("never"), Some(CodexApprovalPolicy::Never));
        // An explicit sandbox without a policy leaves the policy to Codex.
        assert_eq!(
            codex(json!({ "sandbox": "danger-full-access" })).approval_policy(),
            None
        );
    }

    #[test]
    fn settings_without_a_thread_parameter_go_into_config() {
        let settings = codex(json!({
            "model": "gpt-6-luna",
            "model_reasoning_effort": "max",
            "model_reasoning_summary": "detailed",
            "model_reasoning_summary_format": "none",
            "profile": "work",
            "include_apply_patch_tool": true,
            "compact_prompt": "keep decisions"
        }))
        .thread_settings(Path::new("/tmp/wt"));
        assert_eq!(settings.model.as_deref(), Some("gpt-6-luna"));
        let config = settings.config.expect("config overrides");
        assert_eq!(config["model_reasoning_effort"], json!("max"));
        assert_eq!(config["model_reasoning_summary"], json!("detailed"));
        assert!(!config.contains_key("model_reasoning_summary_format"));
        assert_eq!(config["profile"], json!("work"));
        assert_eq!(config["include_apply_patch_tool"], json!(true));
        assert_eq!(config["compact_prompt"], json!("keep decisions"));
    }

    #[test]
    fn thread_settings_serialize_as_codex_expects() {
        let settings = codex(json!({ "sandbox": "read-only", "ask_for_approval": "never" }))
            .thread_settings(Path::new("/tmp/wt"));
        let wire = serde_json::to_value(protocol::ThreadForkParams {
            thread_id: "t1".to_string(),
            settings,
            exclude_turns: true,
        })
        .unwrap();
        assert_eq!(
            wire,
            json!({
                "threadId": "t1",
                "cwd": "/tmp/wt",
                "approvalPolicy": "never",
                "sandbox": "read-only",
                "excludeTurns": true
            })
        );
    }

    #[test]
    fn discovered_efforts_become_variants_unless_unsupported() {
        let base = codex(json!({}));
        let model = DiscoveredModel::from_id("gpt-6.3-astra");
        let effort = |level: Option<&str>| match base.config_for_model(&model, level) {
            Some(CodingAgent::Codex(c)) => Some(c.model_reasoning_effort),
            Some(_) => unreachable!(),
            None => None,
        };
        assert_eq!(effort(None), Some(None));
        assert_eq!(effort(Some("max")), Some(Some(ReasoningEffort::Max)));
        assert_eq!(effort(Some("ultra")), Some(Some(ReasoningEffort::Ultra)));
        assert_eq!(effort(Some("persistent")), None);
        assert_eq!(effort(Some("minimal")), None);
    }
}
