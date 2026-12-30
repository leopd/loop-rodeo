//! Looptags end to end (`docs/design/looptags.md`), with the QA mock agent
//! (`qa-mode` only): hooks firing at the end of a main-agent turn, looptag
//! agents, `tell_agent` delivery, tool-only hooks, paused firings, timers and
//! the MCP tools.
//!
//! Definitions are written to the user scope, which in the sandbox is
//! `<asset dir>/looptags`.

use std::time::Duration;

use reqwest::Method;
use serde_json::{Value, json};

use crate::support::{Fixture, McpClient, PatchStream, TestServer, eventually};

const TIMEOUT: Duration = Duration::from_secs(40);

/// Write a user-scope looptag definition.
fn define(server: &TestServer, name: &str, looptag_md: &str) {
    let dir = server.root().join("assets/looptags").join(name);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("LOOPTAG.md"), looptag_md).unwrap();
}

async fn enable_looptags(server: &TestServer) {
    let info: Value = server.get("/info").await;
    let mut config = info["config"].clone();
    config["looptags_enabled"] = json!(true);
    let _: Value = server.put("/config", config).await;
}

struct Card {
    task_id: String,
    workspace_id: String,
}

/// A task with `looptags` attached before its first attempt starts.
async fn start_card(server: &TestServer, fx: &Fixture, title: &str, looptags: &[&str]) -> Card {
    let task = server.create_task(&fx.project_id, title).await;
    let task_id = task["id"].as_str().unwrap().to_string();
    for name in looptags {
        let _: Value = server
            .post(
                &format!("/tasks/{task_id}/looptags"),
                json!({ "name": name, "position": null }),
            )
            .await;
    }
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
    Card {
        task_id,
        workspace_id: workspace["id"].as_str().unwrap().to_string(),
    }
}

impl Card {
    async fn sessions(&self, server: &TestServer) -> Vec<Value> {
        server
            .get(&format!("/sessions?workspace_id={}", self.workspace_id))
            .await
    }

    async fn main_session(&self, server: &TestServer) -> String {
        let sessions = self.sessions(server).await;
        let main = sessions
            .iter()
            .find(|s| s["looptag_name"].is_null())
            .expect("a main session");
        main["id"].as_str().unwrap().to_string()
    }

    async fn looptag_sessions(&self, server: &TestServer) -> Vec<Value> {
        self.sessions(server)
            .await
            .into_iter()
            .filter(|s| !s["looptag_name"].is_null())
            .collect()
    }

    async fn events(&self, server: &TestServer) -> Vec<Value> {
        server
            .get(&format!("/tasks/{}/looptag-events", self.task_id))
            .await
    }

    async fn event_kinds(&self, server: &TestServer) -> Vec<String> {
        self.events(server)
            .await
            .iter()
            .map(|e| e["kind"].as_str().unwrap().to_string())
            .collect()
    }

    async fn looptags(&self, server: &TestServer) -> Value {
        server
            .get(&format!("/tasks/{}/looptags", self.task_id))
            .await
    }

    /// Nothing running and the card In Review.
    async fn wait_until_in_review(&self, server: &TestServer, fx: &Fixture) {
        eventually("the card to settle in In Review", TIMEOUT, || async {
            let tasks: Vec<Value> = server
                .get(&format!("/tasks?project_id={}", fx.project_id))
                .await;
            let task = tasks
                .into_iter()
                .find(|t| t["id"] == self.task_id.as_str())?;
            (task["status"] == "inreview" && task["has_in_progress_attempt"] == false).then_some(())
        })
        .await;
    }

    async fn checkout(&self, server: &TestServer, fx: &Fixture) -> std::path::PathBuf {
        let ws: Value = server
            .get(&format!("/task-attempts/{}", self.workspace_id))
            .await;
        std::path::PathBuf::from(ws["container_ref"].as_str().unwrap())
            .join(fx.repo_path.file_name().unwrap())
    }
}

