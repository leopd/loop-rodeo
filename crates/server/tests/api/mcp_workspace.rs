//! The `vibe_kanban` MCP server from inside an attempt's worktree, the way an
//! agent uses it: workspace tools (branch, diff, target branch, status
//! summary) and the project tools that act on its own task. `qa-mode` only:
//! the attempt is run by the mock agent.

use serde_json::{Value, json};

use crate::{
    attempts::Attempt,
    support::{Fixture, McpClient, PatchStream, TestServer},
};

/// A finished attempt and an MCP client running in its checkout.
async fn agent_in_worktree(
    server: &TestServer,
    files: &[(&str, &str)],
) -> (Fixture, Attempt, McpClient) {
    let fx = server.project_with_repo("demo", files).await;
    let attempt = Attempt::start(server, &fx, "Agent task").await;
    attempt.wait_until_in_review(server, &fx).await;
    let checkout = attempt.checkout(server, &fx).await;
    let (mcp, _) = McpClient::start(server, &checkout);
    (fx, attempt, mcp)
}

/// The tool's JSON error payload, for a call expected to fail.
fn tool_error(mcp: &mut McpClient, tool: &str, arguments: Value) -> Value {
    let result = mcp
        .request(
            "tools/call",
            json!({ "name": tool, "arguments": arguments }),
        )
        .unwrap_or_else(|e| panic!("{tool}: protocol error {e}"));
    assert_eq!(result["isError"], json!(true), "{tool} succeeded: {result}");
    serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap()
}

#[tokio::test]
async fn branch_status_and_diff_describe_the_agents_work() {
    let server = TestServer::start().await;
    let (_fx, attempt, mut mcp) = agent_in_worktree(&server, &[("README", "hello\n")]).await;

    let status = mcp.call("get_branch_status", json!({}));
    assert_eq!(status[0]["repo_name"], "demo");
    assert_eq!(status[0]["commits_ahead"], 1);
    assert_eq!(status[0]["commits_behind"], 0);
    assert_eq!(status[0]["target_branch_name"], "main");
    // By name, the same repo.
    let by_name = mcp.call("get_branch_status", json!({ "repo": "demo" }));
    assert_eq!(by_name[0]["head_oid"], status[0]["head_oid"]);

    // The mock agent's only change is one new file.
    let diff = mcp.call("get_diff", json!({}));
    let files = diff["repos"][0]["files"].as_array().unwrap();
    assert_eq!(files.len(), 1, "{diff}");
    let path = files[0]["path"].as_str().unwrap();
    assert!(path.starts_with("qa_created_"), "{path}");
    assert_eq!(files[0]["change"], "added");
    assert_eq!(
        (
            files[0]["additions"].as_u64(),
            files[0]["deletions"].as_u64()
        ),
        (Some(1), Some(0))
    );
    assert!(
        files[0]["patch"]
            .as_str()
            .unwrap()
            .contains("+QA mode created this file")
    );

    // stats_only leaves the patch out; paths narrows to the files asked for.
    let stats = mcp.call("get_diff", json!({ "stats_only": true }));
    assert!(
        stats["repos"][0]["files"][0].get("patch").is_none(),
        "{stats}"
    );
    let none = mcp.call("get_diff", json!({ "paths": ["README"] }));
    assert_eq!(none["repos"][0]["files"], json!([]), "{none}");

    // Agrees with what the UI is shown.
    let ui: Vec<Value> = server
        .get(&format!(
            "/task-attempts/{}/branch-status",
            attempt.workspace_id
        ))
        .await;
    assert_eq!(ui[0]["head_oid"], status[0]["head_oid"]);
}

