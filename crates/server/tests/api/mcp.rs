//! The `vibe_kanban` MCP server (`mcp_task_server`), driven over stdio the way
//! an agent drives it, against a real server. Workspace tools, which need an
//! attempt's worktree, are tested in `attempts.rs`.

use serde_json::{Value, json};

use crate::support::{McpClient, TestServer};

#[tokio::test]
async fn outside_a_workspace_it_offers_the_project_tools_only() {
    let server = TestServer::start().await;
    let (mut mcp, init) = McpClient::start(&server, server.root());

    assert_eq!(init["serverInfo"]["name"], "vibe-kanban");
    assert!(init["capabilities"]["tools"].is_object(), "{init}");
    let instructions = init["instructions"].as_str().unwrap();
    assert!(!instructions.contains("inside a Vibe Kanban workspace"));

    let tools = mcp.tool_names();
    for tool in ["list_projects", "list_tasks", "create_task", "get_task"] {
        assert!(
            tools.contains(&tool.to_string()),
            "{tool} missing: {tools:?}"
        );
    }
    for tool in ["get_context", "set_status_summary", "get_diff"] {
        assert!(
            !tools.contains(&tool.to_string()),
            "{tool} offered: {tools:?}"
        );
    }
}

#[tokio::test]
async fn it_lists_projects_and_creates_tasks_through_the_api() {
    let server = TestServer::start().await;
    let fx = server
        .project_with_repo("alpha", &[("README", "hello\n")])
        .await;
    let (mut mcp, _) = McpClient::start(&server, server.root());

    let listed = mcp.call("list_projects", json!({}));
    assert_eq!(listed["count"], 1);
    assert_eq!(listed["projects"][0]["id"], fx.project_id.as_str());
    assert_eq!(listed["projects"][0]["name"], "alpha");

    let created = mcp.call(
        "create_task",
        json!({ "project_id": fx.project_id, "title": "From MCP", "description": "via stdio" }),
    );
    let task_id = created["task_id"].as_str().expect("task_id").to_string();

    let task: Value = server.get(&format!("/tasks/{task_id}")).await;
    assert_eq!(task["title"], "From MCP");
    assert_eq!(task["description"], "via stdio");
    assert_eq!(task["project_id"], fx.project_id.as_str());
}

#[tokio::test]
async fn unknown_tools_and_bad_arguments_are_errors_not_crashes() {
    let server = TestServer::start().await;
    let (mut mcp, _) = McpClient::start(&server, server.root());

    let unknown = mcp.request(
        "tools/call",
        json!({ "name": "no_such_tool", "arguments": {} }),
    );
    assert!(unknown.is_err(), "{unknown:?}");

    // create_task without its required project_id.
    let bad = mcp.request(
        "tools/call",
        json!({ "name": "create_task", "arguments": { "title": "x" } }),
    );
    assert!(
        bad.is_err() || bad.as_ref().unwrap()["isError"] == json!(true),
        "{bad:?}"
    );

    // Still serving.
    assert_eq!(mcp.call("list_projects", json!({}))["count"], 0);
}
