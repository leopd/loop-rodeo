//! Records real agent sessions as test fixtures.
//!
//! Each `record_*` test below runs a real, pinned agent CLI through its LR
//! executor (the same `spawn` / `spawn_follow_up` the app uses), on a small
//! throwaway git repo, and saves every raw stdout line the normalizer would
//! see to `src/executors/<agent>/fixtures/<name>.jsonl`. The replay tests next
//! to each normalizer read those files, so they check what the CLI actually
//! sends, not what we think it sends.
//!
//! The recorders are `#[ignore]`d: they need the network, a logged-in CLI, and
//! they spend model requests. **Every recorder for an agent must be re-run
//! whenever that agent's pinned version is bumped**, in the same change, then
//! the replay tests re-run and the fixture diff reviewed. Each recorder also
//! writes `<agent>/fixtures/RECORDED_WITH`, the package it ran; if that no
//! longer matches the pin, the fixtures are stale.
//!
//! ```text
//! LR_RECORD=1 cargo test -p executors --lib recording::claude -- --ignored --nocapture --test-threads=1
//! LR_RECORD=1 cargo test -p executors --lib recording::opencode -- --ignored --nocapture --test-threads=1
//! LR_RECORD=1 cargo test -p executors --lib recording::antigravity -- --ignored --nocapture --test-threads=1
//! ```
//!
//! The runs are isolated from the machine's own agent setup, so nothing can
//! reach a running LR server: agents get this checkout's `mcp_task_server`
//! with a backend URL nothing listens on; Claude also gets
//! `--strict-mcp-config` (no other MCP servers) and `--setting-sources
//! project` (no user settings, hooks or plugins), OpenCode gets an empty
//! `XDG_CONFIG_HOME` (its login lives under `XDG_DATA_HOME` and still works).
//! Antigravity can't be pointed at another config without losing its login
//! (`--gemini-dir` moves the token too), so its recorder refuses to run while
//! LR's server is in agy's MCP config. Paths are scrubbed before writing: the
//! repo becomes [`WT`] and the home directory `/home/user`.

use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, LazyLock, Mutex},
    time::Duration,
};

use async_trait::async_trait;
use regex::Regex;
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio_util::sync::CancellationToken;
use workspace_utils::approvals::{ApprovalStatus, QuestionAnswer, QuestionSpec};

use crate::{
    approvals::{ExecutorApprovalError, ExecutorApprovalService},
    env::{ExecutionEnv, RepoContext},
    executors::{SpawnedChild, StandardCodingAgentExecutor},
};

/// What a recorded worktree path is replaced with. Replay tests pass it to
/// the normalizer as the worktree.
pub const WT: &str = "/tmp/wt";

/// Approves every tool and answers every question with its first option,
/// remembering what it was asked.
#[derive(Default)]
pub struct RecordingApprover {
    pub asked: Mutex<Vec<String>>,
}

#[async_trait]
impl ExecutorApprovalService for RecordingApprover {
    async fn request_tool_approval(
        &self,
        tool_name: &str,
        tool_input: Value,
        _tool_call_id: &str,
        _cancel: CancellationToken,
    ) -> Result<ApprovalStatus, ExecutorApprovalError> {
        self.asked.lock().unwrap().push(format!("tool:{tool_name}"));
        // Claude sends its questions through the approval channel; a bare
        // approval reads to it as "unanswered", so answer like the app does.
        if tool_name == crate::executors::claude::client::ASK_USER_QUESTION_NAME
            && let Some(questions) = tool_input
                .get("questions")
                .cloned()
                .and_then(|q| serde_json::from_value::<Vec<QuestionSpec>>(q).ok())
        {
            return Ok(Self::answer(&questions));
        }
        Ok(ApprovalStatus::Approved)
    }

    async fn request_user_question(
        &self,
        tool_name: &str,
        questions: Vec<QuestionSpec>,
        _tool_call_id: &str,
        _cancel: CancellationToken,
    ) -> Result<ApprovalStatus, ExecutorApprovalError> {
        self.asked
            .lock()
            .unwrap()
            .push(format!("question:{tool_name}"));
        Ok(Self::answer(&questions))
    }
}

