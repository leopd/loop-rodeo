//! Viewing worktree files in a browser tab: `/task-attempts/{id}/files/...`,
//! `/view-file` and `/file-search`. `qa-mode` only, because a worktree only
//! exists once an attempt has run.

use reqwest::{Method, StatusCode, header};
use serde_json::Value;

use crate::{attempts::Attempt, support::TestServer};

#[tokio::test]
async fn worktree_files_are_served_rendered_and_sandboxed() {
    let server = TestServer::start().await;
    let fx = server
        .project_with_repo("demo", &[("README", "hello\n")])
        .await;
    let attempt = Attempt::start(&server, &fx, "Files").await;
    attempt.wait_until_in_review(&server, &fx).await;
    let checkout = attempt.checkout(&server, &fx).await;
    std::fs::create_dir_all(checkout.join("docs/site")).unwrap();
    std::fs::write(
        checkout.join("docs/report.md"),
        "# Report\n\n| a |\n|---|\n| 1 |\n",
    )
    .unwrap();
    std::fs::write(checkout.join("docs/site/index.html"), "<h1>Site</h1>").unwrap();
    let files = format!("/task-attempts/{}/files", attempt.workspace_id);

    // Markdown is rendered, and every page is sandboxed.
    let resp = server
        .request(Method::GET, &format!("{files}/demo/docs/report.md"), None)
        .await;
    assert_eq!(resp.status(), StatusCode::OK);
    let csp = resp.headers()[header::CONTENT_SECURITY_POLICY]
        .to_str()
        .unwrap()
        .to_string();
    assert!(csp.starts_with("sandbox "), "{csp}");
    assert!(!csp.contains("allow-same-origin"), "{csp}");
    assert!(
        resp.headers()[header::CONTENT_TYPE]
            .to_str()
            .unwrap()
            .starts_with("text/html")
    );
    let body = resp.text().await.unwrap();
    assert!(
        body.contains("<h1>Report</h1>") && body.contains("<table>"),
        "{body}"
    );

    // ?raw gives the source.
    let raw = server
        .request(
            Method::GET,
            &format!("{files}/demo/docs/report.md?raw"),
            None,
        )
        .await;
    assert!(
        raw.headers()[header::CONTENT_TYPE]
            .to_str()
            .unwrap()
            .starts_with("text/plain")
    );
    assert!(raw.text().await.unwrap().starts_with("# Report"));

    // A directory redirects to its slash form and serves index.html.
    let no_redirects = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let resp = no_redirects
        .get(server.url(&format!("{files}/demo/docs/site")))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::FOUND);
    assert_eq!(
        resp.headers()[header::LOCATION],
        format!("/api{files}/demo/docs/site/").as_str()
    );
    let resp = server
        .request(Method::GET, &format!("{files}/demo/docs/site/"), None)
        .await;
    assert_eq!(resp.text().await.unwrap(), "<h1>Site</h1>");

    // Nothing outside the workspace, and missing files are a plain 404.
    // (URL parsers resolve `..` and `%2E%2E` before sending; an encoded
    // slash gets the dots to the server.) The workspace root is
    // `<sandbox>/tmp/worktrees/<name>`, so these name `<sandbox>/assets/config.json`.
    assert!(server.root().join("assets/config.json").exists());
    for path in [
        "demo/missing.md",
        "demo/..%2F..%2F..%2F..%2Fassets/config.json",
        "..%2F..%2F..%2Fassets/config.json",
    ] {
        let resp = server
            .request(Method::GET, &format!("{files}/{path}"), None)
            .await;
        assert_eq!(resp.status(), StatusCode::NOT_FOUND, "{path}");
    }

    // A path as the agent wrote it, relative to its working directory or
    // absolute, lands on the same page.
    let absolute = checkout.join("docs/report.md");
    for written in [
        "docs/report.md",
        "./docs/report.md",
        absolute.to_str().unwrap(),
    ] {
        let resp = server
            .http
            .get(server.url(&format!(
                "/task-attempts/{}/view-file",
                attempt.workspace_id
            )))
            .query(&[("path", written)])
            .send()
            .await
            .unwrap();
        assert_eq!(
            resp.url().path(),
            format!("/api{files}/demo/docs/report.md"),
            "{written}"
        );
        assert!(resp.text().await.unwrap().contains("<h1>Report</h1>"));
    }

    // Quick-open search finds the new, uncommitted files.
    let found: Vec<String> = server
        .get(&format!(
            "/task-attempts/{}/file-search?q=report",
            attempt.workspace_id
        ))
        .await;
    assert_eq!(found, vec!["demo/docs/report.md"]);

    // What the sandbox relies on: a sandboxed page sends `Origin: null`, and
    // the API refuses it.
    let resp = server
        .http
        .get(server.url(&format!("/task-attempts/{}", attempt.workspace_id)))
        .header(header::ORIGIN, "null")
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);
    let _: Value = server
        .get(&format!("/task-attempts/{}", attempt.workspace_id))
        .await;
}
