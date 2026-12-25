//! Agent runs, end to end, with the QA mock agent (`qa-mode` builds only).
//!
//! The mock creates `qa_created_<uuid>.txt` and, if it finds at least two
//! files with a source-code extension, deletes one and edits another at
//! random. Repos here hold only extension-less or `.csv` files so the mock's
//! only change is the new file, which keeps merges predictable.

use std::{path::PathBuf, time::Duration};

use reqwest::{Method, StatusCode};
use serde_json::{Value, json};

use crate::support::{Fixture, McpClient, PatchStream, TestServer, eventually};

const RUN_TIMEOUT: Duration = Duration::from_secs(30);

pub(crate) struct Attempt {
    pub(crate) workspace_id: String,
    pub(crate) task_id: String,
}

impl Attempt {
    pub(crate) async fn start(server: &TestServer, fx: &Fixture, title: &str) -> Self {
        let task = server.create_task(&fx.project_id, title).await;
        let task_id = task["id"].as_str().unwrap().to_string();
        let workspace: Value = server
            .post(
                "/task-attempts",
                json!({
                    "task_id": task_id,
                    "executor_profile_id": { "executor": "CLAUDE_CODE", "variant": null },
                    "repos": [{ "repo_id": fx.repo_id, "target_branch": "main" }],
                }),
            )
            .await;
        Self {
            workspace_id: workspace["id"].as_str().unwrap().to_string(),
            task_id,
        }
    }

    pub(crate) async fn task(&self, server: &TestServer) -> Value {
        server.get(&format!("/tasks/{}", self.task_id)).await
    }

    pub(crate) async fn workspace(&self, server: &TestServer) -> Value {
        server
            .get(&format!("/task-attempts/{}", self.workspace_id))
            .await
    }

    /// The repo's checkout inside the attempt's worktree.
    pub(crate) async fn checkout(&self, server: &TestServer, fx: &Fixture) -> PathBuf {
        let workspace = self.workspace(server).await;
        let root = PathBuf::from(workspace["container_ref"].as_str().expect("container_ref"));
        root.join(fx.repo_path.file_name().unwrap())
    }

    pub(crate) async fn session_id(&self, server: &TestServer) -> String {
        let sessions: Vec<Value> = server
            .get(&format!("/sessions?workspace_id={}", self.workspace_id))
            .await;
        assert_eq!(sessions.len(), 1, "{sessions:?}");
        sessions[0]["id"].as_str().unwrap().to_string()
    }

    /// Wait until nothing is running and the board shows the task In Review.
    pub(crate) async fn wait_until_in_review(&self, server: &TestServer, fx: &Fixture) -> Value {
        eventually(
            "the run to finish and the task to reach In Review",
            RUN_TIMEOUT,
            || async {
                let tasks: Vec<Value> = server
                    .get(&format!("/tasks?project_id={}", fx.project_id))
                    .await;
                let task = tasks
                    .into_iter()
                    .find(|t| t["id"] == self.task_id.as_str())?;
                (task["status"] == "inreview" && task["has_in_progress_attempt"] == false)
                    .then_some(task)
            },
        )
        .await
    }

    /// Execution processes of the attempt's session, oldest first.
    pub(crate) async fn processes(&self, server: &TestServer) -> Vec<Value> {
        let session = self.session_id(server).await;
        let stream = PatchStream::connect(
            server,
            &format!("/execution-processes/stream/session/ws?session_id={session}"),
        )
        .await;
        let mut list: Vec<Value> = stream.doc["execution_processes"]
            .as_object()
            .map(|m| m.values().cloned().collect())
            .unwrap_or_default();
        stream.close().await;
        list.sort_by(|a, b| {
            a["created_at"]
                .as_str()
                .unwrap()
                .cmp(b["created_at"].as_str().unwrap())
        });
        list
    }
}

