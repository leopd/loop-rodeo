use reqwest::{Method, StatusCode};
use serde_json::{Value, json};

use crate::support::TestServer;

#[tokio::test]
async fn health_check_answers() {
    let server = TestServer::start().await;
    let data: String = server.get("/health").await;
    assert_eq!(data, "OK");
}

#[tokio::test]
async fn cross_origin_writes_are_refused() {
    let server = TestServer::start().await;
    let resp = server
        .http
        .post(server.url("/projects"))
        .header("Origin", "http://evil.example")
        .json(&json!({ "name": "x", "repositories": [] }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);

    let projects: Vec<Value> = server.get("/projects").await;
    assert!(projects.is_empty(), "the refused request created a project");

    // The browser's own origin is accepted.
    let resp = server
        .http
        .get(server.url("/projects"))
        .header("Origin", &server.base)
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
}

#[tokio::test]
async fn project_is_created_with_its_repository() {
    let server = TestServer::start().await;
    let fx = server
        .project_with_repo("alpha", &[("README", "hello\n")])
        .await;

    let project: Value = server.get(&format!("/projects/{}", fx.project_id)).await;
    assert_eq!(project["name"], "alpha");

    let repos: Vec<Value> = server
        .get(&format!("/projects/{}/repositories", fx.project_id))
        .await;
    assert_eq!(repos.len(), 1);
    assert_eq!(repos[0]["name"], "alpha");
    assert_eq!(
        repos[0]["path"].as_str().unwrap(),
        fx.repo_path.to_str().unwrap()
    );

    let all: Vec<Value> = server.get("/projects").await;
    assert_eq!(all.len(), 1);
}

#[tokio::test]
async fn project_creation_rejects_paths_that_are_not_repositories() {
    let server = TestServer::start().await;
    let plain_dir = server.root().join("not-a-repo");
    std::fs::create_dir_all(&plain_dir).unwrap();

    for (path, expected) in [
        (
            plain_dir.clone(),
            "The specified directory is not a git repository",
        ),
        (
            server.root().join("missing"),
            "The specified path does not exist",
        ),
    ] {
        let env = server
            .envelope(
                Method::POST,
                "/projects",
                Some(json!({
                    "name": "bad",
                    "repositories": [{ "display_name": "bad", "git_repo_path": path }],
                })),
            )
            .await;
        assert_eq!(env["success"], false, "{env}");
        assert_eq!(env["message"], expected);
    }

    let all: Vec<Value> = server.get("/projects").await;
    assert!(all.is_empty(), "a failed create left a project behind");
}

#[tokio::test]
async fn malformed_project_body_is_a_client_error() {
    let server = TestServer::start().await;
    let resp = server
        .request(Method::POST, "/projects", Some(json!({ "name": "x" })))
        .await;
    assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn project_can_be_renamed_reordered_and_deleted() {
    let server = TestServer::start().await;
    let a = server.project_with_repo("a", &[]).await;
    let b = server.project_with_repo("b", &[]).await;

    let renamed: Value = server
        .put(
            &format!("/projects/{}", a.project_id),
            json!({ "name": "a-renamed", "agent_prompt": null }),
        )
        .await;
    assert_eq!(renamed["name"], "a-renamed");

    let ordered: Vec<Value> = server
        .put(
            "/projects/order",
            json!({ "project_ids": [b.project_id, a.project_id] }),
        )
        .await;
    let names: Vec<&str> = ordered
        .iter()
        .map(|p| p["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["b", "a-renamed"]);

    let listed: Vec<Value> = server.get("/projects").await;
    let names: Vec<&str> = listed.iter().map(|p| p["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["b", "a-renamed"], "GET /projects ignores the order");

    let _: Value = server
        .call(Method::DELETE, &format!("/projects/{}", a.project_id), None)
        .await;
    let resp = server
        .request(Method::GET, &format!("/projects/{}", a.project_id), None)
        .await;
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    // The repository itself is left alone.
    assert!(a.repo_path.join(".git").exists());
}
