//! The `/task-attempts/{id}/…` routes around an attempt once its agent run is
//! over: branch management (target branch, rename, rebase, push), scripts,
//! the editor, diffs and deletion. `qa-mode` only, as every attempt starts the
//! (mock) agent.

use std::{path::Path, time::Duration};

use reqwest::{Method, StatusCode};
use serde_json::{Value, json};

use crate::{
    attempts::Attempt,
    support::{Fixture, TestServer, eventually},
};

const TIMEOUT: Duration = Duration::from_secs(30);

/// An attempt whose mock run has finished, so its worktree holds one commit.
async fn finished_attempt(server: &TestServer, title: &str) -> (Fixture, Attempt) {
    let fx = server.project_with_repo("app", &[("README", "x\n")]).await;
    let attempt = Attempt::start(server, &fx, title).await;
    attempt.wait_until_in_review(server, &fx).await;
    (fx, attempt)
}

fn attempt_path(attempt: &Attempt, rest: &str) -> String {
    format!("/task-attempts/{}{rest}", attempt.workspace_id)
}

/// Status code and `ApiResponse` envelope.
async fn send(
    server: &TestServer,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let resp = server.request(method, path, body).await;
    let status = resp.status();
    let text = resp.text().await.unwrap();
    let body = serde_json::from_str(&text).unwrap_or(Value::String(text));
    (status, body)
}

async fn branch_status(server: &TestServer, attempt: &Attempt) -> Value {
    let status: Vec<Value> = server.get(&attempt_path(attempt, "/branch-status")).await;
    assert_eq!(status.len(), 1, "{status:?}");
    status.into_iter().next().unwrap()
}

async fn set_repo_scripts(server: &TestServer, fx: &Fixture, scripts: Value) {
    let _: Value = server.put(&format!("/repos/{}", fx.repo_id), scripts).await;
}

fn write_executable(path: &Path, script: &str) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(path, script).unwrap();
    let mut perms = std::fs::metadata(path).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(path, perms).unwrap();
}

/// A bare repo as `origin` of the user's repo (and so of every worktree),
/// with `main` pushed and fetched.
fn add_origin(server: &TestServer, fx: &Fixture) -> std::path::PathBuf {
    let remote = server.root().join("remotes/app.git");
    std::fs::create_dir_all(&remote).unwrap();
    server.git(&remote, &["init", "-q", "--bare", "-b", "main"]);
    server.git(
        &fx.repo_path,
        &["remote", "add", "origin", remote.to_str().unwrap()],
    );
    server.git(&fx.repo_path, &["push", "-q", "origin", "main"]);
    server.git(&fx.repo_path, &["fetch", "-q", "origin"]);
    remote
}

#[tokio::test]
async fn attempt_details_are_listed_and_updated() {
    let server = TestServer::start().await;
    let (fx, attempt) = finished_attempt(&server, "Inspect me").await;

    let listed: Vec<Value> = server
        .get(&format!("/task-attempts?task_id={}", attempt.task_id))
        .await;
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0]["id"], attempt.workspace_id.as_str());
    let count: i64 = server.get("/task-attempts/count").await;
    assert_eq!(count, 1);

    let repos: Vec<Value> = server.get(&attempt_path(&attempt, "/repos")).await;
    assert_eq!(repos.len(), 1, "{repos:?}");
    assert_eq!(repos[0]["id"], fx.repo_id.as_str());
    assert_eq!(repos[0]["target_branch"], "main");

    let first: Option<String> = server.get(&attempt_path(&attempt, "/first-message")).await;
    assert!(first.unwrap().contains("Inspect me"));

    let updated: Value = server
        .put(
            &attempt_path(&attempt, ""),
            json!({ "name": "Renamed", "pinned": true, "archived": null }),
        )
        .await;
    assert_eq!(updated["name"], "Renamed");
    assert_eq!(updated["pinned"], true);
    assert_eq!(updated["archived"], false);
    let workspace = attempt.workspace(&server).await;
    assert_eq!(workspace["name"], "Renamed");

    let _: Value = server
        .call(Method::PUT, &attempt_path(&attempt, "/mark-seen"), None)
        .await;

    let processes: Value = server
        .get(&attempt_path(&attempt, "/background-processes"))
        .await;
    assert!(processes.is_object() || processes.is_array(), "{processes}");
    let _: Value = server
        .post(
            &attempt_path(&attempt, "/background-processes/stop"),
            json!({}),
        )
        .await;
}