async fn normalized_entries(server: &TestServer, process_id: &str) -> Vec<Value> {
    let mut logs = PatchStream::open(
        server,
        &format!("/execution-processes/{process_id}/normalized-logs/ws"),
    )
    .await;
    logs.until("the end of the log", |s| s.finished).await;
    let mut entries: Vec<(usize, Value)> = logs.doc["entries"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(k, v)| (k.parse().unwrap(), v.clone()))
        .collect();
    entries.sort_by_key(|(i, _)| *i);
    entries.into_iter().map(|(_, v)| v).collect()
}

fn entry_text_of_type(entries: &[Value], kind: &str) -> Vec<String> {
    entries
        .iter()
        .filter(|e| e["content"]["entry_type"]["type"] == kind)
        .map(|e| e["content"]["content"].as_str().unwrap().to_string())
        .collect()
}

#[tokio::test]
async fn agent_run_works_in_its_own_worktree_and_lands_in_review() {
    let server = TestServer::start().await;
    let fx = server
        .project_with_repo("app", &[("data.csv", "a,b\n1,2\n")])
        .await;
    let attempt = Attempt::start(&server, &fx, "Add a feature").await;
    attempt.wait_until_in_review(&server, &fx).await;

    let workspace = attempt.workspace(&server).await;
    let branch = workspace["branch"].as_str().unwrap();
    assert!(branch.starts_with("vk/"), "{branch}");

    // The agent's change was committed on the attempt branch, in the worktree,
    // and the user's checkout was left alone.
    let checkout = attempt.checkout(&server, &fx).await;
    assert_eq!(
        server
            .git(&checkout, &["rev-parse", "--abbrev-ref", "HEAD"])
            .trim(),
        branch
    );
    let changed = server.git(&checkout, &["show", "--name-only", "--format=", "HEAD"]);
    assert!(changed.contains("qa_created_"), "{changed}");
    assert_eq!(server.git(&checkout, &["status", "--porcelain"]), "");
    assert_eq!(server.git(&fx.repo_path, &["status", "--porcelain"]), "");
    assert_eq!(
        server
            .git(&fx.repo_path, &["rev-parse", "--abbrev-ref", "HEAD"])
            .trim(),
        "main"
    );

    let status: Vec<Value> = server
        .get(&format!(
            "/task-attempts/{}/branch-status",
            attempt.workspace_id
        ))
        .await;
    assert_eq!(status[0]["commits_ahead"], 1);
    assert_eq!(status[0]["commits_behind"], 0);
    assert_eq!(status[0]["has_uncommitted_changes"], false);
    assert_eq!(status[0]["target_branch_name"], "main");

    let processes = attempt.processes(&server).await;
    assert_eq!(processes.len(), 1, "{processes:?}");
    assert_eq!(processes[0]["run_reason"], "codingagent");
    assert_eq!(processes[0]["status"], "completed");
    assert_eq!(processes[0]["exit_code"], 0);
}

#[tokio::test]
async fn normalized_log_carries_the_prompt_and_the_agents_reply() {
    let server = TestServer::start().await;
    let fx = server.project_with_repo("app", &[("README", "x\n")]).await;
    let attempt = Attempt::start(&server, &fx, "Explain the code").await;
    attempt.wait_until_in_review(&server, &fx).await;

    let process = &attempt.processes(&server).await[0];
    let entries = normalized_entries(&server, process["id"].as_str().unwrap()).await;

    let replies = entry_text_of_type(&entries, "assistant_message");
    assert_eq!(replies.len(), 1, "{entries:#?}");
    assert!(
        replies[0].contains("Original prompt: Explain the code"),
        "{}",
        replies[0]
    );
    let tools: Vec<&str> = entries
        .iter()
        .filter(|e| e["content"]["entry_type"]["type"] == "tool_use")
        .map(|e| e["content"]["entry_type"]["tool_name"].as_str().unwrap())
        .collect();
    assert_eq!(tools, ["Read", "Write", "Bash"]);
}

