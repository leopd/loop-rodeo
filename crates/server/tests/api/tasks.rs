use reqwest::{Method, StatusCode};
use serde_json::{Value, json};

use crate::support::TestServer;

fn titles(tasks: &[Value]) -> Vec<&str> {
    tasks.iter().map(|t| t["title"].as_str().unwrap()).collect()
}

#[tokio::test]
async fn task_lifecycle_without_an_agent() {
    let server = TestServer::start().await;
    let fx = server.project_with_repo("p", &[]).await;

    let task = server.create_task(&fx.project_id, "Write docs").await;
    let id = task["id"].as_str().unwrap();
    assert_eq!(task["status"], "todo");

    let listed: Vec<Value> = server
        .get(&format!("/tasks?project_id={}", fx.project_id))
        .await;
    assert_eq!(titles(&listed), ["Write docs"]);
    assert_eq!(listed[0]["has_in_progress_attempt"], false);
    assert_eq!(listed[0]["last_attempt_failed"], false);

    let updated: Value = server
        .put(
            &format!("/tasks/{id}"),
            json!({
                "title": "Write better docs",
                "description": "with examples",
                "status": "inprogress",
                "parent_workspace_id": null,
                "image_ids": null,
            }),
        )
        .await;
    assert_eq!(updated["title"], "Write better docs");
    assert_eq!(updated["description"], "with examples");
    assert_eq!(updated["status"], "inprogress");

    let fetched: Value = server.get(&format!("/tasks/{id}")).await;
    assert_eq!(fetched["status"], "inprogress");

    let resp = server
        .request(Method::DELETE, &format!("/tasks/{id}"), None)
        .await;
    assert!(resp.status().is_success(), "{}", resp.status());
    let resp = server
        .request(Method::GET, &format!("/tasks/{id}"), None)
        .await;
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn unknown_task_is_not_found() {
    let server = TestServer::start().await;
    let resp = server
        .request(
            Method::GET,
            "/tasks/00000000-0000-0000-0000-000000000000",
            None,
        )
        .await;
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn tasks_are_listed_per_project() {
    let server = TestServer::start().await;
    let a = server.project_with_repo("a", &[]).await;
    let b = server.project_with_repo("b", &[]).await;
    server.create_task(&a.project_id, "in a").await;
    server.create_task(&b.project_id, "in b").await;

    let listed: Vec<Value> = server
        .get(&format!("/tasks?project_id={}", a.project_id))
        .await;
    assert_eq!(titles(&listed), ["in a"]);
}

#[tokio::test]
async fn reorder_moves_a_task_between_neighbours_and_columns() {
    let server = TestServer::start().await;
    let fx = server.project_with_repo("p", &[]).await;
    for title in ["first", "second", "third"] {
        server.create_task(&fx.project_id, title).await;
    }
    let column = |tasks: &[Value]| {
        let mut todo: Vec<Value> = tasks
            .iter()
            .filter(|t| t["status"] == "todo")
            .cloned()
            .collect();
        todo.sort_by(|a, b| {
            a["position"]
                .as_f64()
                .partial_cmp(&b["position"].as_f64())
                .unwrap()
        });
        titles(&todo)
            .into_iter()
            .map(String::from)
            .collect::<Vec<_>>()
    };
    let listed: Vec<Value> = server
        .get(&format!("/tasks?project_id={}", fx.project_id))
        .await;
    let id_of = |title: &str| listed.iter().find(|t| t["title"] == title).unwrap()["id"].clone();
    // New tasks go on top of the column.
    assert_eq!(column(&listed), ["third", "second", "first"]);

    // Drag "first" from the bottom to between "third" and "second".
    let _: Value = server
        .post(
            &format!("/tasks/{}/reorder", id_of("first").as_str().unwrap()),
            json!({
                "status": "todo",
                "above_task_id": id_of("third"),
                "below_task_id": id_of("second"),
            }),
        )
        .await;
    let listed: Vec<Value> = server
        .get(&format!("/tasks?project_id={}", fx.project_id))
        .await;
    assert_eq!(column(&listed), ["third", "first", "second"]);

    // Dropping into another column changes the status.
    let moved: Value = server
        .post(
            &format!("/tasks/{}/reorder", id_of("second").as_str().unwrap()),
            json!({ "status": "done", "above_task_id": null, "below_task_id": null }),
        )
        .await;
    assert_eq!(moved["status"], "done");
    let listed: Vec<Value> = server
        .get(&format!("/tasks?project_id={}", fx.project_id))
        .await;
    assert_eq!(column(&listed), ["third", "first"]);
}

#[tokio::test]
async fn status_summary_is_set_and_cleared() {
    let server = TestServer::start().await;
    let fx = server.project_with_repo("p", &[]).await;
    let task = server.create_task(&fx.project_id, "t").await;
    let path = format!("/tasks/{}/status-summary", task["id"].as_str().unwrap());

    let set: Value = server
        .put(
            &path,
            json!({ "status_summary": "  PR open, awaiting review  " }),
        )
        .await;
    assert_eq!(set["status_summary"], "PR open, awaiting review");

    let cleared: Value = server.put(&path, json!({ "status_summary": "" })).await;
    assert_eq!(cleared["status_summary"], Value::Null);
}

#[tokio::test]
async fn starting_an_attempt_for_a_missing_task_is_not_found() {
    let server = TestServer::start().await;
    let fx = server.project_with_repo("p", &[]).await;
    let resp = server
        .request(
            Method::POST,
            "/task-attempts",
            Some(json!({
                "task_id": "00000000-0000-0000-0000-000000000000",
                "executor_profile_id": { "executor": "CLAUDE_CODE", "variant": null },
                "repos": [{ "repo_id": fx.repo_id, "target_branch": "main" }],
            })),
        )
        .await;
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    let body: Value = resp.json().await.unwrap();
    assert_eq!(body["message"], "Not found.");
}