#[tokio::test]
async fn target_branch_and_branch_name_can_be_changed_by_the_agent() {
    let server = TestServer::start().await;
    let (fx, attempt, mut mcp) = agent_in_worktree(&server, &[("README", "hello\n")]).await;
    server.git(&fx.repo_path, &["branch", "release/1.0"]);

    let listed = mcp.call("list_branches", json!({ "query": "RELEASE" }));
    let names: Vec<&str> = listed["branches"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        ["release/1.0"],
        "query is case-insensitive: {listed}"
    );
    assert_eq!(listed["target_branch"], "main");

    let changed = mcp.call("set_target_branch", json!({ "branch": "release/1.0" }));
    assert_eq!(changed["previous_target_branch"], "main");
    assert_eq!(changed["target_branch"], "release/1.0");
    let ui: Vec<Value> = server
        .get(&format!(
            "/task-attempts/{}/branch-status",
            attempt.workspace_id
        ))
        .await;
    assert_eq!(ui[0]["target_branch_name"], "release/1.0");

    let missing = tool_error(&mut mcp, "set_target_branch", json!({ "branch": "nope" }));
    assert_eq!(missing["success"], false, "{missing}");

    let renamed = mcp.call(
        "rename_branch",
        json!({ "new_branch_name": "lr/agent-renamed" }),
    );
    assert_eq!(renamed["branch"], "lr/agent-renamed");
    assert_eq!(
        attempt.workspace(&server).await["branch"],
        "lr/agent-renamed"
    );
    let checkout = attempt.checkout(&server, &fx).await;
    assert_eq!(
        server
            .git(&checkout, &["rev-parse", "--abbrev-ref", "HEAD"])
            .trim(),
        "lr/agent-renamed"
    );
}

#[tokio::test]
async fn an_agent_cannot_rewrite_its_own_prompt_but_can_retitle_and_report() {
    let server = TestServer::start().await;
    let (_fx, attempt, mut mcp) = agent_in_worktree(&server, &[("README", "hello\n")]).await;

    let refused = tool_error(
        &mut mcp,
        "update_task",
        json!({ "task_id": attempt.task_id, "description": "a new prompt" }),
    );
    assert!(
        refused["error"]
            .as_str()
            .unwrap()
            .contains("set_status_summary"),
        "{refused}"
    );
    assert_eq!(attempt.task(&server).await["description"], Value::Null);

    let updated = mcp.call(
        "update_task",
        json!({ "task_id": attempt.task_id, "title": "Clearer title" }),
    );
    assert_eq!(updated["task"]["title"], "Clearer title");

    mcp.call("set_status_summary", json!({ "status_summary": "PR open" }));
    let got = mcp.call("get_task", json!({ "task_id": attempt.task_id }));
    assert_eq!(got["task"]["title"], "Clearer title");
    assert_eq!(got["task"]["status_summary"], "PR open");
    mcp.call("set_status_summary", json!({ "status_summary": "" }));
    assert_eq!(attempt.task(&server).await["status_summary"], Value::Null);
}

