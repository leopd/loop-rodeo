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
    command::{CmdOverrides, CommandBuildError, CommandBuilder, CommandParts, apply_overrides},
    env::ExecutionEnv,
    executors::{
        AvailabilityInfo, CodingAgent, DiscoveredModel, ExecutorError, ModelDiscovery,
        SpawnedChild, StandardCodingAgentExecutor, acp::AcpAgentHarness,
    },
};

const BASE_COMMAND: &str = "agy";

const INVISIBLES: [char; 4] = ['\u{200b}', '\u{200c}', '\u{200d}', '\u{feff}'];

fn trim_invisibles(value: &str) -> &str {
    value.trim_matches(|c: char| c.is_whitespace() || INVISIBLES.contains(&c))
}

fn collapse_spaces(value: &str) -> String {
    value
        .split(|c: char| c.is_whitespace() || INVISIBLES.contains(&c))
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn is_model_slug(id: &str) -> bool {
    let mut chars = id.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_lowercase() || first.is_ascii_digit())
        && chars.all(|c| {
            c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_' | '.' | '/')
        })
}

fn output_indicates_auth_required(output: &str) -> bool {
    let lowered = output.to_lowercase();
    lowered.contains("not logged in")
        || lowered.contains("authentication required")
        || lowered.contains("run `agy login`")
        || lowered.contains("run 'agy login'")
        || lowered.contains("please login")
        || lowered.contains("please sign in")
}

