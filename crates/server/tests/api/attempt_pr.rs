//! Pull requests: `/task-attempts/{id}/pr…` and `/task-attempts/from-pr`.
//!
//! Nothing here talks to GitHub. The "GitHub" remote is a bare repo on disk
//! whose path contains `github.com` (which is all provider detection looks
//! at), and the server's `PATH` starts with a fake `gh` that answers from
//! files in a directory the test controls (see [`FakeGh`]), a fake
//! `xdg-open` so a created PR isn't opened in a real browser, and a fake
//! `brew` for the gh setup helper.

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use reqwest::{Method, StatusCode};
use serde_json::{Value, json};
use tempfile::TempDir;

use crate::{
    attempts::Attempt,
    support::{Fixture, TestServer, eventually},
};

const TIMEOUT: Duration = Duration::from_secs(30);

const FAKE_GH: &str = r#"#!/bin/sh
# Fake GitHub CLI for the API tests. Logs its arguments, then answers from
# $GH_FAKE_DIR/<key>.out (stdout) and <key>.code (exit code, default 0), and
# runs <key>.sh if present. <key> is the subcommand, e.g. repo_view, pr_create.
echo "$*" >> "$GH_FAKE_DIR/calls.log"
case "$1" in
  api) key=api ;;
  *) key="$1_$2" ;;
esac
case "$*" in
  *"--json comments"*) key=pr_comments ;;
esac
if [ -f "$GH_FAKE_DIR/$key.sh" ]; then . "$GH_FAKE_DIR/$key.sh"; fi
if [ -f "$GH_FAKE_DIR/$key.out" ]; then cat "$GH_FAKE_DIR/$key.out"; fi
if [ -f "$GH_FAKE_DIR/$key.code" ]; then exit "$(cat "$GH_FAKE_DIR/$key.code")"; fi
exit 0
"#;

const FAKE_XDG_OPEN: &str = r#"#!/bin/sh
echo "$*" >> "$GH_FAKE_DIR/opened.log"
"#;

/// The fake `gh`'s control directory, and its bin directory for `PATH`.
struct FakeGh {
    dir: TempDir,
}

impl FakeGh {
    fn new() -> Self {
        let dir = tempfile::Builder::new()
            .prefix("lr-fake-gh-")
            .tempdir_in(if Path::new("/var/tmp").is_dir() {
                PathBuf::from("/var/tmp")
            } else {
                std::env::temp_dir()
            })
            .unwrap();
        std::fs::create_dir_all(dir.path().join("bin")).unwrap();
        write_executable(&dir.path().join("bin/gh"), FAKE_GH);
        write_executable(&dir.path().join("bin/xdg-open"), FAKE_XDG_OPEN);
        // The gh setup helper insists on Homebrew being there.
        write_executable(&dir.path().join("bin/brew"), "#!/bin/sh\nexit 1\n");
        let gh = Self { dir };
        gh.answer(
            "repo_view",
            r#"{"owner":{"login":"acme"},"name":"app","url":"https://github.com/acme/app"}"#,
        );
        gh
    }

    async fn start_server(&self) -> TestServer {
        let path = format!(
            "{}:{}",
            self.dir.path().join("bin").display(),
            std::env::var("PATH").unwrap_or_default()
        );
        TestServer::start_with(&[
            ("PATH", path.as_str()),
            ("GH_FAKE_DIR", self.dir.path().to_str().unwrap()),
        ])
        .await
    }

    fn answer(&self, key: &str, stdout: &str) {
        std::fs::write(self.dir.path().join(format!("{key}.out")), stdout).unwrap();
    }

    fn exit_code(&self, key: &str, code: i32) {
        std::fs::write(
            self.dir.path().join(format!("{key}.code")),
            code.to_string(),
        )
        .unwrap();
    }

    fn script(&self, key: &str, sh: &str) {
        std::fs::write(self.dir.path().join(format!("{key}.sh")), sh).unwrap();
    }