#[tokio::test]
async fn follow_up_runs_again_in_the_same_session() {
    let server = TestServer::start().await;
    let fx = server.project_with_repo("app", &[("README", "x\n")]).await;
    let attempt = Attempt::start(&server, &fx, "First pass").await;
    attempt.wait_until_in_review(&server, &fx).await;

    let session = attempt.session_id(&server).await;
    let process: Value = server
        .post(
            &format!("/sessions/{session}/follow-up"),
            json!({
                "prompt": "Now polish it",
                "executor_profile_id": { "executor": "CLAUDE_CODE", "variant": null },
                "retry_process_id": null,
                "force_when_dirty": null,
                "perform_git_reset": null,
            }),
        )
        .await;
    assert_eq!(process["run_reason"], "codingagent");

    eventually("the follow-up to finish", RUN_TIMEOUT, || async {
        let processes = attempt.processes(&server).await;
        (processes.len() == 2 && processes[1]["status"] == "completed").then_some(())
    })
    .await;
    attempt.wait_until_in_review(&server, &fx).await;

    let entries = normalized_entries(&server, process["id"].as_str().unwrap()).await;
    let replies = entry_text_of_type(&entries, "assistant_message");
    assert!(
        replies
            .iter()
            .any(|r| r.contains("Original prompt: Now polish it")),
        "{replies:?}"
    );

    // Each run committed its own change.
    let checkout = attempt.checkout(&server, &fx).await;
    let log = server.git(&checkout, &["log", "--format=%s", "main..HEAD"]);
    assert_eq!(log.lines().count(), 2, "{log}");
}

#[tokio::test]
async fn merge_squashes_the_attempt_into_the_target_branch_and_completes_the_task() {
    let server = TestServer::start().await;
    let fx = server.project_with_repo("app", &[("README", "x\n")]).await;
    let attempt = Attempt::start(&server, &fx, "Ship it").await;
    attempt.wait_until_in_review(&server, &fx).await;

    let _: Value = server
        .post(
            &format!("/task-attempts/{}/merge", attempt.workspace_id),
            json!({ "repo_id": fx.repo_id }),
        )
        .await;

    let log = server.git(&fx.repo_path, &["log", "--format=%s", "main"]);
    let subjects: Vec<&str> = log.lines().collect();
    assert_eq!(subjects.len(), 2, "{log}");
    assert!(subjects[0].starts_with("Ship it"), "{log}");
    let files = server.git(&fx.repo_path, &["ls-tree", "--name-only", "main"]);
    assert!(files.contains("qa_created_"), "{files}");

    assert_eq!(attempt.task(&server).await["status"], "done");

    let status: Vec<Value> = server
        .get(&format!(
            "/task-attempts/{}/branch-status",
            attempt.workspace_id
        ))
        .await;
    assert_eq!(
        status[0]["merges"].as_array().unwrap().len(),
        1,
        "{status:?}"
    );
}

