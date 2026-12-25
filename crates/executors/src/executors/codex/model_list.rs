//! One-shot `model/list` probe against the Codex app server.
//!
//! Codex has no `codex models` subcommand, but its app server — the same process
//! VK already drives for real sessions — exposes a `model/list` JSON-RPC method
//! returning ids, display names, descriptions and per-model reasoning efforts.
//!
//! This is deliberately a standalone, short-lived connection rather than a reuse
//! of `AppServerClient`: discovery wants none of the approval routing, log
//! writing or session bookkeeping that the real path sets up.
//!
//! Note: the method answers when logged out, serving the CLI's baked-in fallback
//! list rather than the live one. Callers use `codex_authenticated()` to decide
//! whether the answer is worth caching.

use serde::Deserialize;
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::Command,
};

use crate::{
    command::CommandParts,
    executors::{DiscoveredModel, ExecutorError},
};

/// Codex paginates; this bounds the follow-the-cursor loop against a server that
/// never stops returning a `nextCursor`.
const MAX_PAGES: usize = 20;

/// A page of `model/list` results.
///
/// `data` is `Vec<Value>` rather than `Vec<CodexModel>` on purpose: with a
/// strongly-typed vec, one entry in an unrecognised shape (a renamed `id`, a new
/// variant, a retyped field) fails the whole page and the user silently drops to
/// the static list. Parsing per entry degrades to skipping that one.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ModelListResponse {
    #[serde(default)]
    data: Vec<serde_json::Value>,
    #[serde(default)]
    next_cursor: Option<String>,
}