impl RecordingApprover {
    /// Picks the first option of every question.
    fn answer(questions: &[QuestionSpec]) -> ApprovalStatus {
        let answers = questions
            .iter()
            .map(|q| QuestionAnswer {
                header: q.header.clone(),
                selected: q
                    .options
                    .first()
                    .map(|o| o.label.clone())
                    .into_iter()
                    .collect(),
                free_text: None,
            })
            .collect();
        ApprovalStatus::Answered { answers }
    }
}

/// Removes the variables an agent CLI sets for the tools it runs, in case the
/// recorder is itself run by an agent. A Claude Code started with
/// `CLAUDE_CODE_*` inherited from a parent session treats itself as that
/// session's child and fails to log in on its own; LR never starts agents that
/// way.
fn forget_parent_agent() {
    for (key, _) in std::env::vars() {
        if key.starts_with("CLAUDE") || key == "AI_AGENT" {
            // SAFETY: only the recorders, run one at a time
            // (`--test-threads=1`), touch these variables.
            unsafe { std::env::remove_var(&key) };
        }
    }
}

/// An address nothing listens on (the discard port), given to LR's MCP
/// server as its backend so a recording can never reach a running LR.
const NO_BACKEND: &str = "http://127.0.0.1:9";

/// Builds this checkout's `mcp_task_server` and makes the executors hand it to
/// agents. Without this a test binary has no MCP sibling and agents would get
/// the published `vibe-kanban` npm package.
fn use_this_checkouts_mcp_server() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let status = Command::new(env!("CARGO"))
        .args(["build", "-q", "-p", "server", "--bin", "mcp_task_server"])
        .current_dir(manifest)
        .status()
        .expect("run cargo build");
    assert!(status.success(), "building mcp_task_server failed");
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| manifest.join("../../target"))
        .join("debug");
    assert!(
        target.join("mcp_task_server").is_file(),
        "no mcp_task_server in {}",
        target.display()
    );
    let _ = crate::mcp_config::MCP_BINARY_DIR_FOR_TESTS.set(target);
}

/// A throwaway git repo with a little code in it, removed on drop.
pub struct Sandbox {
    pub root: PathBuf,
    pub repo: PathBuf,
}

impl Sandbox {
    /// `None` unless `LR_RECORD=1`: the recorders overwrite committed
    /// fixtures, so a stray `--include-ignored` run must not start them.
    pub fn new() -> Option<Self> {
        if std::env::var("LR_RECORD").as_deref() != Ok("1") {
            eprintln!("recording: skipped; set LR_RECORD=1 to record");
            return None;
        }
        forget_parent_agent();
        use_this_checkouts_mcp_server();
        let root = std::env::temp_dir().join(format!("lr-record-{}", uuid::Uuid::new_v4()));
        let repo = root.join("repo");
        std::fs::create_dir_all(repo.join("src")).unwrap();
        std::fs::create_dir_all(root.join("config")).unwrap();
        std::fs::write(
            repo.join("README.md"),
            "# calc\n\nA tiny calculator library.\n",
        )
        .unwrap();
        std::fs::write(
            repo.join("src/calc.py"),
            "def add(a, b):\n    return a + b\n\n\ndef sub(a, b):\n    return a - b\n",
        )
        .unwrap();
        for args in [
            &["init", "-q", "-b", "main"][..],
            &["add", "."],
            &[
                "-c",
                "user.name=Recorder",
                "-c",
                "user.email=recorder@example.com",
                "commit",
                "-q",
                "-m",
                "init",
            ],
        ] {
            let status = Command::new("git")
                .args(args)
                .current_dir(&repo)
                .status()
                .unwrap();
            assert!(status.success(), "git {args:?} failed");
        }
        Some(Self { root, repo })
    }