    fn calls(&self) -> Vec<String> {
        std::fs::read_to_string(self.dir.path().join("calls.log"))
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }

    fn opened(&self) -> String {
        std::fs::read_to_string(self.dir.path().join("opened.log")).unwrap_or_default()
    }
}

fn write_executable(path: &Path, script: &str) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(path, script).unwrap();
    let mut perms = std::fs::metadata(path).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(path, perms).unwrap();
}

/// A bare repo as `origin`, at a path that does or doesn't look like GitHub,
/// with `main` pushed and fetched.
fn add_origin(server: &TestServer, fx: &Fixture, github: bool) -> PathBuf {
    let remote = if github {
        server.root().join("remotes/github.com/acme/app.git")
    } else {
        server.root().join("remotes/example.org/app.git")
    };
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

async fn finished_attempt(server: &TestServer, title: &str) -> (Fixture, Attempt) {
    let fx = server.project_with_repo("app", &[("README", "x\n")]).await;
    let attempt = Attempt::start(server, &fx, title).await;
    attempt.wait_until_in_review(server, &fx).await;
    (fx, attempt)
}

fn path(attempt: &Attempt, rest: &str) -> String {
    format!("/task-attempts/{}{rest}", attempt.workspace_id)
}

fn create_pr_body(fx: &Fixture, target: Option<&str>) -> Value {
    json!({
        "title": "Add the feature",
        "body": "It does things.",
        "target_branch": target,
        "draft": true,
        "repo_id": fx.repo_id,
        "auto_generate_description": false,
    })
}

#[tokio::test]
async fn pr_creation_needs_a_remote_on_a_supported_host_with_the_target_branch() {
    let gh = FakeGh::new();
    let server = gh.start_server().await;
    let (fx, attempt) = finished_attempt(&server, "No PR yet").await;

    // No remote at all.
    let resp = server
        .request(
            Method::POST,
            &path(&attempt, "/pr"),
            Some(create_pr_body(&fx, None)),
        )
        .await;
    assert!(!resp.status().is_success(), "{}", resp.status());

    let resp = server
        .envelope(
            Method::GET,
            &path(&attempt, &format!("/pr/comments?repo_id={}", fx.repo_id)),
            None,
        )
        .await;
    assert_eq!(resp["error_data"]["type"], "no_pr_attached", "{resp}");

    // A remote, but not on GitHub or Azure DevOps.
    let remote = add_origin(&server, &fx, false);
    let resp = server
        .envelope(
            Method::POST,
            &path(&attempt, "/pr"),
            Some(create_pr_body(&fx, Some("nope"))),
        )
        .await;
    assert_eq!(
        resp["error_data"]["type"], "target_branch_not_found",
        "{resp}"
    );
    assert_eq!(resp["error_data"]["branch"], "nope", "{resp}");

    let resp = server
        .envelope(
            Method::POST,
            &path(&attempt, "/pr"),
            Some(create_pr_body(&fx, None)),
        )
        .await;
    assert_eq!(resp["error_data"]["type"], "unsupported_provider", "{resp}");
    // The branch is pushed before the host is looked at.
    let branch = attempt.workspace(&server).await["branch"]
        .as_str()
        .unwrap()
        .to_string();
    server.git(&remote, &["rev-parse", "--verify", &branch]);

    let resp = server
        .envelope(
            Method::POST,
            &path(&attempt, "/pr/attach"),
            Some(json!({ "repo_id": fx.repo_id })),
        )
        .await;
    assert_eq!(resp["error_data"]["type"], "unsupported_provider", "{resp}");

    assert_eq!(gh.calls(), Vec::<String>::new(), "gh was run");
}

#[tokio::test]
async fn a_created_pr_is_recorded_and_blocks_direct_merge_and_rename() {
    let gh = FakeGh::new();
    let server = gh.start_server().await;
    let (fx, attempt) = finished_attempt(&server, "Open a PR").await;
    let remote = add_origin(&server, &fx, true);
    let url = "https://github.com/acme/app/pull/7";
    gh.answer("pr_create", &format!("Creating pull request\n{url}\n"));

    let created: String = server
        .post(
            &path(&attempt, "/pr"),
            create_pr_body(&fx, Some("origin/main")),
        )
        .await;
    assert_eq!(created, url);

    let branch = attempt.workspace(&server).await["branch"]
        .as_str()
        .unwrap()
        .to_string();
    let checkout = attempt.checkout(&server, &fx).await;
    assert_eq!(
        server.git(&remote, &["rev-parse", &branch]),
        server.git(&checkout, &["rev-parse", "HEAD"])
    );
    let calls = gh.calls();
    let create = calls
        .iter()
        .find(|c| c.starts_with("pr create"))
        .unwrap_or_else(|| panic!("no pr create in {calls:?}"));
    assert!(
        create.starts_with(&format!(
            "pr create --repo github.com/acme/app --head {branch} --base main --title Add the feature --body-file "
        )),
        "{create}"
    );
    assert!(create.ends_with(" --draft"), "{create}");
    eventually("the PR to be opened in the browser", TIMEOUT, || async {
        gh.opened().contains(url).then_some(())
    })
    .await;

    let status: Vec<Value> = server.get(&path(&attempt, "/branch-status")).await;
    let merges = status[0]["merges"].as_array().unwrap();
    assert_eq!(merges.len(), 1, "{merges:?}");
    assert_eq!(merges[0]["type"], "pr");
    assert_eq!(merges[0]["pr_info"]["number"], 7);
    assert_eq!(merges[0]["pr_info"]["status"], "open");
    assert_eq!(merges[0]["target_branch_name"], "main");
    assert_eq!(status[0]["remote_commits_ahead"], 0, "{status:?}");

    let resp = server
        .request(
            Method::POST,
            &path(&attempt, "/merge"),
            Some(json!({ "repo_id": fx.repo_id })),
        )
        .await;
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    let body: Value = resp.json().await.unwrap();
    assert!(
        body["message"]
            .as_str()
            .unwrap()
            .contains("pull request is open"),
        "{body}"
    );

    let resp = server
        .envelope(
            Method::POST,
            &path(&attempt, "/rename-branch"),
            Some(json!({ "new_branch_name": "something-else" })),
        )
        .await;
    assert_eq!(resp["error_data"]["type"], "open_pull_request", "{resp}");

    // Attaching again just reports the recorded PR, without asking GitHub.
    let calls_before = gh.calls().len();
    let attached: Value = server
        .post(
            &path(&attempt, "/pr/attach"),
            json!({ "repo_id": fx.repo_id }),
        )
        .await;
    assert_eq!(attached["pr_attached"], true);
    assert_eq!(attached["pr_number"], 7);
    assert_eq!(attached["pr_url"], url);
    assert_eq!(gh.calls().len(), calls_before);

    gh.answer(
        "pr_comments",
        r#"{"comments":[{"id":"c1","author":{"login":"alice"},"authorAssociation":"MEMBER","body":"Looks good","createdAt":"2026-01-02T00:00:00Z","url":"https://github.com/acme/app/pull/7#c1"}]}"#,
    );
    gh.answer(
        "api",
        r#"[{"id":5,"user":{"login":"bob"},"body":"Typo here","created_at":"2026-01-01T00:00:00Z","html_url":"https://github.com/acme/app/pull/7#r5","path":"README","line":1,"side":"RIGHT","diff_hunk":"@@ -1 +1 @@","author_association":"NONE"}]"#,
    );
    let comments: Value = server
        .get(&path(
            &attempt,
            &format!("/pr/comments?repo_id={}", fx.repo_id),
        ))
        .await;
    let comments = comments["comments"].as_array().unwrap();
    assert_eq!(comments.len(), 2, "{comments:?}");
    // Oldest first, review and general comments interleaved.
    assert_eq!(comments[0]["comment_type"], "review");
    assert_eq!(comments[0]["author"], "bob");
    assert_eq!(comments[0]["path"], "README");
    assert_eq!(comments[1]["comment_type"], "general");
    assert_eq!(comments[1]["author"], "alice");
    assert_eq!(comments[1]["body"], "Looks good");
    assert!(
        gh.calls()
            .iter()
            .any(|c| c == "api repos/acme/app/pulls/7/comments --hostname github.com"),
        "{:?}",
        gh.calls()
    );
}

#[tokio::test]
async fn pr_description_can_be_written_by_a_follow_up_agent_run() {
    let gh = FakeGh::new();
    let server = gh.start_server().await;
    let (fx, attempt) = finished_attempt(&server, "Describe it").await;
    add_origin(&server, &fx, true);
    gh.answer("pr_create", "https://github.com/acme/app/pull/3\n");

    let mut body = create_pr_body(&fx, None);
    body["auto_generate_description"] = json!(true);
    let _: String = server.post(&path(&attempt, "/pr"), body).await;

    let processes = eventually("the follow-up run to finish", TIMEOUT, || async {
        let processes = attempt.processes(&server).await;
        (processes.len() == 2 && processes[1]["status"] != "running").then_some(processes)
    })
    .await;
    assert_eq!(processes[1]["run_reason"], "codingagent");
    let action = processes[1]["executor_action"]["typ"].to_string();
    assert!(
        action.contains("https://github.com/acme/app/pull/3"),
        "the prompt doesn't name the PR: {action}"
    );
}

#[tokio::test]
async fn gh_auth_failures_are_reported_as_not_logged_in() {
    let gh = FakeGh::new();
    let server = gh.start_server().await;
    let (fx, attempt) = finished_attempt(&server, "Logged out").await;
    add_origin(&server, &fx, true);
    gh.exit_code("repo_view", 4); // gh's exit code for "not authenticated"

    let resp = server
        .envelope(
            Method::POST,
            &path(&attempt, "/pr"),
            Some(create_pr_body(&fx, None)),
        )
        .await;
    assert_eq!(resp["error_data"]["type"], "cli_not_logged_in", "{resp}");
    assert_eq!(resp["error_data"]["provider"], "git_hub", "{resp}");

    let resp = server
        .envelope(
            Method::POST,
            &path(&attempt, "/pr/attach"),
            Some(json!({ "repo_id": fx.repo_id })),
        )
        .await;
    assert_eq!(resp["error_data"]["type"], "cli_not_logged_in", "{resp}");

    // Attach a PR while logged in, then fetch its comments logged out.
    std::fs::remove_file(gh.dir.path().join("repo_view.code")).unwrap();
    gh.answer(
        "pr_list",
        r#"[{"number":4,"url":"https://github.com/acme/app/pull/4","state":"OPEN","mergedAt":null,"mergeCommit":null}]"#,
    );
    let attached: Value = server
        .post(
            &path(&attempt, "/pr/attach"),
            json!({ "repo_id": fx.repo_id }),
        )
        .await;
    assert_eq!(attached["pr_number"], 4);
    gh.exit_code("repo_view", 4);
    let resp = server
        .envelope(
            Method::GET,
            &path(&attempt, &format!("/pr/comments?repo_id={}", fx.repo_id)),
            None,
        )
        .await;
    assert_eq!(resp["error_data"]["type"], "cli_not_logged_in", "{resp}");
}

#[tokio::test]
async fn attaching_a_merged_pr_completes_the_task() {
    let gh = FakeGh::new();
    let server = gh.start_server().await;
    let (fx, attempt) = finished_attempt(&server, "Merged elsewhere").await;
    add_origin(&server, &fx, true);

    gh.answer("pr_list", "[]");
    let attached: Value = server
        .post(
            &path(&attempt, "/pr/attach"),
            json!({ "repo_id": fx.repo_id }),
        )
        .await;
    assert_eq!(attached["pr_attached"], false, "{attached}");
    assert!(attached["pr_url"].is_null());

    gh.answer(
        "pr_list",
        r#"[{"number":9,"url":"https://github.com/acme/app/pull/9","state":"MERGED","mergedAt":"2026-01-01T00:00:00Z","mergeCommit":{"oid":"abc123"}}]"#,
    );
    let attached: Value = server
        .post(
            &path(&attempt, "/pr/attach"),
            json!({ "repo_id": fx.repo_id }),
        )
        .await;
    assert_eq!(attached["pr_attached"], true, "{attached}");
    assert_eq!(attached["pr_number"], 9);
    assert_eq!(attached["pr_status"], "merged");
    let branch = attempt.workspace(&server).await["branch"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        gh.calls().iter().any(|c| c
            == &format!(
                "pr list --repo github.com/acme/app --state all --head {branch} --json number,url,state,mergedAt,mergeCommit"
            )),
        "{:?}",
        gh.calls()
    );

    assert_eq!(attempt.task(&server).await["status"], "done");
    let workspace = attempt.workspace(&server).await;
    assert_eq!(workspace["archived"], true, "{workspace}");
    let status: Vec<Value> = server.get(&path(&attempt, "/branch-status")).await;
    let pr = &status[0]["merges"][0]["pr_info"];
    assert_eq!(pr["status"], "merged", "{pr}");
    assert_eq!(pr["merge_commit_sha"], "abc123", "{pr}");
}

fn from_pr_body(fx: &Fixture) -> Value {
    json!({
        "repo_id": fx.repo_id,
        "pr_number": 12,
        "pr_title": "Someone's fix",
        "pr_url": "https://github.com/acme/app/pull/12",
        "head_branch": "their-fix",
        "base_branch": "main",
        "run_setup": true,
        "remote_name": null,
    })
}

#[tokio::test]
async fn a_workspace_can_be_started_from_an_existing_pr() {
    let gh = FakeGh::new();
    let server = gh.start_server().await;
    let fx = server.project_with_repo("app", &[("README", "x\n")]).await;

    // No remote to find the PR on.
    let resp = server
        .request(
            Method::POST,
            "/task-attempts/from-pr",
            Some(from_pr_body(&fx)),
        )
        .await;
    assert!(!resp.status().is_success(), "{}", resp.status());

    add_origin(&server, &fx, true);
    let _: Value = server
        .put(
            &format!("/repos/{}", fx.repo_id),
            json!({ "setup_script": "echo setup > setup.out" }),
        )
        .await;
    // `gh pr checkout` fetches the PR's branch and switches to it.
    gh.script("pr_checkout", "git checkout -q -b their-fix\n");

    let created: Value = server
        .post("/task-attempts/from-pr", from_pr_body(&fx))
        .await;
    assert_eq!(created["task"]["title"], "Someone's fix");
    assert_eq!(created["task"]["status"], "inprogress");
    assert!(
        created["task"]["description"]
            .as_str()
            .unwrap()
            .contains("PR #12"),
        "{created}"
    );
    let workspace = &created["workspace"];
    assert_eq!(workspace["branch"], "their-fix", "{workspace}");
    assert!(
        gh.calls()
            .iter()
            .any(|c| c == "pr checkout 12 --repo acme/app --force"),
        "{:?}",
        gh.calls()
    );

    let id = workspace["id"].as_str().unwrap();
    let checkout = PathBuf::from(workspace["container_ref"].as_str().unwrap()).join("app");
    assert_eq!(
        server
            .git(&checkout, &["rev-parse", "--abbrev-ref", "HEAD"])
            .trim(),
        "their-fix"
    );
    let status: Vec<Value> = server
        .get(&format!("/task-attempts/{id}/branch-status"))
        .await;
    let pr = &status[0]["merges"][0]["pr_info"];
    assert_eq!(pr["number"], 12, "{status:?}");
    assert_eq!(status[0]["target_branch_name"], "origin/main");
    eventually("the setup script to run", TIMEOUT, || async {
        checkout.join("setup.out").exists().then_some(())
    })
    .await;
}

#[tokio::test]
async fn a_failed_pr_checkout_is_reported() {
    let gh = FakeGh::new();
    let server = gh.start_server().await;
    let fx = server.project_with_repo("app", &[("README", "x\n")]).await;
    add_origin(&server, &fx, true);
    gh.exit_code("pr_checkout", 1);

    let resp = server
        .envelope(
            Method::POST,
            "/task-attempts/from-pr",
            Some(from_pr_body(&fx)),
        )
        .await;
    assert_eq!(resp["success"], false, "{resp}");
    assert_eq!(resp["error_data"]["type"], "branch_fetch_failed", "{resp}");

    gh.exit_code("repo_view", 4);
    let resp = server
        .envelope(
            Method::POST,
            "/task-attempts/from-pr",
            Some(from_pr_body(&fx)),
        )
        .await;
    assert_eq!(resp["error_data"]["type"], "branch_fetch_failed", "{resp}");
    assert!(
        resp["error_data"]["message"]
            .as_str()
            .unwrap()
            .contains("Failed to get repository info"),
        "{resp}"
    );
}

// `create_workspace_from_pr` has to create the task (In Progress) and its
// workspace before running `gh pr checkout`; a failed checkout must remove
// them again, or every failed attempt leaves a stray task on the board.
#[tokio::test]
async fn a_failed_pr_checkout_leaves_no_task_behind() {
    let gh = FakeGh::new();
    let server = gh.start_server().await;
    let fx = server.project_with_repo("app", &[("README", "x\n")]).await;
    add_origin(&server, &fx, true);
    gh.exit_code("pr_checkout", 1);

    let resp = server
        .envelope(
            Method::POST,
            "/task-attempts/from-pr",
            Some(from_pr_body(&fx)),
        )
        .await;
    assert_eq!(resp["error_data"]["type"], "branch_fetch_failed", "{resp}");

    let tasks: Vec<Value> = server
        .get(&format!("/tasks?project_id={}", fx.project_id))
        .await;
    assert_eq!(tasks, Vec::<Value>::new());
    let count: i64 = server.get("/task-attempts/count").await;
    assert_eq!(count, 0);
    // The worktree made for the checkout is gone too.
    let worktrees = server.git(&fx.repo_path, &["worktree", "list", "--porcelain"]);
    assert_eq!(worktrees.matches("worktree ").count(), 1, "{worktrees}");
}

#[tokio::test]
async fn gh_cli_setup_runs_the_install_and_login_scripts() {
    let gh = FakeGh::new();
    let server = gh.start_server().await;
    let (_fx, attempt) = finished_attempt(&server, "Set up gh").await;

    let process: Value = server
        .call(Method::POST, &path(&attempt, "/gh-cli-setup"), None)
        .await;
    assert_eq!(process["run_reason"], "setupscript", "{process}");
    let id = process["id"].as_str().unwrap().to_string();
    let process = eventually("the setup scripts to finish", TIMEOUT, || async {
        let p: Value = server.get(&format!("/execution-processes/{id}")).await;
        (p["status"] != "running").then_some(p)
    })
    .await;
    assert_eq!(process["status"], "completed", "{process}");
    // `gh` was found, so nothing was installed; then it was asked to log in.
    eventually("gh auth login", TIMEOUT, || async {
        gh.calls()
            .iter()
            .any(|c| c == "auth login --web --git-protocol https --skip-ssh-key")
            .then_some(())
    })
    .await;
}