impl ModelListResponse {
    /// Entries we could understand. Unparseable ones are logged and skipped.
    fn models(self) -> Vec<CodexModel> {
        let mut parsed = Vec::with_capacity(self.data.len());
        let mut rejected = 0usize;
        for entry in self.data {
            match serde_json::from_value::<CodexModel>(entry) {
                Ok(model) => parsed.push(model),
                Err(e) => {
                    rejected += 1;
                    tracing::debug!("Skipping unparseable Codex model entry: {e}");
                }
            }
        }
        if rejected > 0 {
            tracing::warn!(
                "Ignored {rejected} Codex model entry/entries in an unrecognised shape; \
                 the app-server response format may have changed"
            );
        }
        parsed
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CodexModel {
    id: String,
    #[serde(default)]
    display_name: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    supported_reasoning_efforts: Vec<ReasoningEffortOption>,
    #[serde(default)]
    default_reasoning_effort: Option<String>,
    #[serde(default)]
    is_default: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReasoningEffortOption {
    reasoning_effort: String,
}

impl From<CodexModel> for DiscoveredModel {
    fn from(model: CodexModel) -> Self {
        DiscoveredModel {
            id: model.id,
            display_name: model.display_name,
            description: model.description,
            effort_levels: model
                .supported_reasoning_efforts
                .into_iter()
                .map(|option| option.reasoning_effort)
                .collect(),
            default_effort: model.default_reasoning_effort,
            is_default: model.is_default,
        }
    }
}

/// Whether Codex has stored credentials.
///
/// Checked from disk rather than over the protocol so the probe stays a single
/// round trip; `model/list` succeeds either way, this only decides cacheability.
pub fn codex_authenticated() -> bool {
    super::codex_home()
        .map(|home| home.join("auth.json").exists())
        .unwrap_or(false)
}

/// Spawn `codex app-server`, request every page of `model/list`, and shut down.
pub async fn fetch_models(
    command_parts: CommandParts,
) -> Result<Vec<DiscoveredModel>, ExecutorError> {
    let (program_path, args) = command_parts.into_resolved().await?;

    let mut child = Command::new(program_path)
        .kill_on_drop(true)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        // Codex logs a 401 to stderr when unauthenticated; discard it rather
        // than letting it fill the pipe buffer and stall the process.
        .stderr(std::process::Stdio::null())
        .env("NPM_CONFIG_LOGLEVEL", "error")
        .env("NODE_NO_WARNINGS", "1")
        .env("NO_COLOR", "1")
        .env("RUST_LOG", "error")
        .args(&args)
        .spawn()?;

    let mut stdin = child.stdin.take().ok_or_else(|| {
        ExecutorError::Io(std::io::Error::other("codex app-server missing stdin"))
    })?;
    let stdout = child.stdout.take().ok_or_else(|| {
        ExecutorError::Io(std::io::Error::other("codex app-server missing stdout"))
    })?;
    let mut reader = BufReader::new(stdout).lines();

    let result = collect_models(&mut stdin, &mut reader).await;

    // Best-effort shutdown; the probe owns this process entirely.
    let _ = child.kill().await;

    result
}

async fn collect_models<R>(
    stdin: &mut tokio::process::ChildStdin,
    reader: &mut tokio::io::Lines<BufReader<R>>,
) -> Result<Vec<DiscoveredModel>, ExecutorError>
where
    R: tokio::io::AsyncRead + Unpin,
{
    send(
        stdin,
        1,
        "initialize",
        serde_json::json!({
            "clientInfo": { "name": "vibe-kanban", "version": env!("CARGO_PKG_VERSION") }
        }),
    )
    .await?;
    await_response(reader, 1).await?;

    let mut models = Vec::new();
    let mut cursor: Option<String> = None;

    for page in 0..MAX_PAGES {
        let id = 2 + page as i64;
        let params = match &cursor {
            Some(cursor) => serde_json::json!({ "cursor": cursor }),
            None => serde_json::json!({}),
        };
        send(stdin, id, "model/list", params).await?;

        let result = await_response(reader, id).await?;
        let response: ModelListResponse = serde_json::from_value(result)?;

        let next_cursor = response.next_cursor.clone();
        models.extend(response.models().into_iter().map(DiscoveredModel::from));

        match next_cursor {
            Some(next) if !next.is_empty() => cursor = Some(next),
            _ => return Ok(models),
        }
    }

    tracing::warn!("codex model/list did not terminate within {MAX_PAGES} pages");
    Ok(models)
}

async fn send(
    stdin: &mut tokio::process::ChildStdin,
    id: i64,
    method: &str,
    params: serde_json::Value,
) -> Result<(), ExecutorError> {
    let request = serde_json::json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": method,
        "params": params,
    });
    let line = format!("{request}\n");
    stdin
        .write_all(line.as_bytes())
        .await
        .map_err(ExecutorError::Io)?;
    stdin.flush().await.map_err(ExecutorError::Io)?;
    Ok(())
}

/// Read until the response with `id` arrives, ignoring notifications and any
/// interleaved requests the server makes.
async fn await_response<R>(
    reader: &mut tokio::io::Lines<BufReader<R>>,
    id: i64,
) -> Result<serde_json::Value, ExecutorError>
where
    R: tokio::io::AsyncRead + Unpin,
{
    while let Some(line) = reader.next_line().await.map_err(ExecutorError::Io)? {
        let Ok(message) = serde_json::from_str::<serde_json::Value>(&line) else {
            continue;
        };
        if message.get("id").and_then(serde_json::Value::as_i64) != Some(id) {
            continue;
        }
        if let Some(error) = message.get("error") {
            return Err(ExecutorError::Io(std::io::Error::other(format!(
                "codex app-server error: {error}"
            ))));
        }
        return Ok(message
            .get("result")
            .cloned()
            .unwrap_or(serde_json::Value::Null));
    }
    Err(ExecutorError::Io(std::io::Error::other(
        "codex app-server closed before responding",
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Captured verbatim from `@openai/codex@0.86.0`.
    const SAMPLE: &str = r#"{
      "data": [
        {
          "id": "gpt-5.2-codex",
          "model": "gpt-5.2-codex",
          "displayName": "gpt-5.2-codex",
          "description": "Latest frontier agentic coding model.",
          "supportedReasoningEfforts": [
            {"reasoningEffort": "low", "description": "Fast responses"},
            {"reasoningEffort": "medium", "description": "Balances speed"},
            {"reasoningEffort": "high", "description": "Greater depth"},
            {"reasoningEffort": "xhigh", "description": "Extra high"}
          ],
          "defaultReasoningEffort": "medium",
          "isDefault": true
        },
        {
          "id": "gpt-5.1-codex-mini",
          "model": "gpt-5.1-codex-mini",
          "displayName": "gpt-5.1-codex-mini",
          "description": "Cheaper, faster, but less capable.",
          "supportedReasoningEfforts": [
            {"reasoningEffort": "medium", "description": "Dynamic"},
            {"reasoningEffort": "high", "description": "Maximizes depth"}
          ],
          "defaultReasoningEffort": "medium",
          "isDefault": false
        }
      ],
      "nextCursor": null
    }"#;

    #[test]
    fn parses_real_model_list_response() {
        let response: ModelListResponse = serde_json::from_str(SAMPLE).unwrap();
        assert!(response.next_cursor.is_none());

        let models: Vec<DiscoveredModel> = response
            .models()
            .into_iter()
            .map(DiscoveredModel::from)
            .collect();
        assert_eq!(models.len(), 2);

        assert_eq!(models[0].id, "gpt-5.2-codex");
        assert_eq!(
            models[0].description.as_deref(),
            Some("Latest frontier agentic coding model.")
        );
        assert_eq!(
            models[0].effort_levels,
            vec!["low", "medium", "high", "xhigh"]
        );
        assert_eq!(models[0].default_effort.as_deref(), Some("medium"));
        assert!(models[0].is_default);

        // Effort levels genuinely vary per model — mini offers only two.
        assert_eq!(models[1].effort_levels, vec!["medium", "high"]);
        assert!(!models[1].is_default);
    }

    #[test]
    fn tolerates_missing_optional_fields() {
        let response: ModelListResponse =
            serde_json::from_str(r#"{"data":[{"id":"bare-model"}]}"#).unwrap();
        let model = DiscoveredModel::from(response.models().into_iter().next().unwrap());
        assert_eq!(model.id, "bare-model");
        assert!(model.display_name.is_none());
        assert!(model.effort_levels.is_empty());
        assert!(!model.is_default);
    }

    // -----------------------------------------------------------------------
    // Divergence: the app-server protocol will change
    // -----------------------------------------------------------------------

    fn parse(payload: &str) -> Vec<DiscoveredModel> {
        let response: ModelListResponse = serde_json::from_str(payload).expect("envelope parses");
        response
            .models()
            .into_iter()
            .map(DiscoveredModel::from)
            .collect()
    }

    #[test]
    fn parses_the_shared_real_fixture() {
        // Captured from @openai/codex@0.86.0 on 2026-10-07.
        use crate::model_discovery::fixtures::CODEX_MODEL_LIST_0_86_0;

        let models = parse(CODEX_MODEL_LIST_0_86_0);
        assert_eq!(
            models.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            ["gpt-5.2-codex", "gpt-5.1-codex-mini", "gpt-5.2"]
        );
        assert!(models[0].is_default);
        // Per-model effort sets genuinely differ; this is why effort is
        // discovered rather than assumed uniform.
        assert_eq!(models[0].effort_levels, ["low", "medium", "high", "xhigh"]);
        assert_eq!(models[1].effort_levels, ["medium", "high"]);
    }

    #[test]
    fn parses_the_0_180_fixture() {
        use crate::model_discovery::fixtures::CODEX_MODEL_LIST_0_180_0;

        let models = parse(CODEX_MODEL_LIST_0_180_0);
        assert_eq!(
            models.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            ["gpt-6.3-astra", "gpt-6-luna", "gpt-5.6-luna"]
        );
        assert!(models[0].is_default);
        assert_eq!(
            models[0].effort_levels,
            [
                "low",
                "medium",
                "high",
                "xhigh",
                "max",
                "ultra",
                "persistent"
            ]
        );
    }

    #[test]
    fn unknown_fields_are_ignored_rather_than_fatal() {
        let models = parse(
            r#"{"data":[{"id":"gpt-6","pricing":{"in":1},"modalities":["text"]}],
                "someNewPageField":true}"#,
        );
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].id, "gpt-6");
    }

    #[test]
    fn one_malformed_entry_does_not_lose_the_page() {
        // The robustness property: without per-entry parsing, the middle entry's
        // numeric id would cost us every model on the page.
        let models = parse(
            r#"{"data":[
                 {"id":"gpt-6"},
                 {"id":42},
                 {"displayName":"no id at all"},
                 {"id":"gpt-6-mini"}
               ]}"#,
        );
        assert_eq!(
            models.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            ["gpt-6", "gpt-6-mini"]
        );
    }

    #[test]
    fn a_retyped_effort_list_degrades_to_no_efforts() {
        // If `supportedReasoningEfforts` becomes a flat string array, the entry
        // no longer matches and is skipped rather than producing junk efforts.
        let models = parse(
            r#"{"data":[{"id":"gpt-6","supportedReasoningEfforts":["low","high"]},
                 {"id":"gpt-6-mini"}]}"#,
        );
        assert_eq!(
            models.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            ["gpt-6-mini"],
            "the retyped entry is dropped; its sibling survives"
        );
    }

    #[test]
    fn an_empty_or_foreign_page_yields_no_models() {
        assert!(parse(r#"{"data":[]}"#).is_empty());
        assert!(parse(r#"{}"#).is_empty());
        // A wholly different envelope shape: `models` instead of `data`.
        assert!(parse(r#"{"models":[{"id":"gpt-6"}]}"#).is_empty());
    }

    #[test]
    fn a_default_effort_outside_the_supported_list_is_still_reported() {
        // Inconsistent server data. `expand_variants` decides what to do with
        // it; the parser's job is not to silently rewrite what we were told.
        let models = parse(
            r#"{"data":[{"id":"gpt-6",
                 "supportedReasoningEfforts":[{"reasoningEffort":"high"}],
                 "defaultReasoningEffort":"medium"}]}"#,
        );
        assert_eq!(models[0].effort_levels, ["high"]);
        assert_eq!(models[0].default_effort.as_deref(), Some("medium"));
    }

    #[tokio::test]
    async fn await_response_skips_notifications_and_surfaces_errors() {
        let stream = concat!(
            r#"{"method":"thread/started","params":{}}"#,
            "\n",
            "not json at all\n",
            r#"{"id":1,"result":{"ok":true}}"#,
            "\n",
        );
        let mut reader = BufReader::new(stream.as_bytes()).lines();
        let result = await_response(&mut reader, 1).await.unwrap();
        assert_eq!(result, serde_json::json!({"ok": true}));

        let error_stream = "{\"id\":2,\"error\":{\"message\":\"nope\"}}\n";
        let mut reader = BufReader::new(error_stream.as_bytes()).lines();
        assert!(await_response(&mut reader, 2).await.is_err());
    }

    #[tokio::test]
    async fn await_response_errors_when_stream_ends_early() {
        let mut reader = BufReader::new("".as_bytes()).lines();
        assert!(await_response(&mut reader, 1).await.is_err());
    }
}

/// Live smoke test against the pinned Codex CLI. Ignored by default because it
/// downloads and spawns the real binary; run with
/// `cargo test -p executors codex_model_list_live -- --ignored --nocapture`.
#[cfg(test)]
mod live_tests {
    use super::*;
    use crate::{command::CommandBuilder, executors::codex::Codex};

    #[tokio::test]
    #[ignore = "spawns the real codex CLI"]
    async fn codex_model_list_live() {
        let parts = CommandBuilder::new(Codex::base_command())
            .extend_params(["app-server"])
            .build_initial()
            .expect("command builds");

        let models = fetch_models(parts).await.expect("model/list succeeds");
        assert!(!models.is_empty(), "expected at least one model");

        for model in &models {
            println!(
                "{} ({}), efforts={:?}, default={}",
                model.id,
                model.label(),
                model.effort_levels,
                model.is_default
            );
        }
    }
}