#[tokio::test]
async fn unknown_attempts_and_bad_requests_are_rejected() {
    let server = TestServer::start().await;
    let (fx, attempt) = finished_attempt(&server, "Bad requests").await;

    let resp = server
        .request(
            Method::GET,
            &format!("/task-attempts/{}", uuid::Uuid::new_v4()),
            None,
        )
        .await;
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);

    let (status, body) = send(
        &server,
        Method::POST,
        "/task-attempts",
        Some(json!({
            "task_id": attempt.task_id,
            "executor_profile_id": { "executor": "CLAUDE_CODE", "variant": null },
            "repos": [],
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");

    // Claude Code has no setup helper (only Cursor and Codex do).
    let (status, body) = send(
        &server,
        Method::POST,
        &attempt_path(&attempt, "/run-agent-setup"),
        Some(json!({ "executor_profile_id": { "executor": "CLAUDE_CODE", "variant": null } })),
    )
    .await;
    assert!(!status.is_success(), "{body}");
    assert_eq!(body["success"], false, "{body}");

    // A repo that is not part of the attempt.
    let other = server.project_with_repo("other", &[]).await;
    for (route, body) in [
        ("/merge", json!({ "repo_id": other.repo_id })),
        ("/push", json!({ "repo_id": other.repo_id })),
        (
            "/rebase",
            json!({ "repo_id": other.repo_id, "old_base_branch": null, "new_base_branch": null }),
        ),
    ] {
        let (status, resp) = send(
            &server,
            Method::POST,
            &attempt_path(&attempt, route),
            Some(body),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{route}: {resp}");
    }
    let resp = server
        .envelope(
            Method::POST,
            &attempt_path(&attempt, "/diff"),
            Some(json!({ "repo_id": other.repo_id })),
        )
        .await;
    assert_eq!(resp["success"], false, "{resp}");
    assert!(
        resp["message"]
            .as_str()
            .unwrap()
            .contains("is not part of this workspace"),
        "{resp}"
    );
    let _ = fx;
}

#[tokio::test]
async fn diff_snapshot_lists_the_agents_changes() {
    let server = TestServer::start().await;
    let (fx, attempt) = finished_attempt(&server, "Diff me").await;

    let diffs: Vec<Value> = server
        .post(&attempt_path(&attempt, "/diff"), json!({}))
        .await;
    assert_eq!(diffs.len(), 1, "{diffs:?}");
    assert_eq!(diffs[0]["repo_id"], fx.repo_id.as_str());
    assert_eq!(diffs[0]["target_branch"], "main");
    assert!(diffs[0]["base_commit"].is_string());
    let files = diffs[0]["files"].as_array().unwrap();
    assert_eq!(files.len(), 1, "{files:?}");
    let created = files[0]["newPath"].as_str().unwrap().to_string();
    assert!(created.starts_with("qa_created_"), "{created}");
    assert!(files[0]["newContent"].is_string(), "{:?}", files[0]);

    let diffs: Vec<Value> = server
        .post(
            &attempt_path(&attempt, "/diff"),
            json!({ "repo_id": fx.repo_id, "stats_only": true }),
        )
        .await;
    let file = &diffs[0]["files"][0];
    assert!(file["newContent"].is_null(), "{file}");
    assert_eq!(file["contentOmitted"], true, "{file}");
    assert_eq!(file["additions"], 1, "{file}");

    let diffs: Vec<Value> = server
        .post(
            &attempt_path(&attempt, "/diff"),
            json!({ "paths": ["README"] }),
        )
        .await;
    assert_eq!(diffs[0]["files"], json!([]), "{diffs:?}");
}

#[tokio::test]
async fn target_branch_can_be_changed_and_the_attempt_rebased_onto_it() {
    let server = TestServer::start().await;
    let (fx, attempt) = finished_attempt(&server, "Retarget").await;

    // `dev` is one commit ahead of the `main` the attempt started from.
    server.git(&fx.repo_path, &["checkout", "-q", "-b", "dev"]);
    std::fs::write(fx.repo_path.join("DEV"), "dev\n").unwrap();
    server.git(&fx.repo_path, &["add", "DEV"]);
    server.git(&fx.repo_path, &["commit", "-qm", "dev work"]);
    server.git(&fx.repo_path, &["checkout", "-q", "main"]);

    let resp = server
        .envelope(
            Method::POST,
            &attempt_path(&attempt, "/change-target-branch"),
            Some(json!({ "repo_id": fx.repo_id, "new_target_branch": "nope" })),
        )
        .await;
    assert_eq!(resp["success"], false, "{resp}");
    assert!(
        resp["message"].as_str().unwrap().contains("does not exist"),
        "{resp}"
    );
    assert_eq!(
        branch_status(&server, &attempt).await["target_branch_name"],
        "main"
    );

    let changed: Value = server
        .post(
            &attempt_path(&attempt, "/change-target-branch"),
            json!({ "repo_id": fx.repo_id, "new_target_branch": "dev" }),
        )
        .await;
    assert_eq!(changed["new_target_branch"], "dev");
    assert_eq!(changed["status"], json!([1, 1]), "(ahead, behind)");
    let status = branch_status(&server, &attempt).await;
    assert_eq!(status["target_branch_name"], "dev");
    assert_eq!(status["commits_behind"], 1);

    let resp = server
        .envelope(
            Method::POST,
            &attempt_path(&attempt, "/rebase"),
            Some(json!({ "repo_id": fx.repo_id, "old_base_branch": null, "new_base_branch": "nope" })),
        )
        .await;
    assert_eq!(resp["success"], false, "{resp}");
    assert!(
        resp["message"].as_str().unwrap().contains("does not exist"),
        "{resp}"
    );

    let _: Value = server
        .post(
            &attempt_path(&attempt, "/rebase"),
            json!({ "repo_id": fx.repo_id, "old_base_branch": "main", "new_base_branch": "dev" }),
        )
        .await;
    let status = branch_status(&server, &attempt).await;
    assert_eq!(status["commits_behind"], 0, "{status}");
    assert_eq!(status["commits_ahead"], 1, "{status}");
    assert_eq!(status["is_rebase_in_progress"], false);
    let checkout = attempt.checkout(&server, &fx).await;
    assert!(checkout.join("DEV").exists());
}

#[tokio::test]
async fn a_resolved_rebase_conflict_can_be_continued() {
    let server = TestServer::start().await;
    let fx = server
        .project_with_repo("app", &[("data.csv", "a,b\n1,2\n")])
        .await;
    let attempt = Attempt::start(&server, &fx, "Conflict").await;
    attempt.wait_until_in_review(&server, &fx).await;

    let (status, body) = send(
        &server,
        Method::POST,
        &attempt_path(&attempt, "/rebase/continue"),
        Some(json!({ "repo_id": fx.repo_id })),
    )
    .await;
    assert!(
        !status.is_success(),
        "continued a rebase that wasn't there: {body}"
    );

    let checkout = attempt.checkout(&server, &fx).await;
    std::fs::write(checkout.join("data.csv"), "a,b\n1,attempt\n").unwrap();
    server.git(&checkout, &["commit", "-qam", "attempt edit"]);
    std::fs::write(fx.repo_path.join("data.csv"), "a,b\n1,main\n").unwrap();
    server.git(&fx.repo_path, &["commit", "-qam", "main edit"]);

    let resp = server
        .envelope(
            Method::POST,
            &attempt_path(&attempt, "/rebase"),
            Some(
                json!({ "repo_id": fx.repo_id, "old_base_branch": null, "new_base_branch": null }),
            ),
        )
        .await;
    assert_eq!(resp["success"], false, "{resp}");
    assert_eq!(resp["error_data"]["type"], "merge_conflicts", "{resp}");
    assert_eq!(resp["error_data"]["op"], "rebase", "{resp}");
    assert_eq!(resp["error_data"]["target_branch"], "main", "{resp}");
    assert_eq!(resp["error_data"]["conflicted_files"], json!(["data.csv"]));
    assert_eq!(
        branch_status(&server, &attempt).await["conflict_op"],
        "rebase"
    );

    // A second rebase while the first is stopped on the conflict.
    let resp = server
        .envelope(
            Method::POST,
            &attempt_path(&attempt, "/rebase"),
            Some(
                json!({ "repo_id": fx.repo_id, "old_base_branch": null, "new_base_branch": null }),
            ),
        )
        .await;
    assert_eq!(resp["success"], false, "{resp}");
    assert_eq!(resp["error_data"]["type"], "rebase_in_progress", "{resp}");

    std::fs::write(checkout.join("data.csv"), "a,b\n1,both\n").unwrap();
    server.git(&checkout, &["add", "data.csv"]);
    let _: Value = server
        .post(
            &attempt_path(&attempt, "/rebase/continue"),
            json!({ "repo_id": fx.repo_id }),
        )
        .await;

    let status = branch_status(&server, &attempt).await;
    assert_eq!(status["is_rebase_in_progress"], false, "{status}");
    assert_eq!(status["commits_behind"], 0, "{status}");
    assert_eq!(
        std::fs::read_to_string(checkout.join("data.csv")).unwrap(),
        "a,b\n1,both\n"
    );
}

#[tokio::test]
async fn branch_rename_validates_the_name_and_renames_the_worktree_branch() {
    let server = TestServer::start().await;
    let (fx, attempt) = finished_attempt(&server, "Rename").await;
    let old = attempt.workspace(&server).await["branch"]
        .as_str()
        .unwrap()
        .to_string();
    server.git(&fx.repo_path, &["branch", "taken"]);

    for (name, error) in [
        ("   ", "empty_branch_name"),
        ("bad..name", "invalid_branch_name_format"),
        ("taken", "branch_already_exists"),
    ] {
        let resp = server
            .envelope(
                Method::POST,
                &attempt_path(&attempt, "/rename-branch"),
                Some(json!({ "new_branch_name": name })),
            )
            .await;
        assert_eq!(resp["success"], false, "{name}: {resp}");
        assert_eq!(resp["error_data"]["type"], error, "{name}: {resp}");
    }

    // Renaming to the current name is a no-op success.
    let same: Value = server
        .post(
            &attempt_path(&attempt, "/rename-branch"),
            json!({ "new_branch_name": old }),
        )
        .await;
    assert_eq!(same["branch"], old.as_str());

    // A child attempt targeting the old branch follows the rename.
    let child = server
        .post::<Value>(
            "/tasks",
            json!({
                "project_id": fx.project_id,
                "title": "Child",
                "description": null,
                "status": null,
                "parent_workspace_id": attempt.workspace_id,
                "image_ids": null,
            }),
        )
        .await;
    let child_ws: Value = server
        .post(
            "/task-attempts",
            json!({
                "task_id": child["id"],
                "executor_profile_id": { "executor": "CLAUDE_CODE", "variant": null },
                "repos": [{ "repo_id": fx.repo_id, "target_branch": old }],
            }),
        )
        .await;

    let renamed: Value = server
        .post(
            &attempt_path(&attempt, "/rename-branch"),
            json!({ "new_branch_name": " feature/renamed " }),
        )
        .await;
    assert_eq!(renamed["branch"], "feature/renamed");
    assert_eq!(
        attempt.workspace(&server).await["branch"],
        "feature/renamed"
    );
    let checkout = attempt.checkout(&server, &fx).await;
    assert_eq!(
        server
            .git(&checkout, &["rev-parse", "--abbrev-ref", "HEAD"])
            .trim(),
        "feature/renamed"
    );
    let branches = server.git(&fx.repo_path, &["branch", "--list", &old]);
    assert_eq!(branches.trim(), "", "old branch still there");

    let child_repos: Vec<Value> = server
        .get(&format!(
            "/task-attempts/{}/repos",
            child_ws["id"].as_str().unwrap()
        ))
        .await;
    assert_eq!(child_repos[0]["target_branch"], "feature/renamed");

    let children: Value = server.get(&attempt_path(&attempt, "/children")).await;
    let ids: Vec<&Value> = children["children"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| &t["id"])
        .collect();
    assert_eq!(ids, [&child["id"]], "{children}");
}

#[tokio::test]
async fn push_needs_a_remote_and_a_force_push_after_history_changes() {
    let server = TestServer::start().await;
    let (fx, attempt) = finished_attempt(&server, "Push").await;
    let push = attempt_path(&attempt, "/push");
    let body = json!({ "repo_id": fx.repo_id });

    let (status, resp) = send(&server, Method::POST, &push, Some(body.clone())).await;
    assert!(!status.is_success(), "pushed without a remote: {resp}");

    let remote = add_origin(&server, &fx);
    let branch = attempt.workspace(&server).await["branch"]
        .as_str()
        .unwrap()
        .to_string();
    let checkout = attempt.checkout(&server, &fx).await;

    let _: Value = server.post(&push, body.clone()).await;
    assert_eq!(
        server.git(&remote, &["rev-parse", &branch]),
        server.git(&checkout, &["rev-parse", "HEAD"])
    );

    // Rewritten history: a plain push is refused and says so.
    server.git(&checkout, &["commit", "-q", "--amend", "-m", "reworded"]);
    let resp = server
        .envelope(Method::POST, &push, Some(body.clone()))
        .await;
    assert_eq!(resp["success"], false, "{resp}");
    assert_eq!(resp["error_data"]["type"], "force_push_required", "{resp}");

    let _: Value = server
        .post(&attempt_path(&attempt, "/push/force"), body.clone())
        .await;
    assert_eq!(
        server.git(&remote, &["rev-parse", &branch]),
        server.git(&checkout, &["rev-parse", "HEAD"])
    );

    // Uncommitted changes are never pushed.
    std::fs::write(checkout.join("README"), "dirty\n").unwrap();
    let (status, resp) = send(&server, Method::POST, &push, Some(body)).await;
    assert_eq!(status, StatusCode::CONFLICT, "{resp}");
}

#[tokio::test]
async fn a_remote_target_branch_cannot_be_merged_into_directly() {
    let server = TestServer::start().await;
    let (fx, attempt) = finished_attempt(&server, "Remote target").await;
    add_origin(&server, &fx);

    let _: Value = server
        .post(
            &attempt_path(&attempt, "/change-target-branch"),
            json!({ "repo_id": fx.repo_id, "new_target_branch": "origin/main" }),
        )
        .await;
    let status = branch_status(&server, &attempt).await;
    assert_eq!(status["is_target_remote"], true, "{status}");
    assert_eq!(status["target_branch_name"], "origin/main");
    assert_eq!(status["commits_ahead"], 1, "{status}");
    assert_eq!(status["commits_behind"], 0, "{status}");

    let (code, resp) = send(
        &server,
        Method::POST,
        &attempt_path(&attempt, "/merge"),
        Some(json!({ "repo_id": fx.repo_id })),
    )
    .await;
    assert_eq!(code, StatusCode::BAD_REQUEST, "{resp}");
    assert!(
        resp["message"].as_str().unwrap().contains("remote branch"),
        "{resp}"
    );
    assert_ne!(attempt.task(&server).await["status"], "done");
}

#[tokio::test]
async fn merging_archives_an_unpinned_attempt_and_runs_its_archive_script() {
    let server = TestServer::start().await;
    let (fx, attempt) = finished_attempt(&server, "Merge and archive").await;
    set_repo_scripts(
        &server,
        &fx,
        json!({ "archive_script": "echo archived > ../archived.marker" }),
    )
    .await;
    let checkout = attempt.checkout(&server, &fx).await;

    let _: Value = server
        .post(
            &attempt_path(&attempt, "/merge"),
            json!({ "repo_id": fx.repo_id }),
        )
        .await;
    let workspace = attempt.workspace(&server).await;
    assert_eq!(workspace["archived"], true, "{workspace}");

    let marker = checkout.parent().unwrap().join("archived.marker");
    eventually("the archive script to run", TIMEOUT, || async {
        marker.exists().then_some(())
    })
    .await;
}

#[tokio::test]
async fn scripts_report_when_none_is_configured_and_run_when_one_is() {
    let server = TestServer::start().await;
    let (fx, attempt) = finished_attempt(&server, "Scripts").await;

    for route in [
        "/run-setup-script",
        "/run-cleanup-script",
        "/run-archive-script",
    ] {
        let resp = server
            .envelope(Method::POST, &attempt_path(&attempt, route), None)
            .await;
        assert_eq!(resp["success"], false, "{route}: {resp}");
        assert_eq!(
            resp["error_data"]["type"], "no_script_configured",
            "{route}: {resp}"
        );
    }
    let resp = server
        .envelope(
            Method::POST,
            &attempt_path(&attempt, "/start-dev-server"),
            None,
        )
        .await;
    assert_eq!(resp["success"], false, "{resp}");

    set_repo_scripts(
        &server,
        &fx,
        json!({
            "setup_script": "echo setup > setup.out",
            "cleanup_script": "echo cleanup > cleanup.out",
            "archive_script": "echo archive > archive.out",
        }),
    )
    .await;
    let checkout = attempt.checkout(&server, &fx).await;

    for (route, reason, file) in [
        ("/run-setup-script", "setupscript", "setup.out"),
        ("/run-cleanup-script", "cleanupscript", "cleanup.out"),
        ("/run-archive-script", "archivescript", "archive.out"),
    ] {
        let process: Value = server
            .call(Method::POST, &attempt_path(&attempt, route), None)
            .await;
        assert_eq!(process["run_reason"], reason, "{process}");
        let id = process["id"].as_str().unwrap().to_string();
        eventually(&format!("{route} to finish"), TIMEOUT, || async {
            let p: Value = server.get(&format!("/execution-processes/{id}")).await;
            (p["status"] != "running").then_some(())
        })
        .await;
        assert!(checkout.join(file).exists(), "{route} did not run");
    }
}

#[tokio::test]
async fn dev_server_runs_and_a_second_start_replaces_the_first() {
    let server = TestServer::start().await;
    let (fx, attempt) = finished_attempt(&server, "Dev server").await;
    set_repo_scripts(
        &server,
        &fx,
        json!({ "dev_server_script": "echo up > dev.out; sleep 60" }),
    )
    .await;

    let first: Vec<Value> = server
        .call(
            Method::POST,
            &attempt_path(&attempt, "/start-dev-server"),
            None,
        )
        .await;
    assert_eq!(first.len(), 1);
    assert_eq!(first[0]["run_reason"], "devserver");
    let first_id = first[0]["id"].as_str().unwrap().to_string();
    let checkout = attempt.checkout(&server, &fx).await;
    eventually("the dev server to start", TIMEOUT, || async {
        checkout.join("dev.out").exists().then_some(())
    })
    .await;

    let second: Vec<Value> = server
        .call(
            Method::POST,
            &attempt_path(&attempt, "/start-dev-server"),
            None,
        )
        .await;
    let p: Value = server
        .get(&format!("/execution-processes/{first_id}"))
        .await;
    assert_eq!(p["status"], "killed", "{p}");
    let second_id = second[0]["id"].as_str().unwrap().to_string();
    let p: Value = server
        .get(&format!("/execution-processes/{second_id}"))
        .await;
    assert_eq!(p["status"], "running", "{p}");

    // A running dev server doesn't block deleting the attempt; it is stopped.
    let (status, resp) = send(&server, Method::DELETE, &attempt_path(&attempt, ""), None).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{resp}");
}

#[tokio::test]
async fn a_running_agent_blocks_scripts_and_deletion() {
    let server = TestServer::start_with(&[("LR_QA_MOCK_LINE_DELAY_SECS", "1")]).await;
    let fx = server.project_with_repo("app", &[("README", "x\n")]).await;
    let attempt = Attempt::start(&server, &fx, "Busy").await;

    eventually("the agent to be running", TIMEOUT, || async {
        let tasks: Vec<Value> = server
            .get(&format!("/tasks?project_id={}", fx.project_id))
            .await;
        let task = tasks.iter().find(|t| t["id"] == attempt.task_id.as_str())?;
        (task["has_in_progress_attempt"] == true).then_some(())
    })
    .await;

    for route in [
        "/run-setup-script",
        "/run-cleanup-script",
        "/run-archive-script",
    ] {
        let resp = server
            .envelope(Method::POST, &attempt_path(&attempt, route), None)
            .await;
        assert_eq!(
            resp["error_data"]["type"], "process_already_running",
            "{route}: {resp}"
        );
    }
    let (status, resp) = send(&server, Method::DELETE, &attempt_path(&attempt, ""), None).await;
    assert_eq!(status, StatusCode::CONFLICT, "{resp}");

    let _: Value = server
        .post(&attempt_path(&attempt, "/stop"), json!({}))
        .await;
}

#[tokio::test]
async fn deleting_an_attempt_keeps_its_task_and_frees_its_children() {
    let server = TestServer::start().await;
    let (fx, attempt) = finished_attempt(&server, "Delete me").await;
    let checkout = attempt.checkout(&server, &fx).await;
    let child = server
        .post::<Value>(
            "/tasks",
            json!({
                "project_id": fx.project_id,
                "title": "Child",
                "description": null,
                "status": null,
                "parent_workspace_id": attempt.workspace_id,
                "image_ids": null,
            }),
        )
        .await;

    let (status, resp) = send(&server, Method::DELETE, &attempt_path(&attempt, ""), None).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{resp}");

    let resp = server
        .request(Method::GET, &attempt_path(&attempt, ""), None)
        .await;
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    eventually("the worktree to be removed", TIMEOUT, || async {
        (!checkout.exists()).then_some(())
    })
    .await;

    let task = attempt.task(&server).await;
    assert_eq!(task["id"], attempt.task_id.as_str());
    let child: Value = server
        .get(&format!("/tasks/{}", child["id"].as_str().unwrap()))
        .await;
    assert!(child["parent_workspace_id"].is_null(), "{child}");
    assert!(fx.repo_path.join("README").exists());
}

#[tokio::test]
async fn open_editor_uses_the_configured_editor() {
    let server = TestServer::start().await;
    let (fx, attempt) = finished_attempt(&server, "Editor").await;
    let checkout = attempt.checkout(&server, &fx).await;
    let open = attempt_path(&attempt, "/open-editor");

    let set_editor = |editor: Value| {
        let server = &server;
        async move {
            let info: Value = server.get("/info").await;
            let mut config = info["config"].clone();
            config["editor"] = editor;
            let _: Value = server.put("/config", config).await;
        }
    };

    // A custom command is run with the repo's checkout (one repo, no file).
    let log = server.root().join("editor.log");
    let editor = server.root().join("fake-editor");
    write_executable(
        &editor,
        &format!("#!/bin/sh\necho \"$@\" >> {}\n", log.display()),
    );
    set_editor(json!({
        "editor_type": "CUSTOM",
        "custom_command": editor,
        "remote_ssh_host": null,
        "remote_ssh_user": null,
    }))
    .await;
    let resp: Value = server
        .post(&open, json!({ "editor_type": null, "file_path": null }))
        .await;
    assert!(resp["url"].is_null(), "{resp}");
    let _: Value = server
        .post(
            &open,
            json!({ "editor_type": null, "file_path": "app/README" }),
        )
        .await;
    let workspace_root = checkout.parent().unwrap();
    eventually("the editor to be launched twice", TIMEOUT, || async {
        let log = std::fs::read_to_string(&log).ok()?;
        (log.lines().count() == 2).then_some(())
    })
    .await;
    let lines: Vec<String> = std::fs::read_to_string(&log)
        .unwrap()
        .lines()
        .map(str::to_string)
        .collect();
    assert_eq!(lines[0], checkout.to_str().unwrap());
    assert_eq!(
        lines[1],
        workspace_root.join("app/README").to_str().unwrap()
    );

    // A command that isn't installed.
    set_editor(json!({
        "editor_type": "CUSTOM",
        "custom_command": "lr-no-such-editor",
        "remote_ssh_host": null,
        "remote_ssh_user": null,
    }))
    .await;
    let (status, resp) = send(
        &server,
        Method::POST,
        &open,
        Some(json!({ "editor_type": null, "file_path": null })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{resp}");
    assert!(
        resp["message"]
            .as_str()
            .unwrap()
            .contains("lr-no-such-editor"),
        "{resp}"
    );

    // Remote SSH: nothing is launched, the UI gets a URL to open.
    set_editor(json!({
        "editor_type": "VS_CODE",
        "custom_command": null,
        "remote_ssh_host": "devbox",
        "remote_ssh_user": "me",
    }))
    .await;
    let resp: Value = server
        .post(&open, json!({ "editor_type": null, "file_path": null }))
        .await;
    assert_eq!(
        resp["url"],
        format!(
            "vscode://vscode-remote/ssh-remote+me@devbox{}",
            checkout.display()
        )
    );
    // The request can override the editor type.
    let resp: Value = server
        .post(&open, json!({ "editor_type": "ZED", "file_path": null }))
        .await;
    assert_eq!(
        resp["url"],
        format!("zed://ssh/me@devbox{}", checkout.display())
    );
}

#[tokio::test]
async fn diff_and_workspace_streams_carry_the_attempt() {
    use crate::support::PatchStream;

    let server = TestServer::start().await;
    let (fx, attempt) = finished_attempt(&server, "Streams").await;

    let mut diff = PatchStream::open(&server, &attempt_path(&attempt, "/diff/ws")).await;
    diff.until("the agent's file in the diff", |s| {
        s.doc["entries"]
            .as_object()
            .is_some_and(|entries| entries.keys().any(|k| k.starts_with("app/qa_created_")))
    })
    .await;
    // A change made now shows up live.
    let checkout = attempt.checkout(&server, &fx).await;
    std::fs::write(checkout.join("LIVE"), "live\n").unwrap();
    diff.until("the new file in the diff", |s| {
        s.doc["entries"].get("app/LIVE").is_some()
    })
    .await;
    diff.close().await;

    let mut stats =
        PatchStream::open(&server, &attempt_path(&attempt, "/diff/ws?stats_only=true")).await;
    stats
        .until("stats for the new file", |s| {
            s.doc["entries"].get("app/LIVE").is_some()
        })
        .await;
    assert_eq!(
        stats.doc["entries"]["app/LIVE"]["content"]["contentOmitted"], true,
        "{}",
        stats.doc
    );
    stats.close().await;

    let mut workspaces =
        PatchStream::open(&server, "/task-attempts/stream/ws?archived=false").await;
    workspaces
        .until("the attempt in the workspace list", |s| {
            s.doc["workspaces"].get(&attempt.workspace_id).is_some()
        })
        .await;
    workspaces.close().await;
}

#[tokio::test]
async fn archiving_runs_the_archive_script_once() {
    let server = TestServer::start().await;
    let (fx, attempt) = finished_attempt(&server, "Archive").await;
    set_repo_scripts(
        &server,
        &fx,
        json!({ "archive_script": "echo run >> ../archive.log" }),
    )
    .await;
    let log = attempt
        .checkout(&server, &fx)
        .await
        .parent()
        .unwrap()
        .join("archive.log");

    let updated: Value = server
        .put(&attempt_path(&attempt, ""), json!({ "archived": true }))
        .await;
    assert_eq!(updated["archived"], true);
    eventually("the archive script to run", TIMEOUT, || async {
        log.exists().then_some(())
    })
    .await;

    // Already archived: no second run.
    let _: Value = server
        .put(&attempt_path(&attempt, ""), json!({ "archived": true }))
        .await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(std::fs::read_to_string(&log).unwrap(), "run\n");
}

#[tokio::test]
async fn merging_stops_the_attempts_dev_server() {
    let server = TestServer::start().await;
    let (fx, attempt) = finished_attempt(&server, "Merge with dev server").await;
    set_repo_scripts(&server, &fx, json!({ "dev_server_script": "sleep 60" })).await;
    let started: Vec<Value> = server
        .call(
            Method::POST,
            &attempt_path(&attempt, "/start-dev-server"),
            None,
        )
        .await;
    let id = started[0]["id"].as_str().unwrap().to_string();

    let _: Value = server
        .post(
            &attempt_path(&attempt, "/merge"),
            json!({ "repo_id": fx.repo_id }),
        )
        .await;
    let p: Value = server.get(&format!("/execution-processes/{id}")).await;
    assert_eq!(p["status"], "killed", "{p}");
}

#[tokio::test]
async fn attempt_repos_are_listed_in_project_order() {
    let server = TestServer::start().await;
    let fx = server.project_with_repo("web", &[("README", "x\n")]).await;
    let repos_path = format!("/projects/{}/repositories", fx.project_id);
    let api: Value = server
        .post(
            &repos_path,
            json!({
                "display_name": "api",
                "git_repo_path": server.git_repo("api", &[("README", "x\n")]),
            }),
        )
        .await;
    let task = server.create_task(&fx.project_id, "Two repos").await;
    let workspace: Value = server
        .post(
            "/task-attempts",
            json!({
                "task_id": task["id"],
                "executor_profile_id": { "executor": "CLAUDE_CODE", "variant": null },
                "repos": [
                    { "repo_id": api["id"], "target_branch": "main" },
                    { "repo_id": fx.repo_id, "target_branch": "main" },
                ],
            }),
        )
        .await;
    let attempt_repos = || async {
        let repos: Vec<Value> = server
            .get(&format!(
                "/task-attempts/{}/repos",
                workspace["id"].as_str().unwrap()
            ))
            .await;
        repos
            .iter()
            .map(|r| r["display_name"].as_str().unwrap().to_string())
            .collect::<Vec<_>>()
    };

    // Project order (web was added first), not name or request order.
    assert_eq!(attempt_repos().await, ["web", "api"]);

    let _: Vec<Value> = server
        .put(
            &format!("{repos_path}/order"),
            json!({ "repo_ids": [api["id"], fx.repo_id] }),
        )
        .await;
    assert_eq!(attempt_repos().await, ["api", "web"]);
}
