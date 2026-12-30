//! Google Antigravity CLI (`agy`), driven over ACP (`agy acp`).
//!
//! `agy` ships as a native binary (installed to `~/.local/bin` by Google's
//! install script), not an npm package, so there is no pinned version here:
//! the binary updates itself.

use std::{path::Path, sync::Arc};

use async_trait::async_trait;
use derivative::Derivative;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use ts_rs::TS;
use workspace_utils::{msg_store::MsgStore, shell::resolve_executable_path_blocking};

use crate::{
    approvals::ExecutorApprovalService,
    command::{CmdOverrides, CommandBuildError, CommandBuilder, apply_overrides},
    env::ExecutionEnv,
    executors::{
        AvailabilityInfo, ExecutorError, SpawnedChild, StandardCodingAgentExecutor,
        acp::AcpAgentHarness,
    },
};

const BASE_COMMAND: &str = "agy";

#[derive(Derivative, Clone, Serialize, Deserialize, TS, JsonSchema)]
#[derivative(Debug, PartialEq)]
pub struct Antigravity {
    /// Model slug, as listed by `agy models`. Sent with ACP `session/set_model`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// Agent mode: `default`, `accept-edits`, `auto` or `plan`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    /// Approve every tool call (`--dangerously-skip-permissions`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub yolo: Option<bool>,
    /// Run terminal commands in Antigravity's OS sandbox (`--sandbox`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox: Option<bool>,
    /// Custom agent to use (`--agent`, see `agy agents`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    #[serde(flatten)]
    pub cmd: CmdOverrides,
    #[serde(skip)]
    #[ts(skip)]
    #[derivative(Debug = "ignore", PartialEq = "ignore")]
    pub approvals: Option<Arc<dyn ExecutorApprovalService>>,
}

impl Antigravity {
    fn build_command_builder(&self) -> Result<CommandBuilder, CommandBuildError> {
        let mut builder = CommandBuilder::new(BASE_COMMAND).extend_params(["acp"]);

        if self.yolo.unwrap_or(false) {
            builder = builder.extend_params(["--dangerously-skip-permissions"]);
        }
        if self.sandbox.unwrap_or(false) {
            builder = builder.extend_params(["--sandbox"]);
        }
        if let Some(agent) = &self.agent {
            builder = builder.extend_params(["--agent", agent.as_str()]);
        }

        apply_overrides(builder, &self.cmd)
    }

    /// Follow-ups load agy's own session, so it keeps its full context
    /// (tool calls included) rather than a transcript of it.
    fn harness(&self, env: &ExecutionEnv) -> AcpAgentHarness {
        let mut harness = AcpAgentHarness::with_session_namespace("antigravity_sessions")
            .with_native_session_load();
        if let Some(meta) = system_prompt_meta(env) {
            harness = harness.with_session_meta(meta);
        }
        if let Some(model) = &self.model {
            harness = harness.with_model(model);
        }
        if let Some(mode) = &self.mode {
            harness = harness.with_mode(mode);
        }
        harness
    }

    fn approvals(&self) -> Option<Arc<dyn ExecutorApprovalService>> {
        if self.yolo.unwrap_or(false) {
            None
        } else {
            self.approvals.clone()
        }
    }
}

/// LR's system prompt, appended to agy's own. agy (1.6.5) advertises this as
/// `agentCapabilities._meta.antigravity.systemPrompt.append` and reads it from
/// the `_meta` of `session/new` and `session/load`. Sent on every launch: the
/// text given to `session/load` replaces what the session had, so edits take
/// effect on the next follow-up.
fn system_prompt_meta(env: &ExecutionEnv) -> Option<serde_json::Map<String, serde_json::Value>> {
    let prompt = env.system_prompt.as_deref()?.trim();
    if prompt.is_empty() {
        return None;
    }
    let serde_json::Value::Object(meta) = serde_json::json!({
        "antigravity": { "systemPrompt": { "append": prompt } }
    }) else {
        unreachable!()
    };
    Some(meta)
}

#[async_trait]
impl StandardCodingAgentExecutor for Antigravity {
    fn delivers_system_prompt(&self) -> bool {
        true
    }

    fn use_approvals(&mut self, approvals: Arc<dyn ExecutorApprovalService>) {
        self.approvals = Some(approvals);
    }

    async fn spawn(
        &self,
        current_dir: &Path,
        prompt: &str,
        env: &ExecutionEnv,
    ) -> Result<SpawnedChild, ExecutorError> {
        let command = self.build_command_builder()?.build_initial()?;
        self.harness(env)
            .spawn_with_command(
                current_dir,
                prompt.to_string(),
                command,
                env,
                &self.cmd,
                self.approvals(),
            )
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
        let command = self.build_command_builder()?.build_follow_up(&[])?;
        self.harness(env)
            .spawn_follow_up_with_command(
                current_dir,
                prompt.to_string(),
                session_id,
                command,
                env,
                &self.cmd,
                self.approvals(),
            )
            .await
    }

