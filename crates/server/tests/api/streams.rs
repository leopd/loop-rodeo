use std::time::Duration;

use serde_json::{Value, json};

use crate::support::{PatchStream, TestServer};

fn update_body(title: &str) -> Value {
    json!({
        "title": title,
        "description": null,
        "status": null,
        "parent_workspace_id": null,
        "image_ids": null,
    })
}

#[tokio::test]
async fn task_stream_sends_snapshot_then_live_changes() {
    let server = TestServer::start().await;
    let fx = server.project_with_repo("p", &[]).await;
    let existing = server.create_task(&fx.project_id, "existing").await;
    let existing_id = existing["id"].as_str().unwrap().to_string();

    let mut stream = PatchStream::connect(
        &server,
        &format!("/tasks/stream/ws?project_id={}", fx.project_id),
    )
    .await;
    assert_eq!(stream.doc["tasks"][&existing_id]["title"], "existing");

    let created = server.create_task(&fx.project_id, "created live").await;
    let created_id = created["id"].as_str().unwrap().to_string();
    stream
        .until("the new task", |s| {
            s.doc["tasks"].get(&created_id).is_some()
        })
        .await;

    let _: Value = server
        .put(&format!("/tasks/{existing_id}"), update_body("renamed"))
        .await;
    stream
        .until("the rename", |s| {
            s.doc["tasks"][&existing_id]["title"] == "renamed"
        })
        .await;

    let resp = server
        .request(
            reqwest::Method::DELETE,
            &format!("/tasks/{created_id}"),
            None,
        )
        .await;
    assert!(resp.status().is_success());
    stream
        .until("the deletion", |s| {
            s.doc["tasks"].get(&created_id).is_none()
        })
        .await;

    stream.close().await;
}

/// The update hook reads each changed row back on its own task and publishes
/// it. If two of those tasks for the same row published out of order, the
/// client would be left showing an older value until it reloads. Each update
/// here commits before the next starts, so after the stream settles it must
/// show the last. A guard rather than a reproducer: it has not been seen to
/// fail.
#[tokio::test]
async fn rapid_updates_leave_the_stream_on_the_last_value() {
    let server = TestServer::start().await;
    let fx = server.project_with_repo("p", &[]).await;
    let task = server.create_task(&fx.project_id, "v0").await;
    let id = task["id"].as_str().unwrap().to_string();

    let mut stream = PatchStream::connect(
        &server,
        &format!("/tasks/stream/ws?project_id={}", fx.project_id),
    )
    .await;

    const UPDATES: usize = 40;
    for i in 1..=UPDATES {
        let _: Value = server
            .put(&format!("/tasks/{id}"), update_body(&format!("v{i}")))
            .await;
    }
    let last = format!("v{UPDATES}");
    stream
        .until("the last update", |s| s.doc["tasks"][&id]["title"] == last)
        .await;
    // Anything still in flight must not overwrite it with an older value.
    stream.settle(Duration::from_millis(500)).await;
    assert_eq!(stream.doc["tasks"][&id]["title"], last);

    stream.close().await;
}

#[tokio::test]
async fn project_stream_follows_creates_and_reorders() {
    let server = TestServer::start().await;
    let a = server.project_with_repo("a", &[]).await;

    let mut stream = PatchStream::connect(&server, "/projects/stream/ws").await;
    let projects = |s: &PatchStream| s.doc["projects"].as_object().cloned().unwrap_or_default();
    assert!(projects(&stream).contains_key(&a.project_id));

    let b = server.project_with_repo("b", &[]).await;
    stream
        .until("project b", |s| projects(s).contains_key(&b.project_id))
        .await;

    let _: Vec<Value> = server
        .put(
            "/projects/order",
            json!({ "project_ids": [b.project_id, a.project_id] }),
        )
        .await;
    stream
        .until("the new order", |s| {
            let p = projects(s);
            p[&b.project_id]["sort_order"].as_i64() < p[&a.project_id]["sort_order"].as_i64()
        })
        .await;

    stream.close().await;
}
