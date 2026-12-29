use serde_json::{Value, json};

use crate::support::TestServer;

#[tokio::test]
async fn config_round_trips_and_is_saved_to_disk() {
    let server = TestServer::start().await;
    let info: Value = server.get("/info").await;
    let mut config = info["config"].clone();
    assert_eq!(
        config["notifications"]["sound_enabled"], false,
        "test template not applied"
    );

    config["git_branch_prefix"] = json!("test-prefix");
    let saved: Value = server.put("/config", config).await;
    assert_eq!(saved["git_branch_prefix"], "test-prefix");

    let info: Value = server.get("/info").await;
    assert_eq!(info["config"]["git_branch_prefix"], "test-prefix");

    let on_disk: Value = serde_json::from_str(
        &std::fs::read_to_string(server.root().join("assets/config.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(on_disk["git_branch_prefix"], "test-prefix");
}

#[tokio::test]
async fn data_stays_inside_the_sandbox() {
    let server = TestServer::start().await;
    server.project_with_repo("p", &[]).await;
    assert!(
        server.root().join("assets/db.sqlite").exists(),
        "LR_ASSET_DIR was not honoured"
    );
}

#[tokio::test]
async fn an_invalid_branch_prefix_is_rejected_and_nothing_is_saved() {
    let server = TestServer::start().await;
    let info: Value = server.get("/info").await;
    let mut config = info["config"].clone();
    let before = std::fs::read_to_string(server.root().join("assets/config.json")).unwrap();

    config["git_branch_prefix"] = json!("has/slash");
    let resp = server
        .envelope(reqwest::Method::PUT, "/config", Some(config))
        .await;
    assert_eq!(resp["success"], false, "{resp}");
    assert!(
        resp["message"]
            .as_str()
            .unwrap()
            .contains("Invalid git branch prefix"),
        "{resp}"
    );

    let after = std::fs::read_to_string(server.root().join("assets/config.json")).unwrap();
    assert_eq!(before, after);
    let info: Value = server.get("/info").await;
    assert_ne!(info["config"]["git_branch_prefix"], "has/slash");
}

#[tokio::test]
async fn info_reports_executor_profiles_and_capabilities() {
    let server = TestServer::start().await;
    let info: Value = server.get("/info").await;
    assert_eq!(
        info["login_status"]["status"], "loggedout",
        "{}",
        info["login_status"]
    );
    assert!(info["executors"]["CLAUDE_CODE"].is_object(), "{info}");
    let caps = info["capabilities"]["CLAUDE_CODE"].as_array().unwrap();
    assert!(caps.contains(&json!("SESSION_FORK")), "{caps:?}");
    assert!(info["environment"]["os_type"].is_string());
}

#[tokio::test]
async fn sounds_are_served_as_wav() {
    let server = TestServer::start().await;
    let resp = server
        .request(reqwest::Method::GET, "/sounds/COW_MOOING", None)
        .await;
    assert_eq!(resp.status(), reqwest::StatusCode::OK);
    assert_eq!(resp.headers()["content-type"], "audio/wav");
    let body = resp.bytes().await.unwrap();
    assert_eq!(&body[..4], b"RIFF");

    let resp = server
        .request(reqwest::Method::GET, "/sounds/NOT_A_SOUND", None)
        .await;
    assert!(resp.status().is_client_error(), "{}", resp.status());
}

/// `~/.claude.json` is also Claude Code's own settings file: LR must edit
/// only the `mcpServers` key in it.
#[tokio::test]
async fn mcp_servers_are_written_into_the_agents_own_config_file() {
    let server = TestServer::start().await;
    let claude_json = server.root().join("home/.claude.json");
    std::fs::write(&claude_json, r#"{ "theme": "dark", "mcpServers": {} }"#).unwrap();

    let got: Value = server.get("/mcp-config?executor=CLAUDE_CODE").await;
    assert_eq!(got["config_path"], claude_json.to_str().unwrap());
    assert_eq!(got["mcp_config"]["servers"], json!({}));
    assert_eq!(got["mcp_config"]["servers_path"], json!(["mcpServers"]));
    assert_eq!(got["mcp_config"]["is_toml_config"], false);

    let fetch = json!({ "command": "npx", "args": ["-y", "fetch-mcp"] });
    let msg: String = server
        .post(
            "/mcp-config?executor=CLAUDE_CODE",
            json!({ "servers": { "fetch": fetch } }),
        )
        .await;
    assert_eq!(msg, "Added 1 MCP server(s)");

    let on_disk: Value =
        serde_json::from_str(&std::fs::read_to_string(&claude_json).unwrap()).unwrap();
    assert_eq!(
        on_disk["theme"], "dark",
        "other settings were lost: {on_disk}"
    );
    assert_eq!(on_disk["mcpServers"]["fetch"], fetch);

    let got: Value = server.get("/mcp-config?executor=CLAUDE_CODE").await;
    assert_eq!(got["mcp_config"]["servers"]["fetch"], fetch);

    let msg: String = server
        .post(
            "/mcp-config?executor=CLAUDE_CODE",
            json!({ "servers": { "other": fetch } }),
        )
        .await;
    assert_eq!(msg, "Updated MCP server configuration (1 server(s))");

    let msg: String = server
        .post(
            "/mcp-config?executor=CLAUDE_CODE",
            json!({ "servers": { "a": fetch, "b": fetch } }),
        )
        .await;
    assert_eq!(msg, "Updated MCP server configuration (was 1, now 2)");
    let on_disk: Value =
        serde_json::from_str(&std::fs::read_to_string(&claude_json).unwrap()).unwrap();
    assert_eq!(
        on_disk["mcpServers"].as_object().unwrap().len(),
        2,
        "{on_disk}"
    );
}

#[tokio::test]
async fn codex_mcp_servers_are_written_as_toml_under_its_home() {
    let server = TestServer::start().await;
    let config_toml = server.root().join("home/.codex/config.toml");
    assert!(!config_toml.exists());

    let got: Value = server.get("/mcp-config?executor=CODEX").await;
    assert_eq!(got["config_path"], config_toml.to_str().unwrap());
    assert_eq!(got["mcp_config"]["is_toml_config"], true);
    assert_eq!(got["mcp_config"]["servers"], json!({}));

    let msg: String = server
        .post(
            "/mcp-config?executor=CODEX",
            json!({ "servers": { "fetch": { "command": "fetch-mcp", "args": [] } } }),
        )
        .await;
    assert_eq!(msg, "Added 1 MCP server(s)");
    let toml = std::fs::read_to_string(&config_toml).unwrap();
    assert!(toml.contains("[mcp_servers.fetch]"), "{toml}");
    assert!(toml.contains("command = \"fetch-mcp\""), "{toml}");

    let got: Value = server.get("/mcp-config?executor=CODEX").await;
    assert_eq!(
        got["mcp_config"]["servers"]["fetch"]["command"],
        "fetch-mcp"
    );
}

#[tokio::test]
async fn an_unparseable_agent_config_is_reported_not_overwritten() {
    let server = TestServer::start().await;
    let claude_json = server.root().join("home/.claude.json");
    std::fs::write(&claude_json, "{ not json").unwrap();

    let resp = server
        .envelope(
            reqwest::Method::POST,
            "/mcp-config?executor=CLAUDE_CODE",
            Some(json!({ "servers": {} })),
        )
        .await;
    assert_eq!(resp["success"], false, "{resp}");
    assert!(
        resp["message"]
            .as_str()
            .unwrap()
            .starts_with("Failed to update MCP servers"),
        "{resp}"
    );
    assert_eq!(std::fs::read_to_string(&claude_json).unwrap(), "{ not json");

    let resp = server
        .request(
            reqwest::Method::GET,
            "/mcp-config?executor=CLAUDE_CODE",
            None,
        )
        .await;
    assert!(!resp.status().is_success(), "{}", resp.status());
}

#[tokio::test]
async fn profiles_are_saved_to_the_asset_dir_and_reloaded() {
    let server = TestServer::start().await;
    let got: Value = server.get("/profiles").await;
    assert_eq!(
        got["path"],
        server.root().join("assets/profiles.json").to_str().unwrap()
    );
    let mut profiles: Value = serde_json::from_str(got["content"].as_str().unwrap()).unwrap();
    let claude = &mut profiles["executors"]["CLAUDE_CODE"];
    let default = claude["DEFAULT"].clone();
    claude["TEST_VARIANT"] = default;

    let resp = server
        .envelope(reqwest::Method::PUT, "/profiles", Some(profiles))
        .await;
    assert_eq!(resp["success"], true, "{resp}");
    assert!(server.root().join("assets/profiles.json").exists());

    let got: Value = server.get("/profiles").await;
    let content: Value = serde_json::from_str(got["content"].as_str().unwrap()).unwrap();
    assert!(
        content["executors"]["CLAUDE_CODE"]["TEST_VARIANT"].is_object(),
        "{content}"
    );
    let info: Value = server.get("/info").await;
    assert!(info["executors"]["CLAUDE_CODE"]["TEST_VARIANT"].is_object());
}

#[tokio::test]
async fn malformed_profiles_are_rejected() {
    let server = TestServer::start().await;
    let resp = server
        .http
        .put(server.url("/profiles"))
        .body("{ \"executors\": 42 }")
        .send()
        .await
        .unwrap();
    let body: Value = resp.json().await.unwrap();
    assert_eq!(body["success"], false, "{body}");
    assert!(
        body["message"]
            .as_str()
            .unwrap()
            .starts_with("Invalid executor profiles format"),
        "{body}"
    );
    assert!(!server.root().join("assets/profiles.json").exists());
}

#[tokio::test]
async fn agent_availability_follows_the_agents_files_in_home() {
    let server = TestServer::start().await;
    let info: Value = server
        .get("/agents/check-availability?executor=CLAUDE_CODE")
        .await;
    assert_eq!(info["type"], "NOT_FOUND", "{info}");

    std::fs::write(server.root().join("home/.claude.json"), "{}").unwrap();
    let info: Value = server
        .get("/agents/check-availability?executor=CLAUDE_CODE")
        .await;
    assert_eq!(info["type"], "LOGIN_DETECTED", "{info}");
    assert!(info["last_auth_timestamp"].as_i64().unwrap() > 0);
}

#[tokio::test]
async fn editor_availability_looks_the_command_up_on_path() {
    let bin = tempfile::tempdir().unwrap();
    let idea = bin.path().join("idea");
    std::fs::write(&idea, "#!/bin/sh\nexit 0\n").unwrap();
    let mut perms = std::fs::metadata(&idea).unwrap().permissions();
    std::os::unix::fs::PermissionsExt::set_mode(&mut perms, 0o755);
    std::fs::set_permissions(&idea, perms).unwrap();
    let path = format!(
        "{}:{}",
        bin.path().display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let server = TestServer::start_with(&[("PATH", &path)]).await;

    let got: Value = server
        .get("/editors/check-availability?editor_type=INTELLI_J")
        .await;
    assert_eq!(got["available"], true, "{got}");
    // No `xed` (Xcode) on Linux.
    let got: Value = server
        .get("/editors/check-availability?editor_type=XCODE")
        .await;
    assert_eq!(got["available"], false, "{got}");
}

#[tokio::test]
async fn model_discovery_runs_cannot_be_applied_or_discarded_unless_pending() {
    let server = TestServer::start().await;
    // Nothing has been discovered in a fresh sandbox.
    let models: Vec<Value> = server.get("/agents/models").await;
    assert_eq!(models, Vec::<Value>::new());

    let resp = server
        .envelope(
            reqwest::Method::POST,
            "/agents/models/apply",
            Some(json!({ "run_id": "nope" })),
        )
        .await;
    assert_eq!(resp["success"], false, "{resp}");
    let resp = server
        .envelope(
            reqwest::Method::POST,
            "/agents/models/discard",
            Some(json!({ "run_id": "nope" })),
        )
        .await;
    assert_eq!(resp["success"], false, "{resp}");
    assert_eq!(resp["message"], "no matching discovery run to discard");
}