#[tokio::test]
async fn conflicting_change_on_the_target_branch_blocks_the_merge() {
    let server = TestServer::start().await;
    let fx = server
        .project_with_repo("app", &[("data.csv", "a,b\n1,2\n")])
        .await;
    let attempt = Attempt::start(&server, &fx, "Edit the data").await;
    attempt.wait_until_in_review(&server, &fx).await;

    // The same line changed on both sides.
    let checkout = attempt.checkout(&server, &fx).await;
    std::fs::write(checkout.join("data.csv"), "a,b\n1,attempt\n").unwrap();
    server.git(&checkout, &["commit", "-qam", "attempt edit"]);
    std::fs::write(fx.repo_path.join("data.csv"), "a,b\n1,main\n").unwrap();
    server.git(&fx.repo_path, &["commit", "-qam", "main edit"]);
    let main_before = server.git(&fx.repo_path, &["rev-parse", "main"]);

    let status: Vec<Value> = server
        .get(&format!(
            "/task-attempts/{}/branch-status",
            attempt.workspace_id
        ))
        .await;
    assert_eq!(status[0]["commits_behind"], 1);
    assert_eq!(status[0]["commits_ahead"], 2);

    let resp = server
        .request(
            Method::POST,
            &format!("/task-attempts/{}/merge", attempt.workspace_id),
            Some(json!({ "repo_id": fx.repo_id })),
        )
        .await;
    assert!(!resp.status().is_success(), "merge of a conflict succeeded");
    let body: Value = resp.json().await.unwrap();
    assert_eq!(body["success"], false, "{body}");

    // Nothing was half-merged into the user's branch.
    assert_eq!(
        server.git(&fx.repo_path, &["rev-parse", "main"]),
        main_before
    );
    assert_eq!(server.git(&fx.repo_path, &["status", "--porcelain"]), "");
    assert_ne!(attempt.task(&server).await["status"], "done");

    // Rebasing onto the new main stops on the conflict, and can be aborted.
    let rebase = server
        .envelope(
            Method::POST,
            &format!("/task-attempts/{}/rebase", attempt.workspace_id),
            Some(
                json!({ "repo_id": fx.repo_id, "old_base_branch": null, "new_base_branch": null }),
            ),
        )
        .await;
    assert_eq!(rebase["success"], false, "{rebase}");
    let status: Vec<Value> = server
        .get(&format!(
            "/task-attempts/{}/branch-status",
            attempt.workspace_id
        ))
        .await;
    assert_eq!(status[0]["is_rebase_in_progress"], true, "{status:?}");
    assert_eq!(status[0]["conflicted_files"], json!(["data.csv"]));

    let _: Value = server
        .post(
            &format!("/task-attempts/{}/conflicts/abort", attempt.workspace_id),
            json!({ "repo_id": fx.repo_id }),
        )
        .await;
    let status: Vec<Value> = server
        .get(&format!(
            "/task-attempts/{}/branch-status",
            attempt.workspace_id
        ))
        .await;
    assert_eq!(status[0]["is_rebase_in_progress"], false);
    assert_eq!(status[0]["conflicted_files"], json!([]));
}

#[tokio::test]
async fn stopping_a_running_agent_ends_the_run() {
    // One second per log line: the run lasts ~10s unless stopped.
    let server = TestServer::start_with(&[("VK_QA_MOCK_LINE_DELAY_SECS", "1")]).await;
    let fx = server.project_with_repo("app", &[("README", "x\n")]).await;
    let attempt = Attempt::start(&server, &fx, "Long job").await;

    eventually("the agent to be running", RUN_TIMEOUT, || async {
        let task = attempt.task(&server).await;
        let tasks: Vec<Value> = server
            .get(&format!("/tasks?project_id={}", fx.project_id))
            .await;
        let listed = tasks.iter().find(|t| t["id"] == task["id"])?;
        (listed["has_in_progress_attempt"] == true).then_some(())
    })
    .await;

    let started = std::time::Instant::now();
    let _: Value = server
        .post(
            &format!("/task-attempts/{}/stop", attempt.workspace_id),
            json!({}),
        )
        .await;

    let process = eventually("the process to be killed", RUN_TIMEOUT, || async {
        let processes = attempt.processes(&server).await;
        let p = processes.into_iter().next()?;
        (p["status"] != "running").then_some(p)
    })
    .await;
    assert_eq!(process["status"], "killed", "{process}");
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "stop took {:?}; the run was not interrupted",
        started.elapsed()
    );

    let tasks: Vec<Value> = server
        .get(&format!("/tasks?project_id={}", fx.project_id))
        .await;
    let listed = tasks
        .iter()
        .find(|t| t["id"] == attempt.task_id.as_str())
        .unwrap();
    assert_eq!(listed["has_in_progress_attempt"], false);
}