    fn normalize_logs(&self, msg_store: Arc<MsgStore>, worktree_path: &Path) {
        super::acp::normalize_logs(msg_store, worktree_path);
    }

    /// Global MCP config shared by the Antigravity CLI and app.
    fn default_mcp_config_path(&self) -> Option<std::path::PathBuf> {
        dirs::home_dir().map(|home| home.join(".gemini").join("config").join("mcp_config.json"))
    }

    fn get_availability_info(&self) -> AvailabilityInfo {
        if resolve_executable_path_blocking(BASE_COMMAND).is_none() {
            return AvailabilityInfo::NotFound;
        }
        // Credentials live in the OS keyring, so there is no file whose mtime
        // tells us when the user last signed in. The CLI's settings directory
        // is the best sign it has been run at least once.
        let cli_dir_found = dirs::home_dir()
            .map(|home| home.join(".gemini").join("antigravity-cli").exists())
            .unwrap_or(false);
        if cli_dir_found {
            AvailabilityInfo::InstallationFound
        } else {
            AvailabilityInfo::NotFound
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agy(json: serde_json::Value) -> Antigravity {
        serde_json::from_value(json).expect("valid Antigravity config")
    }

    fn args(executor: &Antigravity) -> Vec<String> {
        executor
            .build_command_builder()
            .unwrap()
            .build_initial()
            .unwrap()
            .args()
            .to_vec()
    }

    #[test]
    fn plain_launch_is_agy_acp() {
        assert_eq!(args(&agy(serde_json::json!({}))), vec!["acp"]);
    }

    #[test]
    fn flags_follow_the_acp_subcommand() {
        let executor = agy(serde_json::json!({
            "yolo": true,
            "sandbox": true,
            "agent": "reviewer",
            "model": "gemini-3.1-pro-high",
        }));
        assert_eq!(
            args(&executor),
            vec![
                "acp",
                "--dangerously-skip-permissions",
                "--sandbox",
                "--agent",
                "reviewer",
            ]
        );
    }

    #[test]
    fn system_prompt_goes_in_session_meta() {
        let env = crate::env::ExecutionEnv::new(
            crate::env::RepoContext::new(std::path::PathBuf::from("/tmp/wt"), Vec::new()),
            false,
            String::new(),
        );
        assert!(system_prompt_meta(&env).is_none());
        assert!(system_prompt_meta(&env.clone().with_system_prompt(Some("  ".into()))).is_none());
        let meta = system_prompt_meta(&env.with_system_prompt(Some("Use pnpm\n".into())));
        assert_eq!(
            serde_json::Value::Object(meta.unwrap()),
            serde_json::json!({ "antigravity": { "systemPrompt": { "append": "Use pnpm" } } })
        );
    }

    #[test]
    fn yolo_bypasses_lr_approvals() {
        let executor = agy(serde_json::json!({ "yolo": true }));
        assert!(executor.approvals().is_none());
    }
}

#[cfg(test)]
mod recorded_sessions {
    //! Real `agy acp` sessions (agy 1.6.5, `gemini-4-neon-low`), recorded by
    //! `recording::antigravity` and replayed through the ACP normalizer. The
    //! recorder sets a system prompt asking for every reply to end in ROGER.

    use super::*;
    use crate::logs::{
        ActionType, CommandExitStatus, FileChange, NormalizedEntryType,
        utils::test_support::{NormalizedRun, run_normalizer},
    };

    async fn replay(fixture: &str) -> NormalizedRun {
        let executor: Antigravity = serde_json::from_value(serde_json::json!({})).unwrap();
        let lines: Vec<&str> = fixture.lines().collect();
        run_normalizer(&lines, |store| {
            executor.normalize_logs(store, Path::new(crate::recording::WT))
        })
        .await
    }

    fn actions(run: &NormalizedRun) -> Vec<&ActionType> {
        run.entries
            .iter()
            .filter_map(|e| match &e.entry_type {
                NormalizedEntryType::ToolUse { action_type, .. } => Some(action_type),
                _ => None,
            })
            .collect()
    }

    fn exit_code(action: &ActionType) -> Option<i32> {
        match action {
            ActionType::CommandRun {
                result:
                    Some(crate::logs::CommandRunResult {
                        exit_status: Some(CommandExitStatus::ExitCode { code }),
                        ..
                    }),
                ..
            } => Some(*code),
            _ => None,
        }
    }

    #[tokio::test]
    async fn tools_session_renders_every_tool_kind() {
        let run = replay(include_str!("antigravity/fixtures/tools.jsonl")).await;
        assert_eq!(run.session_ids.len(), 1);
        assert_eq!(run.of_type("thinking").len(), 1);
        assert_eq!(run.of_type("error_message").len(), 0);
        let reply = run.of_type("assistant_message");
        assert_eq!(reply.len(), 1);
        assert!(reply[0].content.starts_with("Added `mul(a, b)`"));
        // The recorder's system prompt, delivered in the session `_meta`.
        assert!(reply[0].content.ends_with("ROGER"));

        let actions = actions(&run);
        assert_eq!(actions.len(), 9);
        assert!(matches!(actions[1], ActionType::FileRead { path } if path == "src/calc.py"));
        match actions[4] {
            ActionType::FileEdit { path, changes } => {
                assert_eq!(path, "src/calc.py");
                let [FileChange::Edit { unified_diff, .. }] = changes.as_slice() else {
                    panic!("expected one edit, got {changes:?}");
                };
                assert!(unified_diff.starts_with("--- a/src/calc.py\n+++ b/src/calc.py\n"));
                assert!(unified_diff.contains("+def mul(a, b):"));
            }
            other => panic!("expected the mul edit, got {other:?}"),
        }
        assert!(matches!(
            actions[5],
            ActionType::FileEdit { path, changes }
                if path == "NOTES.md"
                    && matches!(changes.as_slice(), [FileChange::Write { content }] if content == "recorded\n")
        ));
    }

    /// agy reports every finished command as `completed` and puts the real
    /// exit code in `rawOutput.exit_code`.
    #[tokio::test]
    async fn a_failing_command_keeps_its_exit_code() {
        let run = replay(include_str!("antigravity/fixtures/tools.jsonl")).await;
        let commands: Vec<_> = actions(&run)
            .into_iter()
            .filter_map(|a| match a {
                ActionType::CommandRun { command, .. } => Some((command.as_str(), exit_code(a))),
                _ => None,
            })
            .collect();
        assert_eq!(
            commands,
            vec![
                ("grep -rn \"def \" .", Some(0)),
                ("ls -la src", Some(0)),
                (
                    "python3 -c \"import sys; sys.path.insert(0, 'src'); import calc; print(calc.mul(6, 7))\"",
                    Some(0)
                ),
                ("ls does-not-exist", Some(2)),
            ]
        );
    }

    /// agy's to-do tool is `update_steps`, not ACP `plan` updates.
    #[tokio::test]
    async fn update_steps_is_a_todo_list() {
        let run = replay(include_str!("antigravity/fixtures/tools.jsonl")).await;
        let todos: Vec<_> = actions(&run)
            .into_iter()
            .filter_map(|a| match a {
                ActionType::TodoManagement { todos, .. } => Some(todos),
                _ => None,
            })
            .collect();
        assert_eq!(todos.len(), 2);
        assert_eq!(todos[0].len(), 7);
        assert_eq!(todos[0][0].content, "Read src/calc.py");
        assert_eq!(todos[0][0].status, "in_progress");
        assert_eq!(todos[0][1].status, "pending");
        assert!(todos[1].iter().all(|t| t.status == "completed"));
    }

    /// The follow-up loads agy's own session: same id, none of the history
    /// agy replays while loading, the prompt sent as is (no transcript in
    /// front of it), and the system prompt applied again.
    #[tokio::test]
    async fn follow_up_resumes_the_same_session() {
        let first = replay(include_str!("antigravity/fixtures/tools.jsonl")).await;
        let follow_up_log = include_str!("antigravity/fixtures/follow_up.jsonl");
        let run = replay(follow_up_log).await;
        assert_eq!(run.session_ids, first.session_ids);
        assert!(!follow_up_log.contains("RESUME CONTEXT"));
        assert!(!follow_up_log.contains("user_message_chunk"));
        let replies = run.of_type("assistant_message");
        assert_eq!(replies.len(), 1);
        assert!(replies[0].content.starts_with("Renamed `sub`"));
        assert!(replies[0].content.ends_with("ROGER"));
        let actions = actions(&run);
        assert_eq!(actions.len(), 1);
        assert!(matches!(
            actions[0],
            ActionType::FileEdit { changes, .. }
                if matches!(changes.as_slice(), [FileChange::Edit { unified_diff, .. }] if unified_diff.contains("+def subtract(a, b):"))
        ));
        assert_eq!(run.of_type("assistant_message").len(), 1);
    }
}