/// A session's execution processes, oldest first.
async fn processes(server: &TestServer, session_id: &str) -> Vec<Value> {
    let stream = PatchStream::connect(
        server,
        &format!("/execution-processes/stream/session/ws?session_id={session_id}"),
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

fn prompt_of(process: &Value) -> String {
    let typ = &process["executor_action"]["typ"];
    typ["prompt"].as_str().unwrap_or_default().to_string()
}

async fn coding_prompts(server: &TestServer, session_id: &str) -> Vec<String> {
    processes(server, session_id)
        .await
        .iter()
        .filter(|p| p["run_reason"] == "codingagent")
        .map(prompt_of)
        .collect()
}

#[tokio::test]
async fn a_turn_end_looptag_starts_a_looptag_agent_before_the_card_lands_in_review() {
    let server = TestServer::start().await;
    enable_looptags(&server).await;
    define(
        &server,
        "checker",
        "---\ndescription: checks the work\nturn_end: {}\n---\nCheck the work on {{task_title}}. Firing {{firing}} of {{max_firings}}.",
    );
    let fx = server
        .project_with_repo("app", &[("data.csv", "a\n")])
        .await;
    let card = start_card(&server, &fx, "Add a feature", &["checker"]).await;
    card.wait_until_in_review(&server, &fx).await;

    let agents = card.looptag_sessions(&server).await;
    assert_eq!(agents.len(), 1, "{agents:?}");
    assert_eq!(agents[0]["looptag_name"], "checker");
    let prompts = coding_prompts(&server, agents[0]["id"].as_str().unwrap()).await;
    assert_eq!(prompts.len(), 1);
    // The firing's own variables and the standard ones are filled in.
    assert!(
        prompts[0].starts_with("Check the work on Add a feature. Firing 1 of 10."),
        "{}",
        prompts[0]
    );

    // The looptag agent said nothing, so the main agent ran once.
    let main = card.main_session(&server).await;
    assert_eq!(coding_prompts(&server, &main).await.len(), 1);

    let events = card.events(&server).await;
    let fired: Vec<&Value> = events.iter().filter(|e| e["kind"] == "fired").collect();
    assert_eq!(fired.len(), 1, "{events:?}");
    assert_eq!(fired[0]["session_id"], agents[0]["id"]);
    assert_eq!(fired[0]["detail"]["trigger"], "turn_end");
    assert_eq!(fired[0]["detail"]["source"], "user:checker");

    let state = card.looptags(&server).await;
    assert_eq!(state["attached"][0]["firings"], 1);
    assert_eq!(state["attached"][0]["rested"], true);
}

#[tokio::test]
async fn tell_agent_reaches_the_main_agent_as_one_labelled_follow_up() {
    // The looptag agent's prompt asks the mock to pause, as an agent does
    // while it works, so the test can call `tell_agent` as that agent.
    let server = TestServer::start_with(&[("LR_QA_MOCK_ASK_PAUSE_SECS", "4")]).await;
    enable_looptags(&server).await;
    define(
        &server,
        "review",
        "---\nturn_end:\n  repeat: once_per_operator_message\n---\n[qa-mock:ask] Review the work.",
    );
    let fx = server
        .project_with_repo("app", &[("data.csv", "a\n")])
        .await;
    let card = start_card(&server, &fx, "Add a feature", &["review"]).await;

    let agent = eventually("the review agent to start", TIMEOUT, || async {
        card.looptag_sessions(&server).await.into_iter().next()
    })
    .await;
    let agent_id = agent["id"].as_str().unwrap().to_string();

    // The MCP server as the looptag agent's CLI would start it: in the
    // worktree, with the session in its environment.
    let checkout = card.checkout(&server, &fx).await;
    let (mut mcp, _) = McpClient::start_with(&server, &checkout, &[("LR_SESSION_ID", &agent_id)]);
    let names = mcp.tool_names();
    assert!(names.iter().any(|n| n == "tell_agent"), "{names:?}");
    let reply = mcp.call(
        "tell_agent",
        json!({ "message": "Please handle the empty case." }),
    );
    assert_eq!(reply["queued"], true, "{reply}");
    drop(mcp);

    card.wait_until_in_review(&server, &fx).await;

    let main = card.main_session(&server).await;
    let prompts = coding_prompts(&server, &main).await;
    assert_eq!(prompts.len(), 2, "{prompts:?}");
    let delivery = &prompts[1];
    assert!(delivery.contains("not from the operator"), "{delivery}");
    assert!(delivery.contains("## From looptag `review`"), "{delivery}");
    assert!(
        delivery.contains("Please handle the empty case."),
        "{delivery}"
    );

    // Once per operator message: the delivery's turn didn't fire it again.
    assert_eq!(card.looptag_sessions(&server).await.len(), 1);
    let kinds = card.event_kinds(&server).await;
    assert!(kinds.contains(&"told".to_string()), "{kinds:?}");
    assert!(kinds.contains(&"delivered".to_string()), "{kinds:?}");
    let told = card
        .events(&server)
        .await
        .into_iter()
        .find(|e| e["kind"] == "told")
        .unwrap();
    assert_eq!(told["actor_session_id"], agent_id.as_str());
}

#[tokio::test]
async fn a_tool_only_hook_hands_over_to_the_next_stage_whose_text_starts_every_turn() {
    let server = TestServer::start().await;
    enable_looptags(&server).await;
    define(
        &server,
        "plan",
        "---\nturn_end:\n  tools:\n    - looptag_detach: {name: plan}\n    - looptag_attach: {name: implement}\n---\n",
    );
    define(
        &server,
        "implement",
        "---\nturn_start: {}\n---\nImplement the plan in PLAN.md.",
    );
    let fx = server
        .project_with_repo("app", &[("data.csv", "a\n")])
        .await;
    let card = start_card(&server, &fx, "Plan then build", &["plan"]).await;
    card.wait_until_in_review(&server, &fx).await;

    // No agent: the hook only ran its tool calls.
    assert!(card.looptag_sessions(&server).await.is_empty());
    let state = card.looptags(&server).await;
    let names: Vec<&str> = state["attached"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["implement"]);

    // The operator's next message starts with implement's standing text.
    let main = card.main_session(&server).await;
    let _: Value = server
        .post(
            &format!("/sessions/{main}/follow-up"),
            json!({
                "prompt": "Go ahead.",
                "executor_profile_id": { "executor": "CLAUDE_CODE", "variant": null },
                "retry_process_id": null,
                "force_when_dirty": null,
                "perform_git_reset": null,
            }),
        )
        .await;
    card.wait_until_in_review(&server, &fx).await;
    let prompts = coding_prompts(&server, &main).await;
    let last = prompts.last().unwrap();
    assert!(last.starts_with("# Looptag instructions"), "{last}");
    assert!(last.contains("Implement the plan in PLAN.md."), "{last}");
    assert!(last.ends_with("Go ahead."), "{last}");
}

#[tokio::test]
async fn an_unmapped_alias_pauses_the_firing_and_holds_the_card_until_it_is_mapped() {
    let server = TestServer::start().await;
    enable_looptags(&server).await;
    define(
        &server,
        "review",
        "---\nmodel: strong\nturn_end: {}\n---\nReview it.",
    );
    let fx = server
        .project_with_repo("app", &[("data.csv", "a\n")])
        .await;
    let card = start_card(&server, &fx, "Add a feature", &["review"]).await;

    let needed = eventually("the firing to pause on the alias", TIMEOUT, || async {
        let state: Value = server.get("/looptags/model-aliases").await;
        let needed = state["needed"].as_array()?.first()?.clone();
        Some(needed)
    })
    .await;
    assert_eq!(needed["alias"], "strong");
    assert_eq!(needed["looptag"], "review");
    assert!(card.looptag_sessions(&server).await.is_empty());
    // Held: the main agent is done, but the card isn't finalized.
    tokio::time::sleep(Duration::from_millis(500)).await;
    let task: Value = server.get(&format!("/tasks/{}", card.task_id)).await;
    assert_eq!(task["status"], "inprogress");

    let _: Value = server
        .put(
            "/looptags/model-aliases/strong",
            json!({ "profile": { "executor": "CLAUDE_CODE", "variant": null } }),
        )
        .await;
    card.wait_until_in_review(&server, &fx).await;
    assert_eq!(card.looptag_sessions(&server).await.len(), 1);
    let state: Value = server.get("/looptags/model-aliases").await;
    assert_eq!(state["needed"], json!([]));
}

#[tokio::test]
async fn a_timer_looptag_fires_only_while_the_card_is_in_progress() {
    // A slow mock keeps the main agent running, and the card In Progress, for
    // a few seconds; a timer "minute" is one second.
    let server = TestServer::start_with(&[
        ("LR_LOOPTAG_SECONDS_PER_MINUTE", "1"),
        ("LR_QA_MOCK_LINE_DELAY_SECS", "0.5"),
    ])
    .await;
    enable_looptags(&server).await;
    define(
        &server,
        "status",
        "---\ntimer:\n  every_minutes: 1\n  tools:\n    - set_status_summary: {status_summary: Checked by the timer}\n---\n",
    );
    let fx = server
        .project_with_repo("app", &[("data.csv", "a\n")])
        .await;
    let card = start_card(&server, &fx, "Add a feature", &["status"]).await;

    eventually(
        "the timer to fire while the agent runs",
        TIMEOUT,
        || async {
            let task: Value = server.get(&format!("/tasks/{}", card.task_id)).await;
            (task["status_summary"] == "Checked by the timer").then_some(())
        },
    )
    .await;
    card.wait_until_in_review(&server, &fx).await;

    // In Review waits for the operator: the timer rests.
    let fired = |events: Vec<Value>| events.iter().filter(|e| e["kind"] == "fired").count();
    let before = fired(card.events(&server).await);
    assert!(before >= 1);
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(fired(card.events(&server).await), before);
}

#[tokio::test]
async fn a_persistent_looptag_agent_continues_its_session_and_a_fresh_one_does_not() {
    let server = TestServer::start().await;
    enable_looptags(&server).await;
    define(
        &server,
        "keeper",
        "---\nturn_end:\n  agent_session: persistent\n---\nCheck again, firing {{firing}}.",
    );
    define(&server, "fresh", "---\nturn_end: {}\n---\nCheck afresh.");
    let fx = server
        .project_with_repo("app", &[("data.csv", "a\n")])
        .await;
    let card = start_card(&server, &fx, "Two turns", &["keeper", "fresh"]).await;
    card.wait_until_in_review(&server, &fx).await;

    // A second operator turn fires both again.
    let main = card.main_session(&server).await;
    let _: Value = server
        .post(
            &format!("/sessions/{main}/follow-up"),
            json!({
                "prompt": "One more thing.",
                "executor_profile_id": { "executor": "CLAUDE_CODE", "variant": null },
                "retry_process_id": null,
                "force_when_dirty": null,
                "perform_git_reset": null,
            }),
        )
        .await;
    eventually("both looptags to fire twice", TIMEOUT, || async {
        let fired = card
            .events(&server)
            .await
            .into_iter()
            .filter(|e| e["kind"] == "fired")
            .count();
        (fired == 4).then_some(())
    })
    .await;
    card.wait_until_in_review(&server, &fx).await;

    let agents = card.looptag_sessions(&server).await;
    let of = |name: &str| -> Vec<String> {
        agents
            .iter()
            .filter(|s| s["looptag_name"] == name)
            .map(|s| s["id"].as_str().unwrap().to_string())
            .collect()
    };
    assert_eq!(of("fresh").len(), 2, "{agents:?}");
    let keeper = of("keeper");
    assert_eq!(keeper.len(), 1, "{agents:?}");
    let prompts = coding_prompts(&server, &keeper[0]).await;
    assert_eq!(prompts.len(), 2, "{prompts:?}");
    assert!(
        prompts[1].starts_with("Check again, firing 2."),
        "{prompts:?}"
    );

    let resumed: Vec<Value> = card
        .events(&server)
        .await
        .into_iter()
        .filter(|e| e["kind"] == "fired" && e["looptag_name"] == "keeper")
        .map(|e| e["detail"]["resumed"].clone())
        .collect();
    assert_eq!(resumed, [json!(false), json!(true)]);
}

#[tokio::test]
async fn the_operator_orders_looptags_and_unknown_names_list_the_valid_ones() {
    let server = TestServer::start().await;
    enable_looptags(&server).await;
    let fx = server
        .project_with_repo("app", &[("data.csv", "a\n")])
        .await;
    let task = server.create_task(&fx.project_id, "Ordering").await;
    let id = task["id"].as_str().unwrap();

    for name in ["review", "tests-pass", "plan"] {
        let _: Value = server
            .post(
                &format!("/tasks/{id}/looptags"),
                json!({ "name": name, "position": null }),
            )
            .await;
    }
    let state: Value = server
        .post(
            &format!("/tasks/{id}/looptags/plan/move"),
            json!({ "position": 0 }),
        )
        .await;
    let order: Vec<&str> = state["attached"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["name"].as_str().unwrap())
        .collect();
    assert_eq!(order, ["plan", "review", "tests-pass"]);
    // The built-ins are found and described.
    assert_eq!(
        state["attached"][1]["definition"]["qualified_name"],
        "builtin:review"
    );
    assert_eq!(
        state["attached"][1]["model_problem"],
        json!({ "kind": "unmapped", "alias": "strong" })
    );

    let body = server
        .envelope(
            Method::POST,
            &format!("/tasks/{id}/looptags"),
            Some(json!({ "name": "nope", "position": null })),
        )
        .await;
    assert_eq!(body["success"], false, "{body}");
    let message = body["message"].as_str().unwrap_or_default();
    assert!(message.contains("no looptag named `nope`"), "{body}");
    assert!(message.contains("review"), "{body}");

    let body = server
        .envelope(
            Method::DELETE,
            &format!("/tasks/{id}/looptags/review"),
            None,
        )
        .await;
    assert_eq!(body["success"], true, "{body}");
    let events: Vec<Value> = server.get(&format!("/tasks/{id}/looptag-events")).await;
    let kinds: Vec<&str> = events.iter().map(|e| e["kind"].as_str().unwrap()).collect();
    assert_eq!(
        kinds,
        ["attached", "attached", "attached", "moved", "detached"]
    );
}

#[tokio::test]
async fn looptag_tools_are_offered_only_while_looptags_are_on() {
    let server = TestServer::start().await;
    let fx = server
        .project_with_repo("app", &[("data.csv", "a\n")])
        .await;
    let card = start_card(&server, &fx, "Tools", &[]).await;
    card.wait_until_in_review(&server, &fx).await;
    let checkout = card.checkout(&server, &fx).await;

    let (mut mcp, _) = McpClient::start(&server, &checkout);
    assert!(!mcp.tool_names().iter().any(|n| n == "looptag_list"));
    drop(mcp);

    enable_looptags(&server).await;
    let (mut mcp, _) = McpClient::start(&server, &checkout);
    assert!(mcp.tool_names().iter().any(|n| n == "looptag_list"));
    // The main agent isn't a looptag agent: it can't tell itself things.
    let result = mcp
        .request(
            "tools/call",
            json!({ "name": "tell_agent", "arguments": { "message": "hi" } }),
        )
        .unwrap();
    assert_eq!(result["isError"], json!(true), "{result}");
    let listed = mcp.call("looptag_list", json!({}));
    assert!(
        listed["available"].as_array().unwrap().len() >= 5,
        "{listed}"
    );
    drop(mcp);
}