    pub fn env(&self) -> ExecutionEnv {
        let mut env = ExecutionEnv::new(
            RepoContext::new(self.repo.clone(), Vec::new()),
            false,
            String::new(),
        );
        // Inherited by the agent and from it by LR's MCP server, which tries
        // this before any port file or `BACKEND_PORT`.
        env.insert("VIBE_BACKEND_URL", NO_BACKEND);
        env
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// Reads a spawned agent's stdout and stderr until it says it is done (exit
/// signal) or exits, then kills what is left. Returns stdout lines and stderr
/// lines.
pub async fn capture(mut spawned: SpawnedChild, limit: Duration) -> (Vec<String>, Vec<String>) {
    let stdout = spawned.child.inner().stdout.take().expect("stdout");
    let stderr = spawned.child.inner().stderr.take().expect("stderr");

    let out_task = tokio::spawn(async move {
        let mut lines = BufReader::new(stdout).lines();
        let mut got = Vec::new();
        while let Ok(Some(line)) = lines.next_line().await {
            got.push(line);
        }
        got
    });
    let err_task = tokio::spawn(async move {
        let mut lines = BufReader::new(stderr).lines();
        let mut got = Vec::new();
        while let Ok(Some(line)) = lines.next_line().await {
            got.push(line);
        }
        got
    });

    let finished = async {
        match spawned.exit_signal.take() {
            Some(signal) => {
                tokio::select! {
                    _ = signal => {}
                    _ = spawned.child.wait() => {}
                }
            }
            None => {
                let _ = spawned.child.wait().await;
            }
        }
    };
    if tokio::time::timeout(limit, finished).await.is_err() {
        eprintln!("recording: agent still running after {limit:?}, killing it");
    }
    // Give the executor a moment to flush what it writes after signalling.
    tokio::time::sleep(Duration::from_millis(500)).await;
    let _ = spawned.child.kill().await;
    let _ = spawned.child.wait().await;

    let out = tokio::time::timeout(Duration::from_secs(10), out_task)
        .await
        .expect("stdout reader finishes")
        .unwrap();
    let err = tokio::time::timeout(Duration::from_secs(10), err_task)
        .await
        .expect("stderr reader finishes")
        .unwrap();
    (out, err)
}

/// Replaces machine-specific paths. Applied to every line before writing.
pub fn scrub(line: &str, sandbox: &Sandbox) -> String {
    let mut s = line.to_string();
    for (from, to) in [
        (
            std::fs::canonicalize(&sandbox.repo).unwrap_or(sandbox.repo.clone()),
            WT,
        ),
        (sandbox.repo.clone(), WT),
        (
            std::fs::canonicalize(&sandbox.root).unwrap_or(sandbox.root.clone()),
            "/tmp",
        ),
        (sandbox.root.clone(), "/tmp"),
    ] {
        let from = from.to_string_lossy();
        s = s.replace(from.as_ref(), to);
        // As a URL query parameter (OpenCode's `?directory=`).
        s = s.replace(&from.replace('/', "%2F"), &to.replace('/', "%2F"));
        // As Claude's per-project directory name (`~/.claude/projects/-tmp-…`).
        s = s.replace(&from.replace('/', "-"), &to.replace('/', "-"));
    }
    // Owner and group columns of `ls -l` output.
    if let Ok(user) = std::env::var("USER")
        && !user.is_empty()
    {
        s = s.replace(&format!(" {user} {user} "), " user user ");
    }
    if let Some(home) = dirs::home_dir() {
        let home = home.to_string_lossy();
        s = s.replace(home.as_ref(), "/home/user");
        s = s.replace(&home.replace('/', "%2F"), "%2Fhome%2Fuser");
    }
    scrub_identity(&s)
}

/// Replaces who ran the recording: the account Claude reports at startup
/// (email, organization), any other email address, and the login name (which
/// shows up in `ls -l` output). The sandbox's own `recorder@example.com`
/// stays.
pub fn scrub_identity(line: &str) -> String {
    static ORGANIZATION: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#""organization":"[^"]*""#).unwrap());
    static EMAIL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"[A-Za-z0-9._%+-]+@[A-Za-z0-9-]+(\.[A-Za-z0-9-]+)*\.[A-Za-z]{2,}").unwrap()
    });
    let mut s = ORGANIZATION
        .replace_all(line, r#""organization":"Example Organization""#)
        .into_owned();
    s = EMAIL
        .replace_all(&s, |caps: &regex::Captures| {
            if caps[0].ends_with("@example.com") {
                caps[0].to_string()
            } else {
                "user@example.com".to_string()
            }
        })
        .into_owned();
    let login = std::env::var("USER").ok().or_else(|| {
        dirs::home_dir().and_then(|h| Some(h.file_name()?.to_string_lossy().into_owned()))
    });
    if let Some(login) = login.filter(|l| !l.is_empty() && l != "user")
        && let Ok(word) = Regex::new(&format!(r"\b{}\b", regex::escape(&login)))
    {
        s = word.replace_all(&s, "user").into_owned();
    }
    s
}

