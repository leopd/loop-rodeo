use serde_json::{Value, json};

use crate::support::TestServer;

#[tokio::test]
async fn config_round_trips_and_is_saved_to_disk() {
    let server = TestServer::start().await;
    let info: Value = server.get("/info").await;
    let mut config = info["config"].clone();
    assert_eq!(
        config["analytics_enabled"], false,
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
        "VK_ASSET_DIR was not honoured"
    );
}