/// Parse `agy models` output.
///
/// Non-TTY stdout (which `capture_listing` receives) is `<slug>\t<display name>`,
/// with `Fetching available models...` printed to stderr and folded onto the end.
/// TTY output pads columns with runs of spaces and precedes the first row with
/// `\r`-delimited spinner frames.
///
/// Both shapes split cleanly on `\t` or two+ spaces, while rejecting single-spaced
/// prose (`Fetching available models...`, errors), usage/flag help, JSON, and
/// markdown tables.
fn parse_models_output(output: &str) -> Vec<DiscoveredModel> {
    let mut models = Vec::new();
    let mut seen = std::collections::HashSet::new();

    let output = crate::model_discovery::strip_ansi(output);

    for raw_line in output.lines() {
        // TTY spinners overwrite the same line with `\r`; keep the final frame.
        let line = raw_line.rsplit('\r').next().unwrap_or(raw_line);
        let line = trim_invisibles(line);
        if line.is_empty() {
            continue;
        }

        let Some((raw_id, raw_label)) = line.split_once('\t').or_else(|| line.split_once("  "))
        else {
            continue;
        };

        let id = trim_invisibles(raw_id);
        if !is_model_slug(id) {
            continue;
        }
        let label = collapse_spaces(raw_label);
        if label.is_empty() {
            continue;
        }
        if !seen.insert(id.to_string()) {
            continue;
        }

        models.push(DiscoveredModel {
            id: id.to_string(),
            display_name: Some(label),
            description: None,
            // agy bakes reasoning effort into each model slug (e.g.
            // `gemini-4-neon-high`), so there is no separate effort dimension.
            effort_levels: Vec::new(),
            default_effort: None,
            is_default: false,
        });
    }

    models
}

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

    /// Build the `agy models` probe command.
    ///
    /// Honours `base_command_override`, but deliberately skips
    /// `additional_params`: those are `agy acp` session flags (such as
    /// `--disable-telemetry`), which `agy models` rejects as unknown flags.
    fn models_command(&self) -> Result<CommandParts, CommandBuildError> {
        let mut builder = CommandBuilder::new(BASE_COMMAND).params(["models"]);
        if let Some(ref base) = self.cmd.base_command_override {
            builder = builder.override_base(base.clone());
        }
        builder.build_initial()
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

    async fn discover_models(&self) -> Result<Option<ModelDiscovery>, ExecutorError> {
        let output =
            crate::model_discovery::capture_listing(self.models_command()?, self.cmd.env.as_ref())
                .await?;

        if output_indicates_auth_required(&output) {
            tracing::debug!("agy is not authenticated; skipping model discovery");
            return Ok(None);
        }

        let models = parse_models_output(&output);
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
        // agy bakes reasoning effort into each model slug (e.g.
        // `gemini-4-neon-high`), so there is no separate effort dimension.
        Some(CodingAgent::Antigravity(Self {
            model: Some(model.id.clone()),
            ..self.clone()
        }))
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

    #[test]
    fn models_command_honours_base_override_and_skips_session_params() {
        let executor = agy(serde_json::json!({
            "yolo": true,
            "sandbox": true,
            "agent": "reviewer",
            "base_command_override": "/opt/bin/agy",
            "additional_params": ["--disable-telemetry"],
        }));
        let parts = executor.models_command().unwrap();
        assert_eq!(parts.args(), &["models"]);
        assert!(format!("{parts:?}").contains("/opt/bin/agy"));
    }

    #[test]
    fn parses_the_real_agy_models_listing() {
        use crate::model_discovery::fixtures::ANTIGRAVITY_MODELS_1_6_5;

        let models = parse_models_output(ANTIGRAVITY_MODELS_1_6_5);
        assert_eq!(models.len(), 23);
        assert_eq!(models[0].id, "gemini-4-neon-high");
        assert_eq!(
            models[0].display_name.as_deref(),
            Some("Gemini Neon (High)")
        );
        assert_eq!(models[16].id, "gemini-pro-orchestrator");
        assert_eq!(
            models[16].display_name.as_deref(),
            Some("Orchestrator (Carbon)")
        );
        assert_eq!(models[22].id, "claude-sonnet-5-5-high");
        assert_eq!(
            models[22].display_name.as_deref(),
            Some("Claude Sonnet 5.5 (High)")
        );
        assert!(models.iter().all(|m| m.effort_levels.is_empty()));
    }

    #[test]
    fn parses_tty_space_padded_output_and_spinner_prefix() {
        let tty_output = "\r⠋ Fetching available models...\r⠙ Fetching available models...\r\
            gemini-4-neon-high            Gemini Neon (High)\n\
            claude-opus-5-5-high          Claude Opus 5.5 (High)\n";
        let models = parse_models_output(tty_output);
        assert_eq!(
            models
                .iter()
                .map(|m| (m.id.as_str(), m.display_name.as_deref()))
                .collect::<Vec<_>>(),
            vec![
                ("gemini-4-neon-high", Some("Gemini Neon (High)")),
                ("claude-opus-5-5-high", Some("Claude Opus 5.5 (High)")),
            ]
        );
    }

    #[test]
    fn cleans_ansi_escapes_invisibles_and_extra_spaces() {
        let output =
            "\u{1b}[32mgemini-4-neon-high\u{1b}[0m\tGemini  Neon  (High)\u{200b}\u{200b}\n";
        let models = parse_models_output(output);
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].id, "gemini-4-neon-high");
        assert_eq!(
            models[0].display_name.as_deref(),
            Some("Gemini Neon (High)")
        );
    }

    #[test]
    fn ignores_usage_errors_prose_tables_json_and_duplicates() {
        let usage = "\
Usage: agy models [flags]

List available models

Flags:
  -h      Show help
  --help  Show help
Error: flags provided but not defined: -disable-telemetry
";
        assert!(parse_models_output(usage).is_empty());

        for output in [
            "",
            "\n  \n",
            "Fetching available models...\n",
            "| id | name |\n|----|------|\n| gemini-4-neon-high | Gemini Neon |",
            "{\n  \"models\": [\n    {\"id\": \"gemini-4-neon-high\"}\n  ]\n}",
            "MODEL\tNAME\nError:  something failed\n",
        ] {
            assert!(
                parse_models_output(output).is_empty(),
                "unexpected models from {output:?}"
            );
        }

        let dupes = "gemini-4-neon-high\tGemini Neon (High)\n\
                     gemini-4-neon-high\tDuplicate Label\n";
        let models = parse_models_output(dupes);
        assert_eq!(models.len(), 1);
        assert_eq!(
            models[0].display_name.as_deref(),
            Some("Gemini Neon (High)")
        );
    }

    #[test]
    fn auth_detection_matches_logged_out_messages_and_ignores_real_listing() {
        use crate::model_discovery::fixtures::ANTIGRAVITY_MODELS_1_6_5;

        assert!(!output_indicates_auth_required(ANTIGRAVITY_MODELS_1_6_5));
        for message in [
            "Error: not logged in. Run `agy login` to sign in.",
            "Authentication required",
            "Please sign in first.",
        ] {
            assert!(
                output_indicates_auth_required(message),
                "should detect auth failure in {message:?}"
            );
        }
    }

    #[test]
    fn config_for_model_only_swaps_the_model() {
        let base = agy(serde_json::json!({
            "yolo": true,
            "sandbox": true,
            "agent": "reviewer",
        }));
        let model = DiscoveredModel::from_id("gemini-4-neon-high");
        match base.config_for_model(&model, Some("ignored")) {
            Some(CodingAgent::Antigravity(a)) => {
                assert_eq!(a.model.as_deref(), Some("gemini-4-neon-high"));
                assert_eq!(a.yolo, Some(true));
                assert_eq!(a.sandbox, Some(true));
                assert_eq!(a.agent.as_deref(), Some("reviewer"));
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn discovered_models_expand_to_fixed_point_variants() {
        use crate::{
            model_discovery::{expand_variants, fixtures::ANTIGRAVITY_MODELS_1_6_5},
            profile::canonical_variant_key,
        };

        let models = parse_models_output(ANTIGRAVITY_MODELS_1_6_5);
        let agent = CodingAgent::Antigravity(agy(serde_json::json!({ "yolo": true })));
        let variants = expand_variants(&agent, &models);
        assert_eq!(variants.len(), models.len());
        for variant in &variants {
            assert_eq!(variant.key, canonical_variant_key(&variant.key));
            assert_ne!(variant.key, "DEFAULT");
        }
        assert_eq!(variants[0].key, "GEMINI_4_NEON_HIGH");
        assert_eq!(variants[0].label, "Gemini Neon (High)");
    }
}

#[cfg(test)]
mod live_antigravity_tests {
    use super::*;
    use crate::model_discovery::expand_variants;

    /// Live probe against the installed `agy` CLI. Ignored by default.
    ///
    /// `cargo test -p executors --lib live_antigravity -- --ignored --nocapture`
    #[tokio::test]
    #[ignore = "spawns the real agy CLI"]
    async fn live_antigravity_models() {
        let agent = Antigravity {
            model: None,
            mode: None,
            yolo: Some(true),
            sandbox: None,
            agent: None,
            cmd: Default::default(),
            approvals: None,
        };
        let discovery = agent
            .discover_models()
            .await
            .expect("discovery runs")
            .expect("agy reports models when logged in");

        let variants = expand_variants(&CodingAgent::Antigravity(agent), &discovery.models);
        println!(
            "{} models -> {} variants",
            discovery.models.len(),
            variants.len()
        );
        for variant in variants.iter().take(6) {
            println!("  {} = {}", variant.key, variant.label);
        }
        assert!(!variants.is_empty());
        assert_eq!(variants.len(), discovery.models.len());
        assert!(discovery.models.iter().all(|m| m.effort_levels.is_empty()));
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