/// Writes `src/executors/<agent>/fixtures/RECORDED_WITH`: the npm package and
/// version a recording ran, taken from the executor's pinned base command
/// (`npx -y <package>@<version>`).
pub fn write_recorded_with(agent: &str, base_command: &str) {
    let package = base_command
        .split_whitespace()
        .find(|word| word.contains('@') && !word.starts_with('-'))
        .expect("pinned package in the base command");
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/executors")
        .join(agent)
        .join("fixtures/RECORDED_WITH");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, format!("{package}\n")).unwrap();
}

/// Writes scrubbed lines to `src/executors/<rel>`.
pub fn write_fixture(rel: &str, lines: &[String], sandbox: &Sandbox) -> PathBuf {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/executors")
        .join(rel);
    let body: String = lines.iter().map(|l| scrub(l, sandbox) + "\n").collect();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, body).unwrap();
    eprintln!(
        "recording: wrote {} lines to {}",
        lines.len(),
        path.display()
    );
    path
}

/// The prompt for the main recorded session: one of each kind of tool LR
/// renders, a failing command, a question, and a to-do list.
pub const TOOLS_PROMPT: &str = "\
Work in this repository. Do these steps in order, one tool call each, and keep \
your text replies to one short sentence:
1. Make a to-do list of the steps below with your todo tool.
2. Read src/calc.py.
3. Search the repository for the text `def ` with your grep/search tool.
4. List the files under src with your glob/list tool.
5. Edit src/calc.py to add a function `mul(a, b)` that returns a * b.
6. Create a new file NOTES.md containing the single line `recorded`.
7. Run the shell command `python3 -c \"import sys; sys.path.insert(0, 'src'); import calc; print(calc.mul(6, 7))\"`.
8. Run the shell command `ls does-not-exist` (it is expected to fail).
9. Mark the to-do list done.
Finish with one sentence saying what you changed.";

pub const QUESTION_PROMPT: &str = "\
Before doing anything else, ask me with your ask-the-user / question tool \
whether `mul` should also handle strings, offering the options `No` and `Yes`. \
Then reply with one sentence repeating my answer, and stop.";

pub const FOLLOW_UP_PROMPT: &str =
    "Now rename `sub` to `subtract` in src/calc.py, then reply in one short sentence.";

/// The session id an executor reported, read back out of recorded lines by
/// the same normalizer the app uses.
pub async fn session_id_of<E: StandardCodingAgentExecutor>(
    executor: &E,
    lines: &[String],
) -> Option<String> {
    let run = crate::logs::utils::test_support::run_normalizer(lines, |store| {
        executor.normalize_logs(store, Path::new(WT))
    })
    .await;
    run.session_ids.into_iter().next()
}

mod claude {
    use super::*;
    use crate::executors::claude::ClaudeCode;

    fn executor(approver: Arc<RecordingApprover>) -> ClaudeCode {
        // Built from its JSON form, like a profile: the approval service field
        // is private and filled in by `use_approvals`.
        let mut executor: ClaudeCode = serde_json::from_value(serde_json::json!({
            "claude_code_router": false,
            "approvals": true,
            "model": "haiku",
            "disable_api_key": true,
            "additional_params": [
                "--strict-mcp-config",
                "--setting-sources",
                "project"
            ]
        }))
        .expect("claude executor config");
        executor.use_approvals(approver);
        executor
    }