#[tokio::test]
async fn the_agent_can_manage_other_tasks_in_its_project() {
    let server = TestServer::start().await;
    let (fx, attempt, mut mcp) = agent_in_worktree(&server, &[("README", "hello\n")]).await;

    let created = mcp.call(
        "create_task",
        json!({ "project_id": fx.project_id, "title": "Follow-up", "description": "later" }),
    );
    let other = created["task_id"].as_str().unwrap().to_string();

    // Another task's description can be changed.
    let edited = mcp.call(
        "update_task",
        json!({ "task_id": other, "description": "sooner", "status": "inprogress" }),
    );
    assert_eq!(edited["task"]["description"], "sooner");
    assert_eq!(edited["task"]["status"], "inprogress");

    let all = mcp.call("list_tasks", json!({ "project_id": fx.project_id }));
    assert_eq!(all["count"], 2, "{all}");
    let in_review = mcp.call(
        "list_tasks",
        json!({ "project_id": fx.project_id, "status": "inreview" }),
    );
    let ids: Vec<&str> = in_review["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, [attempt.task_id.as_str()]);
    let limited = mcp.call(
        "list_tasks",
        json!({ "project_id": fx.project_id, "limit": 1 }),
    );
    assert_eq!(limited["tasks"].as_array().unwrap().len(), 1);

    let bad_status = tool_error(
        &mut mcp,
        "list_tasks",
        json!({ "project_id": fx.project_id, "status": "someday" }),
    );
    assert_eq!(bad_status["success"], false);

    let deleted = mcp.call("delete_task", json!({ "task_id": other }));
    assert_eq!(deleted["deleted_task_id"], other.as_str());
    let resp = server
        .request(reqwest::Method::GET, &format!("/tasks/{other}"), None)
        .await;
    assert_eq!(resp.status(), reqwest::StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn repo_scripts_can_be_read_and_set() {
    let server = TestServer::start().await;
    let (fx, _attempt, mut mcp) = agent_in_worktree(&server, &[("README", "hello\n")]).await;

    let repos = mcp.call("list_repos", json!({ "project_id": fx.project_id }));
    assert_eq!(repos["count"], 1);
    assert_eq!(repos["repos"][0]["id"], fx.repo_id.as_str());

    for (tool, field, script) in [
        ("update_setup_script", "setup_script", "pnpm i"),
        ("update_cleanup_script", "cleanup_script", "rm -rf tmp"),
        ("update_dev_server_script", "dev_server_script", "pnpm dev"),
    ] {
        let done = mcp.call(tool, json!({ "repo_id": fx.repo_id, "script": script }));
        assert_eq!(done["field"], field);
        let repo = mcp.call("get_repo", json!({ "repo_id": fx.repo_id }));
        assert_eq!(repo[field], script, "{tool}");
        // And the UI sees it.
        let ui: Value = server.get(&format!("/repos/{}", fx.repo_id)).await;
        assert_eq!(ui[field], script, "{tool}");
    }

    let unknown = tool_error(
        &mut mcp,
        "get_repo",
        json!({ "repo_id": "00000000-0000-0000-0000-000000000000" }),
    );
    assert_eq!(unknown["success"], false);
}

#[tokio::test]
async fn an_agent_can_start_another_task() {
    let server = TestServer::start().await;
    let (fx, _attempt, mut mcp) = agent_in_worktree(&server, &[("README", "hello\n")]).await;
    let created = mcp.call(
        "create_task",
        json!({ "project_id": fx.project_id, "title": "Spin-off" }),
    );
    let task_id = created["task_id"].as_str().unwrap().to_string();

    let started = mcp.call(
        "start_workspace_session",
        json!({
            "task_id": task_id,
            "executor": "CLAUDE_CODE",
            "repos": [{ "repo_id": fx.repo_id, "base_branch": "main" }],
        }),
    );
    let workspace_id = started["workspace_id"]
        .as_str()
        .unwrap_or_else(|| panic!("no workspace_id: {started}"))
        .to_string();

    // It runs (the mock agent) and lands in review like any attempt.
    crate::support::eventually(
        "the spun-off task to reach In Review",
        std::time::Duration::from_secs(30),
        || async {
            let task: Value = server.get(&format!("/tasks/{task_id}")).await;
            (task["status"] == "inreview").then_some(())
        },
    )
    .await;
    let ws: Value = server.get(&format!("/task-attempts/{workspace_id}")).await;
    assert_eq!(ws["task_id"], task_id.as_str());

    let bad = tool_error(
        &mut mcp,
        "start_workspace_session",
        json!({
            "task_id": task_id,
            "executor": "NOT_AN_AGENT",
            "repos": [{ "repo_id": fx.repo_id, "base_branch": "main" }],
        }),
    );
    assert_eq!(bad["success"], false);
}

/// The question round trip an agent without its own question tool depends on
/// (Cursor, Codex, ...): the agent calls `ask_user_question` over MCP, the
/// call blocks, the question appears on the agent's tool-call entry for the
/// UI, the user answers there, and the call returns the answer.
#[tokio::test]
async fn an_agent_question_is_answered_through_the_ui_and_returned_over_mcp() {
    let server = TestServer::start_with(&[("LR_QA_MOCK_ASK_PAUSE_SECS", "30")]).await;
    let fx = server
        .project_with_repo("demo", &[("README", "hello\n")])
        .await;
    // The mock asks when its prompt says so, then waits as if blocked.
    let attempt = Attempt::start(&server, &fx, "Pick a database [qa-mock:ask]").await;
    let process_id = crate::support::eventually(
        "the agent to be running",
        std::time::Duration::from_secs(30),
        || async {
            let p = attempt.processes(&server).await.into_iter().next()?;
            (p["status"] == "running").then(|| p["id"].as_str().unwrap().to_string())
        },
    )
    .await;
    let mut log = PatchStream::open(
        &server,
        &format!("/execution-processes/{process_id}/normalized-logs/ws"),
    )
    .await;
    log.until("the agent's ask_user_question call", |s| {
        tool_entry(&s.doc, "ask_user_question").is_some()
    })
    .await;

    // The agent's MCP server, in its checkout, asks; this blocks until answered.
    let checkout = attempt.checkout(&server, &fx).await;
    let (mut mcp, _) = McpClient::start(&server, &checkout);
    let asking = std::thread::spawn(move || {
        mcp.request(
            "tools/call",
            json!({
                "name": "ask_user_question",
                "arguments": { "questions": [{
                    "header": "Database",
                    "question": "Which database should the QA mock use?",
                    "options": [
                        { "label": "Postgres", "description": "Server, more setup." },
                        { "label": "SQLite", "description": "A file, no server." }
                    ]
                }]}
            }),
        )
    });

    // The UI sees the question waiting on that entry, and answers it.
    log.until("the question to be pending", |s| {
        tool_entry(&s.doc, "ask_user_question")
            .is_some_and(|e| e["entry_type"]["status"]["status"] == "pending_approval")
    })
    .await;
    let entry = tool_entry(&log.doc, "ask_user_question").unwrap();
    let approval_id = entry["entry_type"]["status"]["approval_id"]
        .as_str()
        .unwrap()
        .to_string();
    let status: Value = server
        .post(
            &format!("/approvals/{approval_id}/respond"),
            json!({
                "execution_process_id": process_id,
                "status": {
                    "status": "answered",
                    "answers": [{ "header": "Database", "selected": ["SQLite"] }],
                },
            }),
        )
        .await;
    assert_eq!(status["status"], "answered", "{status}");

    let result = asking
        .join()
        .unwrap()
        .unwrap_or_else(|e| panic!("protocol error: {e}"));
    assert_ne!(result["isError"], json!(true), "{result}");
    let answer: Value =
        serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap();
    let text = answer["answer"]
        .as_str()
        .unwrap_or_else(|| panic!("{answer}"));
    assert!(text.contains("SQLite"), "{text}");
    assert!(!text.contains("Postgres"), "{text}");

    // The entry records the answer for the conversation view.
    log.until("the entry to show the answer", |s| {
        tool_entry(&s.doc, "ask_user_question")
            .is_some_and(|e| e["entry_type"]["status"]["status"] == "answered")
    })
    .await;
    log.close().await;
}

#[tokio::test]
async fn asking_with_no_agent_running_is_an_error_not_a_hang() {
    let server = TestServer::start().await;
    let (_fx, _attempt, mut mcp) = agent_in_worktree(&server, &[("README", "hello\n")]).await;
    // The attempt has finished, so nothing is waiting for an answer.
    let refused = tool_error(
        &mut mcp,
        "ask_user_question",
        json!({ "questions": [{
            "header": "Late",
            "question": "Anyone there?",
            "options": [{ "label": "Yes" }, { "label": "No" }]
        }]}),
    );
    assert_eq!(refused["success"], false, "{refused}");
    let empty = tool_error(&mut mcp, "ask_user_question", json!({ "questions": [] }));
    assert_eq!(empty["success"], false);
}

/// The conversation entry of the latest tool call whose name ends in `suffix`
/// (agents namespace MCP tools differently, e.g. `mcp__vibe_kanban__…`).
fn tool_entry(doc: &Value, suffix: &str) -> Option<Value> {
    let entries = doc["entries"].as_object()?;
    let mut found: Vec<(usize, Value)> = entries
        .iter()
        .filter_map(|(k, v)| {
            let content = &v["content"];
            let name = content["entry_type"]["tool_name"].as_str()?;
            name.ends_with(suffix)
                .then(|| (k.parse().unwrap(), content.clone()))
        })
        .collect();
    found.sort_by_key(|(i, _)| *i);
    found.pop().map(|(_, v)| v)
}