#[tokio::test]
async fn deleting_a_task_removes_its_worktree() {
    let server = TestServer::start().await;
    let fx = server.project_with_repo("app", &[("README", "x\n")]).await;
    let attempt = Attempt::start(&server, &fx, "Throwaway").await;
    attempt.wait_until_in_review(&server, &fx).await;
    let checkout = attempt.checkout(&server, &fx).await;
    assert!(checkout.exists());

    let resp = server
        .request(Method::DELETE, &format!("/tasks/{}", attempt.task_id), None)
        .await;
    assert!(resp.status().is_success(), "{}", resp.status());

    eventually("the worktree to be removed", RUN_TIMEOUT, || async {
        (!checkout.exists()).then_some(())
    })
    .await;
    let resp = server
        .request(
            Method::GET,
            &format!("/task-attempts/{}", attempt.workspace_id),
            None,
        )
        .await;
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    // The user's repository and its main branch survive.
    assert!(fx.repo_path.join("README").exists());
}

#[tokio::test]
async fn inside_a_worktree_the_mcp_server_knows_its_task() {
    let server = TestServer::start().await;
    let fx = server
        .project_with_repo("demo", &[("README", "hello\n")])
        .await;
    let attempt = Attempt::start(&server, &fx, "Wire up MCP").await;
    attempt.wait_until_in_review(&server, &fx).await;
    let checkout = attempt.checkout(&server, &fx).await;

    // VK knows which task an agent works on from the directory it runs in.
    let (mut mcp, init) = McpClient::start(&server, &checkout);
    assert!(
        init["instructions"]
            .as_str()
            .unwrap()
            .contains("inside a Vibe Kanban workspace"),
        "{init}"
    );
    let tools = mcp.tool_names();
    for tool in [
        "get_context",
        "set_status_summary",
        "get_diff",
        "get_branch_status",
    ] {
        assert!(
            tools.contains(&tool.to_string()),
            "{tool} missing: {tools:?}"
        );
    }

    let ctx = mcp.call("get_context", json!({}));
    assert_eq!(ctx["task_id"], attempt.task_id.as_str());
    assert_eq!(ctx["task_title"], "Wire up MCP");
    assert_eq!(ctx["workspace_id"], attempt.workspace_id.as_str());
    assert_eq!(ctx["project_id"], fx.project_id.as_str());

    mcp.call(
        "set_status_summary",
        json!({ "status_summary": "Halfway there" }),
    );
    let task = attempt.task(&server).await;
    assert_eq!(task["status_summary"], "Halfway there");
}

#[tokio::test]
async fn the_workspace_terminal_runs_a_shell_in_the_checkout() {
    use base64::{Engine, engine::general_purpose::STANDARD as BASE64};
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::{connect_async, tungstenite::Message};

    let server = TestServer::start().await;
    let fx = server
        .project_with_repo("demo", &[("README", "hello\n")])
        .await;
    let attempt = Attempt::start(&server, &fx, "Use the terminal").await;
    attempt.wait_until_in_review(&server, &fx).await;
    let checkout = attempt.checkout(&server, &fx).await;

    let (mut ws, _) = connect_async(server.ws_url(&format!(
        "/terminal/ws?workspace_id={}",
        attempt.workspace_id
    )))
    .await
    .expect("terminal ws connect");
    // `$((40+2))` so the echoed keystrokes alone can't satisfy the check.
    let input = json!({ "type": "input", "data": BASE64.encode("echo vk-$((40+2)); pwd\n") });
    ws.send(Message::Text(input.to_string().into()))
        .await
        .unwrap();

    let mut output = String::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while !(output.contains("vk-42") && output.contains(checkout.to_str().unwrap())) {
        let msg = tokio::time::timeout_at(deadline, ws.next())
            .await
            .unwrap_or_else(|_| panic!("no shell output in time; got {output:?}"))
            .expect("terminal closed")
            .unwrap();
        if let Message::Text(text) = msg {
            let msg: Value = serde_json::from_str(&text).unwrap();
            assert_eq!(msg["type"], "output", "{msg}");
            let bytes = BASE64.decode(msg["data"].as_str().unwrap()).unwrap();
            output.push_str(&String::from_utf8_lossy(&bytes));
        }
    }
}