    /// Tools, a failing command and approvals in one session, then a follow-up
    /// that resumes it. Writes `claude/fixtures/{tools,follow_up}.jsonl`.
    #[tokio::test]
    #[ignore = "runs the real claude CLI and spends model requests"]
    async fn record_claude_tools_and_follow_up() {
        let Some(sandbox) = Sandbox::new() else {
            return;
        };
        let approver = Arc::new(RecordingApprover::default());
        let executor = executor(approver.clone());
        let env = sandbox.env();

        let spawned = executor
            .spawn(&sandbox.repo, TOOLS_PROMPT, &env)
            .await
            .expect("spawn claude");
        let (out, err) = capture(spawned, Duration::from_secs(300)).await;
        eprintln!("recording: stderr: {err:#?}");
        eprintln!(
            "recording: approvals asked: {:?}",
            approver.asked.lock().unwrap()
        );
        assert!(!out.is_empty(), "claude printed nothing");
        let path = write_fixture("claude/fixtures/tools.jsonl", &out, &sandbox);

        let session_id = session_id_of(&executor, &out)
            .await
            .unwrap_or_else(|| panic!("no session id in {}", path.display()));
        let spawned = executor
            .spawn_follow_up(&sandbox.repo, FOLLOW_UP_PROMPT, &session_id, None, &env)
            .await
            .expect("spawn claude follow-up");
        let (out, err) = capture(spawned, Duration::from_secs(180)).await;
        eprintln!("recording: follow-up stderr: {err:#?}");
        write_fixture("claude/fixtures/follow_up.jsonl", &out, &sandbox);
        write_recorded_with("claude", crate::executors::claude::base_command(false));
    }

    /// The agent asks the user a question (`AskUserQuestion`) and gets an
    /// answer back over the control channel. Writes
    /// `claude/fixtures/question.jsonl`.
    #[tokio::test]
    #[ignore = "runs the real claude CLI and spends model requests"]
    async fn record_claude_question() {
        let Some(sandbox) = Sandbox::new() else {
            return;
        };
        let approver = Arc::new(RecordingApprover::default());
        let executor = executor(approver.clone());

        let spawned = executor
            .spawn(&sandbox.repo, QUESTION_PROMPT, &sandbox.env())
            .await
            .expect("spawn claude");
        let (out, err) = capture(spawned, Duration::from_secs(180)).await;
        eprintln!("recording: stderr: {err:#?}");
        eprintln!(
            "recording: approvals asked: {:?}",
            approver.asked.lock().unwrap()
        );
        write_fixture("claude/fixtures/question.jsonl", &out, &sandbox);
        write_recorded_with("claude", crate::executors::claude::base_command(false));
    }
}

mod opencode {
    use super::*;
    use crate::{command::CmdOverrides, executors::opencode::Opencode};

    /// Which model to record with: `LR_RECORD_OPENCODE_MODEL`, else one of
    /// OpenCode's free built-in models, which need no login.
    fn model() -> String {
        std::env::var("LR_RECORD_OPENCODE_MODEL")
            .unwrap_or_else(|_| "opencode/deepseek-v4.1-flash-free".to_string())
    }

    fn executor(approver: Arc<RecordingApprover>) -> Opencode {
        let mut executor = Opencode {
            model: Some(model()),
            variant: None,
            agent: None,
            auto_approve: false,
            auto_compact: false,
            cmd: CmdOverrides::default(),
            approvals: None,
        };
        executor.use_approvals(approver);
        executor
    }

    fn env(sandbox: &Sandbox) -> ExecutionEnv {
        let mut env = sandbox.env();
        // Keep the user's opencode.json (and its MCP servers) out of the run.
        env.insert(
            "XDG_CONFIG_HOME",
            sandbox.root.join("config").to_string_lossy(),
        );
        env
    }

    /// Writes `opencode/fixtures/{tools,follow_up}.jsonl`.
    #[tokio::test]
    #[ignore = "runs the real opencode CLI and spends model requests"]
    async fn record_opencode_tools_and_follow_up() {
        let Some(sandbox) = Sandbox::new() else {
            return;
        };
        let approver = Arc::new(RecordingApprover::default());
        let executor = executor(approver.clone());
        let env = env(&sandbox);

        let spawned = executor
            .spawn(&sandbox.repo, TOOLS_PROMPT, &env)
            .await
            .expect("spawn opencode");
        let (out, err) = capture(spawned, Duration::from_secs(300)).await;
        eprintln!("recording: stderr: {err:#?}");
        eprintln!(
            "recording: approvals asked: {:?}",
            approver.asked.lock().unwrap()
        );
        assert!(!out.is_empty(), "opencode printed nothing");
        let path = write_fixture("opencode/fixtures/tools.jsonl", &out, &sandbox);

        let session_id = session_id_of(&executor, &out)
            .await
            .unwrap_or_else(|| panic!("no session id in {}", path.display()));
        let spawned = executor
            .spawn_follow_up(&sandbox.repo, FOLLOW_UP_PROMPT, &session_id, None, &env)
            .await
            .expect("spawn opencode follow-up");
        let (out, err) = capture(spawned, Duration::from_secs(180)).await;
        eprintln!("recording: follow-up stderr: {err:#?}");
        write_fixture("opencode/fixtures/follow_up.jsonl", &out, &sandbox);
        write_recorded_with(
            "opencode",
            crate::executors::opencode::OPENCODE_BASE_COMMAND,
        );
    }
}

mod antigravity {
    use super::*;
    use crate::{executors::antigravity::Antigravity, mcp_config::LR_SERVER_NAME};

    /// Which model to record with: `LR_RECORD_AGY_MODEL`, else the cheapest
    /// Gemini one.
    fn model() -> String {
        std::env::var("LR_RECORD_AGY_MODEL").unwrap_or_else(|_| "gemini-4-neon-low".to_string())
    }

    fn executor(approver: Arc<RecordingApprover>) -> Antigravity {
        // `yolo` off so tool calls go through the approval service, as in the
        // APPROVALS variant.
        let mut executor: Antigravity = serde_json::from_value(serde_json::json!({
            "model": model(),
            "additional_params": ["--disable-telemetry"]
        }))
        .expect("antigravity executor config");
        executor.use_approvals(approver);
        executor
    }

    /// agy reads MCP servers from the user's own config and has no flag to
    /// skip them, so refuse to record while LR's server is listed there.
    fn assert_no_lr_server() {
        let Some(path) = executor(Arc::default()).default_mcp_config_path() else {
            return;
        };
        let config: Value = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or(Value::Null);
        let server = &config["mcpServers"][LR_SERVER_NAME];
        assert!(
            server.is_null() || server["disabled"] == Value::Bool(true),
            "{} lists the {LR_SERVER_NAME} MCP server, so a recording could reach a \
             running LR. Run `agy mcp disable {LR_SERVER_NAME}` first (and \
             `agy mcp enable {LR_SERVER_NAME}` afterwards).",
            path.display()
        );
    }

    const SYSTEM_PROMPT: &str = "# Recording\n\nEnd every reply with the word ROGER.";

    /// Writes `antigravity/fixtures/{tools,follow_up}.jsonl`. The follow-up
    /// resumes agy's own session (`session/load`).
    #[tokio::test]
    #[ignore = "runs the real agy CLI and spends model requests"]
    async fn record_antigravity_tools_and_follow_up() {
        let Some(sandbox) = Sandbox::new() else {
            return;
        };
        assert_no_lr_server();
        let approver = Arc::new(RecordingApprover::default());
        let executor = executor(approver.clone());
        // Delivered in the session `_meta`, on the load too; the replies show
        // whether agy applied it.
        let env = sandbox
            .env()
            .with_system_prompt(Some(SYSTEM_PROMPT.to_string()));

        let spawned = executor
            .spawn(&sandbox.repo, TOOLS_PROMPT, &env)
            .await
            .expect("spawn agy");
        let (out, err) = capture(spawned, Duration::from_secs(300)).await;
        eprintln!("recording: stderr: {err:#?}");
        eprintln!(
            "recording: approvals asked: {:?}",
            approver.asked.lock().unwrap()
        );
        assert!(!out.is_empty(), "agy printed nothing");
        let path = write_fixture("antigravity/fixtures/tools.jsonl", &out, &sandbox);

        let session_id = session_id_of(&executor, &out)
            .await
            .unwrap_or_else(|| panic!("no session id in {}", path.display()));
        let spawned = executor
            .spawn_follow_up(&sandbox.repo, FOLLOW_UP_PROMPT, &session_id, None, &env)
            .await
            .expect("spawn agy follow-up");
        let (out, err) = capture(spawned, Duration::from_secs(180)).await;
        eprintln!("recording: follow-up stderr: {err:#?}");
        write_fixture("antigravity/fixtures/follow_up.jsonl", &out, &sandbox);
    }
}

/// Prints what the normalizer makes of every recorded fixture, entry by
/// entry. Run it after re-recording to review the change before updating the
/// replay tests' expectations:
///
/// `cargo test -p executors --lib recording::dump_fixtures -- --ignored --nocapture`
#[tokio::test]
#[ignore = "prints fixtures for review; asserts nothing"]
async fn dump_fixtures() {
    use crate::{
        executors::{antigravity::Antigravity, claude::ClaudeCode, opencode::Opencode},
        logs::utils::test_support::{entry_kind, run_normalizer},
    };

    let claude: ClaudeCode = serde_json::from_value(serde_json::json!({})).unwrap();
    let opencode: Opencode = serde_json::from_value(serde_json::json!({})).unwrap();
    let antigravity: Antigravity = serde_json::from_value(serde_json::json!({})).unwrap();
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/executors");
    for agent in ["claude", "opencode", "antigravity"] {
        let Ok(entries) = std::fs::read_dir(dir.join(agent).join("fixtures")) else {
            continue;
        };
        let mut files: Vec<_> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "jsonl"))
            .collect();
        files.sort();
        for file in files {
            let text = std::fs::read_to_string(&file).unwrap();
            let lines: Vec<&str> = text.lines().collect();
            let run = match agent {
                "claude" => {
                    run_normalizer(&lines, |s| claude.normalize_logs(s, Path::new(WT))).await
                }
                "antigravity" => {
                    run_normalizer(&lines, |s| antigravity.normalize_logs(s, Path::new(WT))).await
                }
                _ => run_normalizer(&lines, |s| opencode.normalize_logs(s, Path::new(WT))).await,
            };
            println!("== {agent}/{}", file.file_name().unwrap().to_string_lossy());
            println!("   session ids: {:?}", run.session_ids);
            for (i, entry) in run.entries.iter().enumerate() {
                let content: String = entry.content.chars().take(100).collect();
                println!(
                    "   [{i}] {} (versions: {}) {content:?}",
                    entry_kind(entry),
                    run.versions.get(&i).map_or(0, Vec::len),
                );
            }
        }
    }
}

/// Re-applies [`scrub_identity`] to every committed fixture in place, for
/// fixtures recorded before a scrubbing rule existed:
///
/// `cargo test -p executors --lib recording::rescrub_fixtures -- --ignored`
#[test]
#[ignore = "rewrites fixtures"]
fn rescrub_fixtures() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/executors");
    for agent in std::fs::read_dir(&dir).unwrap().flatten() {
        let Ok(files) = std::fs::read_dir(agent.path().join("fixtures")) else {
            continue;
        };
        for file in files.flatten().map(|f| f.path()) {
            if file.extension().is_none_or(|x| x != "jsonl") {
                continue;
            }
            let text = std::fs::read_to_string(&file).unwrap();
            let scrubbed: String = text.lines().map(|l| scrub_identity(l) + "\n").collect();
            if scrubbed != text {
                std::fs::write(&file, scrubbed).unwrap();
                eprintln!("rescrubbed {}", file.display());
            }
        }
    }
}

#[test]
fn identity_is_scrubbed() {
    let line = r#"{"account":{"email":"someone@gmail.com","organization":"someone@gmail.com's Organization"},"git":"recorder@example.com"}"#;
    assert_eq!(
        scrub_identity(line),
        r#"{"account":{"email":"user@example.com","organization":"Example Organization"},"git":"recorder@example.com"}"#
    );
    if let Ok(login) = std::env::var("USER")
        && !login.is_empty()
    {
        let ls = format!("drwxrwxr-x 2 {login} {login} 60 calc.py");
        assert_eq!(scrub_identity(&ls), "drwxrwxr-x 2 user user 60 calc.py");
    }
}
