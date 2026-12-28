use std::{
    collections::{HashMap, HashSet},
    future::Future,
    io,
    path::Path,
    sync::Arc,
    time::Duration,
};

use base64::{Engine, engine::general_purpose::STANDARD as BASE64};
use eventsource_stream::Eventsource;
use futures::StreamExt;
use rand::{RngExt, distr::Alphanumeric};
use reqwest::header::{AUTHORIZATION, HeaderMap, HeaderValue};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::{
    io::{AsyncWrite, AsyncWriteExt, BufWriter},
    sync::{Mutex as AsyncMutex, mpsc},
};
use tokio_util::sync::CancellationToken;
use workspace_utils::approvals::{ApprovalStatus, QuestionAnswer, QuestionSpec};

use super::{
    slash_commands,
    types::{OpencodeExecutorEvent, parse_opencode_questions},
};
use crate::{
    approvals::{ExecutorApprovalError, ExecutorApprovalService},
    env::RepoContext,
    executors::{
        ExecutorError,
        opencode::{OpencodeServer, models::maybe_emit_token_usage},
    },
};

/// OpenCode's permission key for its built-in question tool.
const OPENCODE_QUESTION_PERMISSION: &str = "question";

/// Sent in place of a bare denial when OpenCode tries to use its own question
/// tool, so the agent learns where it *can* reach the user.
const QUESTION_REDIRECT_MESSAGE: &str = "This tool cannot reach the user. Use the `ask_user_question` tool from the vibe_kanban MCP server instead - it puts the question to the user and returns their answer.";

#[derive(Clone)]
pub struct LogWriter {
    writer: Arc<AsyncMutex<BufWriter<Box<dyn AsyncWrite + Send + Unpin>>>>,
}

impl LogWriter {
    pub fn new(writer: impl AsyncWrite + Send + Unpin + 'static) -> Self {
        Self {
            writer: Arc::new(AsyncMutex::new(BufWriter::new(Box::new(writer)))),
        }
    }

    pub async fn log_event(&self, event: &OpencodeExecutorEvent) -> Result<(), ExecutorError> {
        let raw =
            serde_json::to_string(event).map_err(|err| ExecutorError::Io(io::Error::other(err)))?;
        self.log_raw(&raw).await
    }

    pub async fn log_error(&self, message: String) -> Result<(), ExecutorError> {
        self.log_event(&OpencodeExecutorEvent::Error { message })
            .await
    }

    pub async fn log_slash_command_result(&self, message: String) -> Result<(), ExecutorError> {
        self.log_event(&OpencodeExecutorEvent::SlashCommandResult { message })
            .await
    }

    async fn log_raw(&self, raw: &str) -> Result<(), ExecutorError> {
        let mut guard = self.writer.lock().await;
        guard
            .write_all(raw.as_bytes())
            .await
            .map_err(ExecutorError::Io)?;
        guard.write_all(b"\n").await.map_err(ExecutorError::Io)?;
        guard.flush().await.map_err(ExecutorError::Io)?;
        Ok(())
    }
}

#[derive(Clone)]
pub struct RunConfig {
    pub base_url: String,
    pub directory: String,
    pub prompt: String,
    pub resume_session_id: Option<String>,
    pub model: Option<String>,
    pub model_variant: Option<String>,
    pub agent: Option<String>,
    pub approvals: Option<Arc<dyn ExecutorApprovalService>>,
    pub auto_approve: bool,
    pub server_password: String,
    /// Cache key for model context windows. Should be derived from configuration
    /// that affects available models (e.g., env vars, base command).
    pub models_cache_key: String,
    pub commit_reminder: bool,
    pub commit_reminder_prompt: String,
    pub repo_context: RepoContext,
}

/// Generate a cryptographically secure random password for OpenCode server auth.
pub fn generate_server_password() -> String {
    rand::rng()
        .sample_iter(&Alphanumeric)
        .take(32)
        .map(char::from)
        .collect()
}

#[derive(Debug, Deserialize)]
struct HealthResponse {
    healthy: bool,
    version: String,
}

#[derive(Debug, Deserialize)]
struct SessionResponse {
    id: String,
}

/// Information about a discovered command.
#[derive(Debug, Deserialize, Clone)]
pub struct CommandInfo {
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
}

/// Information about an agent.
#[derive(Debug, Deserialize, Clone)]
pub struct AgentInfo {
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
}

/// Configuration response from the server.
#[derive(Debug, Deserialize)]
pub struct ConfigResponse {
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub plugin: Vec<String>,
}

/// Provider configuration response.
#[derive(Debug, Deserialize)]
pub struct ConfigProvidersResponse {
    pub providers: Vec<ProviderInfo>,
    pub default: HashMap<String, String>,
}

/// Information about a provider.
#[derive(Debug, Deserialize)]
pub struct ProviderInfo {
    pub id: String,
    #[serde(default)]
    #[allow(dead_code)]
    pub name: String,
    #[serde(default)]
    pub models: HashMap<String, Value>,
}

/// Provider list response.
#[derive(Debug, Deserialize)]
#[allow(dead_code)]
pub struct ProviderListResponse {
    pub all: Vec<ProviderInfo>,
    pub default: HashMap<String, String>,
    pub connected: Vec<String>,
}

/// LSP server status.
#[derive(Debug, Deserialize, Clone)]
pub struct LspStatus {
    pub name: String,
    pub root: String,
    pub status: String,
}

/// Formatter status.
#[derive(Debug, Deserialize, Clone)]
pub struct FormatterStatus {
    pub name: String,
    pub extensions: Vec<String>,
    pub enabled: bool,
}

#[derive(Debug, Serialize)]
struct PromptRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    model: Option<ModelSpec>,
    #[serde(skip_serializing_if = "Option::is_none")]
    agent: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    variant: Option<String>,
    parts: Vec<TextPartInput>,
}

#[derive(Debug, Serialize, Clone)]
pub struct ModelSpec {
    #[serde(rename = "providerID")]
    pub provider_id: String,
    #[serde(rename = "modelID")]
    pub model_id: String,
}

#[derive(Debug, Serialize)]
struct TextPartInput {
    r#type: &'static str,
    text: String,
}

#[derive(Debug, Clone)]
pub enum ControlEvent {
    Idle,
    AuthRequired { message: String },
    SessionError { message: String },
    Disconnected,
}

pub async fn run_session(
    config: RunConfig,
    log_writer: LogWriter,
    cancel: CancellationToken,
) -> Result<(), ExecutorError> {
    let client = reqwest::Client::builder()
        .default_headers(build_default_headers(
            &config.directory,
            &config.server_password,
        ))
        .build()
        .map_err(|err| ExecutorError::Io(io::Error::other(err)))?;

    run_session_inner(config, log_writer, client, cancel).await
}

pub(super) async fn discover_commands(
    server: &OpencodeServer,
    directory: &Path,
) -> Result<Vec<CommandInfo>, ExecutorError> {
    let directory = directory.to_string_lossy();
    let client = reqwest::Client::builder()
        .default_headers(build_default_headers(&directory, &server.server_password))
        .build()
        .map_err(|err| ExecutorError::Io(io::Error::other(err)))?;

    wait_for_health(&client, &server.base_url).await?;
    list_commands(&client, &server.base_url, &directory).await
}

pub async fn run_slash_command(
    config: RunConfig,
    log_writer: LogWriter,
    command: slash_commands::OpencodeSlashCommand,
    cancel: CancellationToken,
) -> Result<(), ExecutorError> {
    let client = reqwest::Client::builder()
        .default_headers(build_default_headers(
            &config.directory,
            &config.server_password,
        ))
        .build()
        .map_err(|err| ExecutorError::Io(io::Error::other(err)))?;

    slash_commands::execute(config, command, log_writer, client, cancel.clone()).await
}

async fn run_session_inner(
    config: RunConfig,
    log_writer: LogWriter,
    client: reqwest::Client,
    cancel: CancellationToken,
) -> Result<(), ExecutorError> {
    tokio::select! {
        _ = cancel.cancelled() => return Ok(()),
        res = wait_for_health(&client, &config.base_url) => res?,
    }

    let session_id = match config.resume_session_id.as_deref() {
        Some(existing) => {
            tokio::select! {
                _ = cancel.cancelled() => return Ok(()),
                res = fork_session(&client, &config.base_url, &config.directory, existing) => res?,
            }
        }
        None => tokio::select! {
            _ = cancel.cancelled() => return Ok(()),
            res = create_session(&client, &config.base_url, &config.directory) => res?,
        },
    };

    log_writer
        .log_event(&OpencodeExecutorEvent::SessionStart {
            session_id: session_id.clone(),
        })
        .await?;

    let model = config.model.as_deref().and_then(parse_model);

    let (control_tx, mut control_rx) = mpsc::unbounded_channel::<ControlEvent>();

    let event_resp = tokio::select! {
        _ = cancel.cancelled() => return Ok(()),
        res = connect_event_stream(&client, &config.base_url, &config.directory, None) => res?,
    };
    let event_handle = tokio::spawn(spawn_event_listener(
        EventListenerConfig {
            client: client.clone(),
            base_url: config.base_url.clone(),
            directory: config.directory.clone(),
            session_id: session_id.clone(),
            log_writer: log_writer.clone(),
            approvals: config.approvals.clone(),
            auto_approve: config.auto_approve,
            control_tx,
            models_cache_key: config.models_cache_key.clone(),
            cancel: cancel.clone(),
        },
        event_resp,
    ));

    let prompt_fut = Box::pin(prompt(
        &client,
        &config.base_url,
        &config.directory,
        &session_id,
        &config.prompt,
        model.clone(),
        config.model_variant.clone(),
        config.agent.clone(),
    ));
    let prompt_result = run_request_with_control(prompt_fut, &mut control_rx, cancel.clone()).await;

    if cancel.is_cancelled() {
        send_abort(&client, &config.base_url, &config.directory, &session_id).await;
        event_handle.abort();
        return Ok(());
    }

    if let Err(err) = prompt_result {
        event_handle.abort();
        return Err(err);
    }

    // Handle commit reminder if enabled
    if config.commit_reminder
        && !cancel.is_cancelled()
        && let status = config.repo_context.check_uncommitted_changes().await
        && !status.is_empty()
    {
        let reminder_prompt = format!("{}\n{}", config.commit_reminder_prompt, status);
        tracing::debug!("Sending commit reminder prompt to OpenCode session");

        // Log as system message so it's visible in the UI (user_message gets filtered out)
        let _ = log_writer
            .log_event(&OpencodeExecutorEvent::SystemMessage {
                content: reminder_prompt.clone(),
            })
            .await;

        let reminder_fut = Box::pin(prompt(
            &client,
            &config.base_url,
            &config.directory,
            &session_id,
            &reminder_prompt,
            model,
            config.model_variant.clone(),
            config.agent.clone(),
        ));
        let reminder_result =
            run_request_with_control(reminder_fut, &mut control_rx, cancel.clone()).await;

        if let Err(e) = reminder_result {
            // Log but don't fail the session on commit reminder errors
            tracing::warn!("Commit reminder prompt failed: {e}");
        }
    }

    if cancel.is_cancelled() {
        send_abort(&client, &config.base_url, &config.directory, &session_id).await;
    }

    event_handle.abort();

    log_writer.log_event(&OpencodeExecutorEvent::Done).await?;

    Ok(())
}

fn build_default_headers(directory: &str, password: &str) -> HeaderMap {
    let mut headers = HeaderMap::new();
    if let Ok(value) = HeaderValue::from_str(directory) {
        headers.insert("x-opencode-directory", value);
    }
    let credentials = BASE64.encode(format!("opencode:{password}"));
    if let Ok(value) = HeaderValue::from_str(&format!("Basic {credentials}")) {
        headers.insert(AUTHORIZATION, value);
    }
    headers
}

fn append_session_error(session_error: &mut Option<String>, message: String) {
    match session_error {
        Some(existing) => {
            existing.push('\n');
            existing.push_str(&message);
        }
        None => *session_error = Some(message),
    }
}

pub async fn run_request_with_control<F>(
    mut request_fut: F,
    control_rx: &mut mpsc::UnboundedReceiver<ControlEvent>,
    cancel: CancellationToken,
) -> Result<(), ExecutorError>
where
    F: Future<Output = Result<(), ExecutorError>> + Unpin,
{
    let mut idle_seen = false;
    let mut session_error: Option<String> = None;

    let request_result = loop {
        tokio::select! {
            _ = cancel.cancelled() => return Ok(()),
            res = &mut request_fut => break res,
            event = control_rx.recv() => match event {
                Some(ControlEvent::AuthRequired { message }) => return Err(ExecutorError::AuthRequired(message)),
                Some(ControlEvent::SessionError { message }) => append_session_error(&mut session_error, message),
                Some(ControlEvent::Disconnected) if !cancel.is_cancelled() => {
                    return Err(ExecutorError::Io(io::Error::other("OpenCode event stream disconnected while request was running")));
                }
                Some(ControlEvent::Disconnected) => return Ok(()),
                Some(ControlEvent::Idle) => idle_seen = true,
                None => {}
            }
        }
    };

    if let Err(err) = request_result {
        if cancel.is_cancelled() {
            return Ok(());
        }
        return Err(err);
    }

    if !idle_seen {
        // The OpenCode server streams events independently; wait for `session.idle` so we capture
        // tail updates reliably (e.g. final tool completion events).
        loop {
            tokio::select! {
                _ = cancel.cancelled() => return Ok(()),
                event = control_rx.recv() => match event {
                    Some(ControlEvent::Idle) | None => break,
                    Some(ControlEvent::AuthRequired { message }) => return Err(ExecutorError::AuthRequired(message)),
                    Some(ControlEvent::SessionError { message }) => append_session_error(&mut session_error, message),
                    Some(ControlEvent::Disconnected) if !cancel.is_cancelled() => {
                        return Err(ExecutorError::Io(io::Error::other(
                            "OpenCode event stream disconnected while waiting for session to go idle",
                        )));
                    }
                    Some(ControlEvent::Disconnected) => return Ok(()),
                }
            }
        }
    }

    if let Some(message) = session_error {
        if cancel.is_cancelled() {
            return Ok(());
        }
        return Err(ExecutorError::Io(io::Error::other(message)));
    }

    Ok(())
}

pub async fn wait_for_health(
    client: &reqwest::Client,
    base_url: &str,
) -> Result<(), ExecutorError> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    let mut last_err: Option<String> = None;

    loop {
        if tokio::time::Instant::now() > deadline {
            return Err(ExecutorError::Io(io::Error::other(format!(
                "Timed out waiting for OpenCode server health: {}",
                last_err.unwrap_or_else(|| "unknown error".to_string())
            ))));
        }

        let resp = client.get(format!("{base_url}/global/health")).send().await;
        match resp {
            Ok(resp) => {
                if !resp.status().is_success() {
                    last_err = Some(format!("HTTP {}", resp.status()));
                } else if let Ok(body) = resp.json::<HealthResponse>().await {
                    if body.healthy {
                        return Ok(());
                    }
                    last_err = Some(format!("unhealthy server (version {})", body.version));
                } else {
                    last_err = Some("failed to parse health response".to_string());
                }
            }
            Err(err) => {
                last_err = Some(err.to_string());
            }
        }

        tokio::time::sleep(Duration::from_millis(150)).await;
    }
}

pub async fn create_session(
    client: &reqwest::Client,
    base_url: &str,
    directory: &str,
) -> Result<String, ExecutorError> {
    let resp = client
        .post(format!("{base_url}/session"))
        .query(&[("directory", directory)])
        .json(&serde_json::json!({}))
        .send()
        .await
        .map_err(|err| ExecutorError::Io(io::Error::other(err)))?;

    if !resp.status().is_success() {
        return Err(ExecutorError::Io(io::Error::other(format!(
            "OpenCode session.create failed: HTTP {}",
            resp.status()
        ))));
    }

    let session = resp
        .json::<SessionResponse>()
        .await
        .map_err(|err| ExecutorError::Io(io::Error::other(err)))?;
    Ok(session.id)
}

pub async fn fork_session(
    client: &reqwest::Client,
    base_url: &str,
    directory: &str,
    session_id: &str,
) -> Result<String, ExecutorError> {
    let resp = client
        .post(format!("{base_url}/session/{session_id}/fork"))
        .query(&[("directory", directory)])
        .json(&serde_json::json!({}))
        .send()
        .await
        .map_err(|err| ExecutorError::Io(io::Error::other(err)))?;

    if !resp.status().is_success() {
        return Err(ExecutorError::Io(io::Error::other(format!(
            "OpenCode session.fork failed: HTTP {}",
            resp.status()
        ))));
    }

    let session = resp
        .json::<SessionResponse>()
        .await
        .map_err(|err| ExecutorError::Io(io::Error::other(err)))?;
    Ok(session.id)
}

/// Best-effort explanation of why a model request may have failed, based on the providers the
/// OpenCode server actually has connected. Returns `None` when the model looks usable (or when the
/// provider list can't be fetched), so callers keep their original error text.
async fn describe_model_availability(
    client: &reqwest::Client,
    base_url: &str,
    directory: &str,
    model: &ModelSpec,
) -> Option<String> {
    let resp = client
        .get(format!("{base_url}/provider"))
        .query(&[("directory", directory)])
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let providers = resp.json::<ProviderListResponse>().await.ok()?;

    let known = providers.all.iter().find(|p| p.id == model.provider_id);
    let connected = providers.connected.contains(&model.provider_id);
    let mut connected_ids = providers.connected.clone();
    connected_ids.sort();
    let connected_list = if connected_ids.is_empty() {
        "none".to_string()
    } else {
        connected_ids.join(", ")
    };

    match known {
        None => Some(format!(
            "Provider '{}' is unknown to this OpenCode server (connected providers: {connected_list}).",
            model.provider_id
        )),
        Some(_) if !connected => Some(format!(
            "Provider '{}' is not authenticated in this OpenCode server (connected providers: \
             {connected_list}). Run `opencode auth login` for it, or check that the credentials \
             OpenCode stores are readable by Loop Rodeo.",
            model.provider_id
        )),
        Some(provider) if !provider.models.contains_key(&model.model_id) => Some(format!(
            "Provider '{}' does not expose model '{}'.",
            model.provider_id, model.model_id
        )),
        Some(_) => None,
    }
}

#[allow(clippy::too_many_arguments)]
async fn prompt(
    client: &reqwest::Client,
    base_url: &str,
    directory: &str,
    session_id: &str,
    prompt: &str,
    model: Option<ModelSpec>,
    model_variant: Option<String>,
    agent: Option<String>,
) -> Result<(), ExecutorError> {
    let requested_model = model.clone();
    let req = PromptRequest {
        model,
        agent,
        variant: model_variant,
        parts: vec![TextPartInput {
            r#type: "text",
            text: prompt.to_string(),
        }],
    };

    let resp = client
        .post(format!("{base_url}/session/{session_id}/message"))
        .query(&[("directory", directory)])
        .json(&req)
        .send()
        .await
        .map_err(|err| ExecutorError::Io(io::Error::other(err)))?;

    let status = resp.status();
    let body = resp
        .text()
        .await
        .map_err(|err| ExecutorError::Io(io::Error::other(err)))?;

    // The OpenCode server uses streaming responses and may set the HTTP status early; validate
    // success using the response body shape as well.
    if !status.is_success() {
        return Err(ExecutorError::Io(io::Error::other(format!(
            "OpenCode session.prompt failed: HTTP {status} {body}"
        ))));
    }

    let trimmed = body.trim();
    if trimmed.is_empty() {
        // An empty body means the server threw before writing a response (the actual stack trace
        // goes to its stderr). The most common cause is a model whose provider isn't available in
        // the pinned OpenCode server, so add that diagnostic when we can.
        let hint = match requested_model {
            Some(model) => describe_model_availability(client, base_url, directory, &model).await,
            None => None,
        };
        return Err(ExecutorError::Io(io::Error::other(match hint {
            Some(hint) => format!("OpenCode session.prompt returned empty response body. {hint}"),
            None => "OpenCode session.prompt returned empty response body".to_string(),
        })));
    }

    let parsed: Value =
        serde_json::from_str(trimmed).map_err(|err| ExecutorError::Io(io::Error::other(err)))?;

    // Success response: { info, parts }
    if parsed.get("info").is_some() && parsed.get("parts").is_some() {
        return Ok(());
    }

    // Error response: { name, data }
    if let Some(name) = parsed.get("name").and_then(Value::as_str) {
        let message = parsed
            .pointer("/data/message")
            .and_then(Value::as_str)
            .unwrap_or(trimmed);
        return Err(ExecutorError::Io(io::Error::other(format!(
            "OpenCode session.prompt failed: {name}: {message}"
        ))));
    }

    Err(ExecutorError::Io(io::Error::other(format!(
        "OpenCode session.prompt returned unexpected response: {trimmed}"
    ))))
}

#[derive(Debug, Serialize)]
struct SessionCommandRequest {
    command: String,
    arguments: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    agent: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    variant: Option<String>,
}

#[allow(clippy::too_many_arguments)]
pub async fn session_command(
    client: &reqwest::Client,
    base_url: &str,
    directory: &str,
    session_id: &str,
    command: String,
    arguments: String,
    agent: Option<String>,
    model: Option<String>,
    model_variant: Option<String>,
) -> Result<(), ExecutorError> {
    let req = SessionCommandRequest {
        command,
        arguments,
        agent,
        model,
        variant: model_variant,
    };

    let resp = client
        .post(format!("{base_url}/session/{session_id}/command"))
        .query(&[("directory", directory)])
        .json(&req)
        .send()
        .await
        .map_err(|err| ExecutorError::Io(io::Error::other(err)))?;

    let status = resp.status();
    let body = resp
        .text()
        .await
        .map_err(|err| ExecutorError::Io(io::Error::other(err)))?;

    if !status.is_success() {
        return Err(ExecutorError::Io(io::Error::other(format!(
            "OpenCode session.command failed: HTTP {status} {body}"
        ))));
    }

    let trimmed = body.trim();
    if trimmed.is_empty() {
        return Err(ExecutorError::Io(io::Error::other(
            "OpenCode session.command returned empty response body",
        )));
    }

    let parsed: Value =
        serde_json::from_str(trimmed).map_err(|err| ExecutorError::Io(io::Error::other(err)))?;

    if parsed.get("info").is_some() && parsed.get("parts").is_some() {
        return Ok(());
    }

    if let Some(name) = parsed.get("name").and_then(Value::as_str) {
        let message = parsed
            .pointer("/data/message")
            .and_then(Value::as_str)
            .unwrap_or(trimmed);
        return Err(ExecutorError::Io(io::Error::other(format!(
            "OpenCode session.command failed: {name}: {message}"
        ))));
    }

    Err(ExecutorError::Io(io::Error::other(format!(
        "OpenCode session.command returned unexpected response: {trimmed}"
    ))))
}

#[derive(Debug, Serialize)]
struct SummarizeRequest {
    #[serde(rename = "providerID")]
    provider_id: String,
    #[serde(rename = "modelID")]
    model_id: String,
    auto: bool,
}

pub async fn session_summarize(
    client: &reqwest::Client,
    base_url: &str,
    directory: &str,
    session_id: &str,
    model: ModelSpec,
) -> Result<(), ExecutorError> {
    let req = SummarizeRequest {
        provider_id: model.provider_id,
        model_id: model.model_id,
        auto: false,
    };

    let resp = client
        .post(format!("{base_url}/session/{session_id}/summarize"))
        .query(&[("directory", directory)])
        .json(&req)
        .send()
        .await
        .map_err(|err| ExecutorError::Io(io::Error::other(err)))?;

    if !resp.status().is_success() {
        return Err(build_response_error(resp, "session.summarize").await);
    }

    let _ = resp
        .json::<bool>()
        .await
        .map_err(|err| ExecutorError::Io(io::Error::other(err)))?;
    Ok(())
}

pub async fn list_commands(
    client: &reqwest::Client,
    base_url: &str,
    directory: &str,
) -> Result<Vec<CommandInfo>, ExecutorError> {
    let resp = client
        .get(format!("{base_url}/command"))
        .query(&[("directory", directory)])
        .send()
        .await
        .map_err(|err| ExecutorError::Io(io::Error::other(err)))?;

    if !resp.status().is_success() {
        return Err(build_response_error(resp, "command.list").await);
    }

    resp.json::<Vec<CommandInfo>>()
        .await
        .map_err(|err| ExecutorError::Io(io::Error::other(err)))
}

pub async fn list_agents(
    client: &reqwest::Client,
    base_url: &str,
    directory: &str,
) -> Result<Vec<AgentInfo>, ExecutorError> {
    let resp = client
        .get(format!("{base_url}/agent"))
        .query(&[("directory", directory)])
        .send()
        .await
        .map_err(|err| ExecutorError::Io(io::Error::other(err)))?;

    if !resp.status().is_success() {
        return Err(build_response_error(resp, "agent.list").await);
    }

    resp.json::<Vec<AgentInfo>>()
        .await
        .map_err(|err| ExecutorError::Io(io::Error::other(err)))
}

pub async fn config_get(
    client: &reqwest::Client,
    base_url: &str,
    directory: &str,
) -> Result<ConfigResponse, ExecutorError> {
    let resp = client
        .get(format!("{base_url}/config"))
        .query(&[("directory", directory)])
        .send()
        .await
        .map_err(|err| ExecutorError::Io(io::Error::other(err)))?;

    if !resp.status().is_success() {
        return Err(build_response_error(resp, "config.get").await);
    }

    resp.json::<ConfigResponse>()
        .await
        .map_err(|err| ExecutorError::Io(io::Error::other(err)))
}

pub async fn list_config_providers(
    client: &reqwest::Client,
    base_url: &str,
    directory: &str,
) -> Result<ConfigProvidersResponse, ExecutorError> {
    let resp = client
        .get(format!("{base_url}/config/providers"))
        .query(&[("directory", directory)])
        .send()
        .await
        .map_err(|err| ExecutorError::Io(io::Error::other(err)))?;

    if !resp.status().is_success() {
        return Err(build_response_error(resp, "config.providers").await);
    }

    resp.json::<ConfigProvidersResponse>()
        .await
        .map_err(|err| ExecutorError::Io(io::Error::other(err)))
}

pub async fn list_providers(
    client: &reqwest::Client,
    base_url: &str,
    directory: &str,
) -> Result<ProviderListResponse, ExecutorError> {
    let resp = client
        .get(format!("{base_url}/provider"))
        .query(&[("directory", directory)])
        .send()
        .await
        .map_err(|err| ExecutorError::Io(io::Error::other(err)))?;

    if !resp.status().is_success() {
        return Err(build_response_error(resp, "provider.list").await);
    }

    resp.json::<ProviderListResponse>()
        .await
        .map_err(|err| ExecutorError::Io(io::Error::other(err)))
}

pub async fn mcp_status(
    client: &reqwest::Client,
    base_url: &str,
    directory: &str,
) -> Result<HashMap<String, Value>, ExecutorError> {
    let resp = client
        .get(format!("{base_url}/mcp"))
        .query(&[("directory", directory)])
        .send()
        .await
        .map_err(|err| ExecutorError::Io(io::Error::other(err)))?;

    if !resp.status().is_success() {
        return Err(build_response_error(resp, "mcp.status").await);
    }

    resp.json::<HashMap<String, Value>>()
        .await
        .map_err(|err| ExecutorError::Io(io::Error::other(err)))
}

pub async fn lsp_status(
    client: &reqwest::Client,
    base_url: &str,
    directory: &str,
) -> Result<Vec<LspStatus>, ExecutorError> {
    let resp = client
        .get(format!("{base_url}/lsp"))
        .query(&[("directory", directory)])
        .send()
        .await
        .map_err(|err| ExecutorError::Io(io::Error::other(err)))?;

    if !resp.status().is_success() {
        return Err(build_response_error(resp, "lsp.status").await);
    }

    resp.json::<Vec<LspStatus>>()
        .await
        .map_err(|err| ExecutorError::Io(io::Error::other(err)))
}

pub async fn formatter_status(
    client: &reqwest::Client,
    base_url: &str,
    directory: &str,
) -> Result<Vec<FormatterStatus>, ExecutorError> {
    let resp = client
        .get(format!("{base_url}/formatter"))
        .query(&[("directory", directory)])
        .send()
        .await
        .map_err(|err| ExecutorError::Io(io::Error::other(err)))?;

    if !resp.status().is_success() {
        return Err(build_response_error(resp, "formatter.status").await);
    }

    resp.json::<Vec<FormatterStatus>>()
        .await
        .map_err(|err| ExecutorError::Io(io::Error::other(err)))
}

async fn build_response_error(resp: reqwest::Response, context: &str) -> ExecutorError {
    let status = resp.status();
    let body = resp
        .text()
        .await
        .unwrap_or_else(|_| "<failed to read response body>".to_string());
    ExecutorError::Io(io::Error::other(format!(
        "OpenCode {context} failed: HTTP {status} {body}"
    )))
}

pub async fn send_abort(
    client: &reqwest::Client,
    base_url: &str,
    directory: &str,
    session_id: &str,
) {
    let request = client
        .post(format!("{base_url}/session/{session_id}/abort"))
        .query(&[("directory", directory)]);

    let _ = tokio::time::timeout(Duration::from_millis(800), async move {
        let resp = request.send().await;
        if let Ok(resp) = resp {
            // Drain body
            let _ = resp.bytes().await;
        }
    })
    .await;
}

fn parse_model(model: &str) -> Option<ModelSpec> {
    let (provider_id, model_id) = match model.split_once('/') {
        Some((provider, rest)) => (provider.to_string(), rest.to_string()),
        None => (model.to_string(), String::new()),
    };

    Some(ModelSpec {
        provider_id,
        model_id,
    })
}

fn parse_model_strict(model: &str) -> Option<ModelSpec> {
    let (provider_id, model_id) = model.split_once('/')?;
    let model_id = model_id.trim();
    if model_id.is_empty() {
        return None;
    }
    Some(ModelSpec {
        provider_id: provider_id.to_string(),
        model_id: model_id.to_string(),
    })
}

pub async fn resolve_compaction_model(
    client: &reqwest::Client,
    base_url: &str,
    directory: &str,
    configured_model: Option<&str>,
) -> Result<ModelSpec, ExecutorError> {
    if let Some(model) = configured_model.and_then(parse_model_strict) {
        return Ok(model);
    }

    let config = config_get(client, base_url, directory).await?;
    if let Some(model) = config.model.as_deref().and_then(parse_model_strict) {
        return Ok(model);
    }

    let providers = list_config_providers(client, base_url, directory).await?;
    let mut provider_ids: Vec<_> = providers.default.keys().cloned().collect();
    provider_ids.sort();

    if let Some(provider_id) = provider_ids.first()
        && let Some(model_id) = providers.default.get(provider_id)
    {
        return Ok(ModelSpec {
            provider_id: provider_id.clone(),
            model_id: model_id.clone(),
        });
    }

    if let Some(provider) = providers.providers.first()
        && let Some((model_id, _)) = provider.models.iter().next()
    {
        return Ok(ModelSpec {
            provider_id: provider.id.clone(),
            model_id: model_id.clone(),
        });
    }

    Err(ExecutorError::Io(io::Error::other(
        "OpenCode compaction requires a configured model",
    )))
}

pub async fn connect_event_stream(
    client: &reqwest::Client,
    base_url: &str,
    directory: &str,
    last_event_id: Option<&str>,
) -> Result<reqwest::Response, ExecutorError> {
    let mut req = client
        .get(format!("{base_url}/event"))
        .header(reqwest::header::ACCEPT, "text/event-stream")
        .query(&[("directory", directory)]);

    if let Some(last_event_id) = last_event_id {
        req = req.header("Last-Event-ID", last_event_id);
    }

    let resp = req
        .send()
        .await
        .map_err(|err| ExecutorError::Io(io::Error::other(err)))?;

    if !resp.status().is_success() {
        let status = resp.status();
        let body = resp
            .text()
            .await
            .unwrap_or_else(|_| "<failed to read response body>".to_string());
        return Err(ExecutorError::Io(io::Error::other(format!(
            "OpenCode event stream failed: HTTP {status} {body}"
        ))));
    }

    Ok(resp)
}

pub struct EventListenerConfig {
    pub client: reqwest::Client,
    pub base_url: String,
    pub directory: String,
    pub session_id: String,
    pub log_writer: LogWriter,
    pub approvals: Option<Arc<dyn ExecutorApprovalService>>,
    pub auto_approve: bool,
    pub control_tx: mpsc::UnboundedSender<ControlEvent>,
    pub models_cache_key: String,
    pub cancel: CancellationToken,
}

pub async fn spawn_event_listener(config: EventListenerConfig, initial_resp: reqwest::Response) {
    let EventListenerConfig {
        client,
        base_url,
        directory,
        session_id,
        log_writer,
        approvals,
        auto_approve,
        control_tx,
        models_cache_key,
        cancel,
    } = config;

    let mut seen_permissions: HashSet<String> = HashSet::new();
    let mut last_event_id: Option<String> = None;
    let mut base_retry_delay = Duration::from_millis(3000);
    let mut attempt: u32 = 0;
    let max_attempts: u32 = 20;
    let mut resp: Option<reqwest::Response> = Some(initial_resp);

    loop {
        let current_resp = match resp.take() {
            Some(r) => {
                attempt = 0;
                r
            }
            None => {
                match connect_event_stream(&client, &base_url, &directory, last_event_id.as_deref())
                    .await
                {
                    Ok(r) => {
                        attempt = 0;
                        r
                    }
                    Err(err) => {
                        let _ = log_writer
                            .log_error(format!("OpenCode event stream reconnect failed: {err}"))
                            .await;
                        attempt += 1;
                        if attempt >= max_attempts {
                            let _ = control_tx.send(ControlEvent::Disconnected);
                            return;
                        }

                        tokio::time::sleep(exponential_backoff(base_retry_delay, attempt)).await;
                        continue;
                    }
                }
            }
        };

        let outcome = process_event_stream(
            EventStreamContext {
                seen_permissions: &mut seen_permissions,
                client: &client,
                base_url: &base_url,
                directory: &directory,
                session_id: &session_id,
                log_writer: &log_writer,
                approvals: approvals.clone(),
                auto_approve,
                control_tx: &control_tx,
                base_retry_delay: &mut base_retry_delay,
                last_event_id: &mut last_event_id,
                models_cache_key: &models_cache_key,
                cancel: cancel.clone(),
            },
            current_resp,
        )
        .await;

        match outcome {
            Ok(EventStreamOutcome::Idle) => {
                // Keep listening - there may be more prompts (e.g., commit reminder)
                // The task will be aborted by event_handle.abort() when done
                resp = None;
                continue;
            }
            Ok(EventStreamOutcome::Terminal) => return,
            Ok(EventStreamOutcome::Disconnected) | Err(_) => {
                attempt += 1;
                if attempt >= max_attempts {
                    let _ = control_tx.send(ControlEvent::Disconnected);
                    return;
                }
            }
        }

        tokio::time::sleep(exponential_backoff(base_retry_delay, attempt)).await;
        resp = None;
    }
}

fn exponential_backoff(base: Duration, attempt: u32) -> Duration {
    let exp = attempt.saturating_sub(1).min(10);
    let mult = 1u32 << exp;
    base.checked_mul(mult)
        .unwrap_or(Duration::from_secs(30))
        .min(Duration::from_secs(30))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EventStreamOutcome {
    Idle,
    Terminal,
    Disconnected,
}

pub(super) struct EventStreamContext<'a> {
    seen_permissions: &'a mut HashSet<String>,
    pub client: &'a reqwest::Client,
    pub base_url: &'a str,
    pub directory: &'a str,
    pub session_id: &'a str,
    pub log_writer: &'a LogWriter,
    approvals: Option<Arc<dyn ExecutorApprovalService>>,
    auto_approve: bool,
    control_tx: &'a mpsc::UnboundedSender<ControlEvent>,
    base_retry_delay: &'a mut Duration,
    last_event_id: &'a mut Option<String>,
    /// Cache key for model context windows, derived from config that affects available models.
    pub models_cache_key: &'a str,
    cancel: CancellationToken,
}

async fn process_event_stream(
    ctx: EventStreamContext<'_>,
    resp: reqwest::Response,
) -> Result<EventStreamOutcome, ExecutorError> {
    let mut stream = resp.bytes_stream().eventsource();

    loop {
        let evt = tokio::select! {
            _ = ctx.cancel.cancelled() => {
                return Ok(EventStreamOutcome::Terminal);
            }
            evt = stream.next() => {
                match evt {
                    Some(evt) => evt,
                    None => break,
                }
            }
        };
        let evt = evt.map_err(|err| ExecutorError::Io(io::Error::other(err)))?;

        if !evt.id.trim().is_empty() {
            *ctx.last_event_id = Some(evt.id.trim().to_string());
        }
        if let Some(retry) = evt.retry {
            *ctx.base_retry_delay = retry;
        }

        let trimmed = evt.data.trim();
        if trimmed.is_empty() {
            continue;
        }

        let Ok(data) = serde_json::from_str::<Value>(trimmed) else {
            let _ = ctx
                .log_writer
                .log_error(format!(
                    "OpenCode event stream delivered non-JSON event payload: {trimmed}"
                ))
                .await;
            continue;
        };

        let Some(event_type) = data.get("type").and_then(Value::as_str) else {
            continue;
        };

        if !event_matches_session(event_type, &data, ctx.session_id) {
            continue;
        }

        let _ = ctx
            .log_writer
            .log_event(&OpencodeExecutorEvent::SdkEvent {
                event: data.clone(),
            })
            .await;

        match event_type {
            "message.updated" => {
                maybe_emit_token_usage(&ctx, &data).await;
            }
            "session.idle" => {
                let _ = ctx.control_tx.send(ControlEvent::Idle);
                return Ok(EventStreamOutcome::Idle);
            }
            "session.error" => {
                let error_type = data
                    .pointer("/properties/error/name")
                    .or_else(|| data.pointer("/properties/error/type"))
                    .and_then(Value::as_str)
                    .unwrap_or("unknown");
                let message = data
                    .pointer("/properties/error/data/message")
                    .or_else(|| data.pointer("/properties/error/message"))
                    .and_then(Value::as_str)
                    .unwrap_or("OpenCode session error")
                    .to_string();

                if error_type == "ProviderAuthError" {
                    let _ = ctx.control_tx.send(ControlEvent::AuthRequired { message });
                    return Ok(EventStreamOutcome::Terminal);
                }

                let _ = ctx.control_tx.send(ControlEvent::SessionError { message });
            }
            "question.asked" => {
                let request_id = data
                    .pointer("/properties/id")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                if request_id.is_empty() || !ctx.seen_permissions.insert(request_id.clone()) {
                    continue;
                }

                let questions = data
                    .pointer("/properties/questions")
                    .map(parse_opencode_questions)
                    .unwrap_or_default();
                let tool_call_id = data
                    .pointer("/properties/tool/callID")
                    .and_then(Value::as_str)
                    .filter(|id| !id.is_empty())
                    .unwrap_or(&request_id)
                    .to_string();

                let approvals = ctx.approvals.clone();
                let client = ctx.client.clone();
                let base_url = ctx.base_url.to_string();
                let directory = ctx.directory.to_string();
                let cancel = ctx.cancel.clone();

                tokio::spawn(async move {
                    if questions.is_empty() {
                        reply_opencode_question(&client, &base_url, &directory, &request_id, None)
                            .await;
                        return;
                    }

                    let status =
                        match request_user_question(approvals, &questions, &tool_call_id, cancel)
                            .await
                        {
                            Ok(status) => status,
                            Err(ExecutorApprovalError::Cancelled) => {
                                reply_opencode_question(
                                    &client,
                                    &base_url,
                                    &directory,
                                    &request_id,
                                    None,
                                )
                                .await;
                                return;
                            }
                            Err(err) => {
                                tracing::error!(
                                    "OpenCode question failed for request_id={request_id}: {err}"
                                );
                                reply_opencode_question(
                                    &client,
                                    &base_url,
                                    &directory,
                                    &request_id,
                                    None,
                                )
                                .await;
                                return;
                            }
                        };

                    reply_opencode_question(
                        &client,
                        &base_url,
                        &directory,
                        &request_id,
                        opencode_question_answers(&questions, &status),
                    )
                    .await;
                });
            }
            "permission.asked" => {
                let request_id = data
                    .pointer("/properties/id")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();

                if request_id.is_empty() || !ctx.seen_permissions.insert(request_id.clone()) {
                    continue;
                }

                let tool_call_id = data
                    .pointer("/properties/tool/callID")
                    .and_then(Value::as_str)
                    .unwrap_or(&request_id)
                    .to_string();

                let permission = data
                    .pointer("/properties/permission")
                    .and_then(Value::as_str)
                    .unwrap_or("tool")
                    .to_string();

                let tool_input = data
                    .get("properties")
                    .cloned()
                    .unwrap_or_else(|| serde_json::json!({}));

                let approvals = ctx.approvals.clone();
                let client = ctx.client.clone();
                let base_url = ctx.base_url.to_string();
                let directory = ctx.directory.to_string();
                let log_writer = ctx.log_writer.clone();
                let auto_approve = ctx.auto_approve;
                let cancel = ctx.cancel.clone();

                // OpenCode's own question tool cannot be answered: it has no
                // channel for carrying the answer back. Rather than leaving the
                // agent with a bare refusal, point it at the MCP tool that does
                // reach the user. Replying here, instead of raising an approval,
                // keeps the question out of the approve/deny UI - a question is
                // not a permission request.
                if permission == OPENCODE_QUESTION_PERMISSION {
                    let payload = serde_json::json!({
                        "reply": "reject",
                        "message": QUESTION_REDIRECT_MESSAGE,
                    });
                    let _ = client
                        .post(format!("{base_url}/permission/{request_id}/reply"))
                        .query(&[("directory", directory.as_str())])
                        .json(&payload)
                        .send()
                        .await;
                    continue;
                }

                tokio::spawn(async move {
                    let status = match request_permission_approval(
                        auto_approve,
                        approvals,
                        &permission,
                        tool_input,
                        &tool_call_id,
                        cancel,
                    )
                    .await
                    {
                        Ok(status) => status,
                        Err(ExecutorApprovalError::Cancelled) => {
                            tracing::debug!(
                                "OpenCode approval cancelled for tool_call_id={}",
                                tool_call_id
                            );
                            return;
                        }
                        Err(err) => {
                            tracing::error!(
                                "OpenCode approval failed for tool_call_id={}: {err}",
                                tool_call_id
                            );
                            return;
                        }
                    };

                    let _ = log_writer
                        .log_event(&OpencodeExecutorEvent::ApprovalResponse {
                            tool_call_id: tool_call_id.clone(),
                            status: status.clone(),
                        })
                        .await;

                    // OpenCode's question tool is not wired to this channel yet; if an
                    // answer arrives, return it as the rejection message so the text
                    // still reaches the agent.
                    let answer = status.answer_text();
                    let (reply, message) = match status {
                        ApprovalStatus::Answered { .. } => ("reject", answer),
                        ApprovalStatus::Approved => ("once", None),
                        ApprovalStatus::Denied { reason } => {
                            let msg = reason
                                .unwrap_or_else(|| "User denied this tool use request".to_string())
                                .trim()
                                .to_string();
                            let msg = if msg.is_empty() {
                                "User denied this tool use request".to_string()
                            } else {
                                msg
                            };
                            ("reject", Some(msg))
                        }
                        ApprovalStatus::TimedOut => (
                            "reject",
                            Some(
                                "Approval request timed out; proceed without using this tool call."
                                    .to_string(),
                            ),
                        ),
                        ApprovalStatus::Pending => (
                            "reject",
                            Some(
                                "Approval request could not be completed; proceed without using this tool call."
                                    .to_string(),
                            ),
                        ),
                    };

                    // If we reject without a message, OpenCode treats it as a hard stop.
                    // Provide a message so the agent can continue with guidance.
                    let payload = if reply == "reject" {
                        serde_json::json!({ "reply": reply, "message": message.unwrap_or_else(|| "User denied this tool use request".to_string()) })
                    } else {
                        serde_json::json!({ "reply": reply })
                    };

                    let _ = client
                        .post(format!("{base_url}/permission/{request_id}/reply"))
                        .query(&[("directory", directory.as_str())])
                        .json(&payload)
                        .send()
                        .await;
                });
            }
            _ => {}
        }
    }

    Ok(EventStreamOutcome::Disconnected)
}

fn event_matches_session(event_type: &str, event: &Value, session_id: &str) -> bool {
    let extracted = match event_type {
        "message.updated" => event
            .pointer("/properties/info/sessionID")
            .and_then(Value::as_str),
        "message.part.updated" => event
            .pointer("/properties/part/sessionID")
            .and_then(Value::as_str),
        "message.part.delta" => event
            .pointer("/properties/sessionID")
            .and_then(Value::as_str),
        "permission.asked" | "permission.replied" | "question.asked" | "question.replied"
        | "question.rejected" | "session.idle" | "session.error" => event
            .pointer("/properties/sessionID")
            .and_then(Value::as_str),
        _ => event
            .pointer("/properties/sessionID")
            .and_then(Value::as_str)
            .or_else(|| {
                event
                    .pointer("/properties/info/sessionID")
                    .and_then(Value::as_str)
            })
            .or_else(|| {
                event
                    .pointer("/properties/part/sessionID")
                    .and_then(Value::as_str)
            }),
    };

    extracted == Some(session_id)
}

/// Labels OpenCode expects: one array per question, in question order.
/// `None` means the question was not answered and should be rejected.
pub(super) fn opencode_question_answers(
    questions: &[QuestionSpec],
    status: &ApprovalStatus,
) -> Option<Vec<Vec<String>>> {
    let ApprovalStatus::Answered { answers } = status else {
        return None;
    };
    if !status.has_any_answer() {
        return None;
    }
    Some(
        questions
            .iter()
            .enumerate()
            .map(|(idx, spec)| {
                let answer = answers
                    .iter()
                    .find(|a| a.header == spec.header)
                    .or_else(|| answers.get(idx));
                answer.map(answer_labels).unwrap_or_default()
            })
            .collect(),
    )
}

fn answer_labels(answer: &QuestionAnswer) -> Vec<String> {
    let mut labels = answer.selected.clone();
    if let Some(text) = answer
        .free_text
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        && !labels.iter().any(|label| label == text)
    {
        labels.push(text.to_string());
    }
    labels
}

async fn reply_opencode_question(
    client: &reqwest::Client,
    base_url: &str,
    directory: &str,
    request_id: &str,
    answers: Option<Vec<Vec<String>>>,
) {
    let result = if let Some(answers) = answers {
        client
            .post(format!("{base_url}/question/{request_id}/reply"))
            .query(&[("directory", directory)])
            .json(&serde_json::json!({ "answers": answers }))
            .send()
            .await
    } else {
        client
            .post(format!("{base_url}/question/{request_id}/reject"))
            .query(&[("directory", directory)])
            .send()
            .await
    };
    if let Err(err) = result {
        tracing::error!("OpenCode question reply failed for request_id={request_id}: {err}");
    }
}

async fn request_user_question(
    approvals: Option<Arc<dyn ExecutorApprovalService>>,
    questions: &[QuestionSpec],
    tool_call_id: &str,
    cancel: CancellationToken,
) -> Result<ApprovalStatus, ExecutorApprovalError> {
    let Some(approvals) = approvals else {
        return Err(ExecutorApprovalError::ServiceUnavailable);
    };
    approvals
        .request_user_question("question", questions.to_vec(), tool_call_id, cancel)
        .await
}

async fn request_permission_approval(
    auto_approve: bool,
    approvals: Option<Arc<dyn ExecutorApprovalService>>,
    tool_name: &str,
    tool_input: Value,
    tool_call_id: &str,
    cancel: CancellationToken,
) -> Result<ApprovalStatus, ExecutorApprovalError> {
    if auto_approve {
        return Ok(ApprovalStatus::Approved);
    }

    let Some(approvals) = approvals else {
        return Ok(ApprovalStatus::Approved);
    };

    match approvals
        .request_tool_approval(tool_name, tool_input, tool_call_id, cancel)
        .await
    {
        Ok(status) => Ok(status),
        Err(
            ExecutorApprovalError::ServiceUnavailable | ExecutorApprovalError::SessionNotRegistered,
        ) => Ok(ApprovalStatus::Approved),
        Err(err) => Err(err),
    }
}

#[cfg(test)]
mod question_reply_tests {
    use workspace_utils::approvals::{QuestionAnswer, QuestionOption};

    use super::*;

    fn spec(header: &str, multi: bool) -> QuestionSpec {
        QuestionSpec {
            header: header.to_string(),
            question: format!("q {header}"),
            options: vec![QuestionOption {
                label: "A".to_string(),
                description: None,
            }],
            multi_select: multi,
        }
    }

    fn answered(answers: Vec<QuestionAnswer>) -> ApprovalStatus {
        ApprovalStatus::Answered { answers }
    }

    #[test]
    fn single_select_and_free_text_become_label_arrays() {
        let questions = vec![spec("Auth", false), spec("Db", true)];
        let status = answered(vec![
            QuestionAnswer {
                header: "Auth".to_string(),
                selected: vec!["JWT".to_string()],
                free_text: None,
            },
            QuestionAnswer {
                header: "Db".to_string(),
                selected: vec!["Postgres".to_string()],
                free_text: Some("also sqlite".to_string()),
            },
        ]);
        assert_eq!(
            opencode_question_answers(&questions, &status),
            Some(vec![
                vec!["JWT".to_string()],
                vec!["Postgres".to_string(), "also sqlite".to_string()],
            ])
        );
    }

    #[test]
    fn non_answers_are_rejected() {
        let questions = vec![spec("Auth", false)];
        assert_eq!(
            opencode_question_answers(&questions, &ApprovalStatus::Approved),
            None
        );
        assert_eq!(
            opencode_question_answers(&questions, &ApprovalStatus::Denied { reason: None }),
            None
        );
    }

    #[test]
    fn parses_opencode_question_payload() {
        let questions = parse_opencode_questions(&serde_json::json!({
            "questions": [{
                "header": "Auth",
                "question": "Which auth?",
                "multiple": true,
                "options": [{"label": "JWT", "description": "tokens"}]
            }]
        }));
        assert_eq!(questions.len(), 1);
        assert_eq!(questions[0].header, "Auth");
        assert!(questions[0].multi_select);
        assert_eq!(questions[0].options[0].label, "JWT");
    }
}

#[cfg(test)]
mod pure_tests {
    use super::*;

    #[test]
    fn default_headers_carry_directory_and_basic_auth() {
        let headers = build_default_headers("/tmp/wt", "s3cret");
        assert_eq!(headers["x-opencode-directory"], "/tmp/wt");
        // base64("opencode:s3cret")
        assert_eq!(headers[AUTHORIZATION], "Basic b3BlbmNvZGU6czNjcmV0");

        // A directory that can't be a header value is left out rather than
        // failing the whole client.
        let headers = build_default_headers("/tmp/bad\npath", "pw");
        assert!(headers.get("x-opencode-directory").is_none());
        assert!(headers.get(AUTHORIZATION).is_some());
    }

    #[test]
    fn server_passwords_are_random_alphanumerics() {
        let a = generate_server_password();
        let b = generate_server_password();
        assert_eq!(a.len(), 32);
        assert!(a.chars().all(|c| c.is_ascii_alphanumeric()));
        assert_ne!(a, b);
    }

    #[test]
    fn model_strings_split_on_the_first_slash() {
        let m = parse_model("openrouter/anthropic/claude-sonnet-4-5").unwrap();
        assert_eq!(
            (m.provider_id.as_str(), m.model_id.as_str()),
            ("openrouter", "anthropic/claude-sonnet-4-5")
        );
        // Lenient form: provider only.
        let m = parse_model("anthropic").unwrap();
        assert_eq!(
            (m.provider_id.as_str(), m.model_id.as_str()),
            ("anthropic", "")
        );

        let m = parse_model_strict("xai/ grok-4.5 ").unwrap();
        assert_eq!(
            (m.provider_id.as_str(), m.model_id.as_str()),
            ("xai", "grok-4.5")
        );
        assert!(parse_model_strict("anthropic").is_none());
        assert!(parse_model_strict("anthropic/  ").is_none());
    }

    #[test]
    fn prompt_request_serializes_like_the_sdk() {
        let req = PromptRequest {
            model: parse_model("xai/grok-4.5"),
            agent: None,
            variant: Some("high".into()),
            parts: vec![TextPartInput {
                r#type: "text",
                text: "hi".into(),
            }],
        };
        assert_eq!(
            serde_json::to_value(&req).unwrap(),
            serde_json::json!({
                "model": { "providerID": "xai", "modelID": "grok-4.5" },
                "variant": "high",
                "parts": [{ "type": "text", "text": "hi" }]
            })
        );
    }

    #[test]
    fn backoff_doubles_and_caps_at_thirty_seconds() {
        let base = Duration::from_millis(100);
        assert_eq!(exponential_backoff(base, 0), base);
        assert_eq!(exponential_backoff(base, 1), base);
        assert_eq!(exponential_backoff(base, 2), base * 2);
        assert_eq!(exponential_backoff(base, 4), base * 8);
        assert_eq!(exponential_backoff(base, 50), Duration::from_secs(30));
        assert_eq!(
            exponential_backoff(Duration::from_secs(3), 6),
            Duration::from_secs(30)
        );
        assert_eq!(
            exponential_backoff(Duration::MAX, 3),
            Duration::from_secs(30)
        );
    }

    #[test]
    fn events_are_matched_to_the_session_by_type() {
        use serde_json::json;
        let cases = [
            (
                "message.updated",
                json!({ "properties": { "info": { "sessionID": "s" } } }),
                true,
            ),
            (
                "message.updated",
                json!({ "properties": { "sessionID": "s" } }),
                false,
            ),
            (
                "message.part.updated",
                json!({ "properties": { "part": { "sessionID": "s" } } }),
                true,
            ),
            (
                "message.part.delta",
                json!({ "properties": { "sessionID": "s" } }),
                true,
            ),
            (
                "permission.asked",
                json!({ "properties": { "sessionID": "s" } }),
                true,
            ),
            (
                "question.asked",
                json!({ "properties": { "sessionID": "other" } }),
                false,
            ),
            (
                "session.idle",
                json!({ "properties": { "sessionID": "s" } }),
                true,
            ),
            ("session.error", json!({ "properties": {} }), false),
            // Unlisted types accept any of the three locations.
            (
                "todo.updated",
                json!({ "properties": { "sessionID": "s" } }),
                true,
            ),
            (
                "x.y",
                json!({ "properties": { "info": { "sessionID": "s" } } }),
                true,
            ),
            (
                "x.y",
                json!({ "properties": { "part": { "sessionID": "s" } } }),
                true,
            ),
            (
                "x.y",
                json!({ "properties": { "part": { "sessionID": "t" } } }),
                false,
            ),
            ("server.connected", json!({ "properties": {} }), false),
        ];
        for (ty, event, expected) in cases {
            assert_eq!(
                event_matches_session(ty, &event, "s"),
                expected,
                "{ty} {event}"
            );
        }
    }

    #[test]
    fn session_errors_accumulate_one_per_line() {
        let mut acc = None;
        append_session_error(&mut acc, "first".into());
        append_session_error(&mut acc, "second".into());
        assert_eq!(acc.as_deref(), Some("first\nsecond"));
    }

    #[test]
    fn free_text_is_added_once_and_unmatched_headers_fall_back_to_position() {
        use workspace_utils::approvals::QuestionOption;
        let spec = |h: &str| QuestionSpec {
            header: h.into(),
            question: "?".into(),
            options: vec![QuestionOption {
                label: "A".into(),
                description: None,
            }],
            multi_select: false,
        };
        let answer = |h: &str, sel: &[&str], text: Option<&str>| QuestionAnswer {
            header: h.into(),
            selected: sel.iter().map(|s| s.to_string()).collect(),
            free_text: text.map(str::to_string),
        };
        let status = ApprovalStatus::Answered {
            answers: vec![
                answer("renamed", &["A"], Some("A")),
                answer("other", &[], Some("  ")),
            ],
        };
        assert_eq!(
            opencode_question_answers(&[spec("Q1"), spec("Q2"), spec("Q3")], &status),
            Some(vec![vec!["A".to_string()], vec![], vec![]])
        );
        // Answered with nothing in it is not an answer.
        let empty = ApprovalStatus::Answered {
            answers: vec![answer("Q1", &[], None)],
        };
        assert_eq!(opencode_question_answers(&[spec("Q1")], &empty), None);
    }

    #[tokio::test]
    async fn permission_approval_falls_back_to_approved_without_a_service() {
        use crate::executors::opencode::fake_server::ScriptedApprovals;
        let cancel = CancellationToken::new;

        let approved =
            request_permission_approval(true, None, "bash", serde_json::json!({}), "c", cancel())
                .await;
        assert!(matches!(approved, Ok(ApprovalStatus::Approved)));
        let approved =
            request_permission_approval(false, None, "bash", serde_json::json!({}), "c", cancel())
                .await;
        assert!(matches!(approved, Ok(ApprovalStatus::Approved)));

        let errors: [(fn() -> ExecutorApprovalError, bool); 4] = [
            (|| ExecutorApprovalError::ServiceUnavailable, true),
            (|| ExecutorApprovalError::SessionNotRegistered, true),
            (|| ExecutorApprovalError::Cancelled, false),
            (|| ExecutorApprovalError::RequestFailed("x".into()), false),
        ];
        for (err, approved) in errors {
            let service = ScriptedApprovals::new(move || Err(err()), || unreachable!());
            let result = request_permission_approval(
                false,
                Some(service.clone()),
                "bash",
                serde_json::json!({ "cmd": "ls" }),
                "call_1",
                cancel(),
            )
            .await;
            assert_eq!(matches!(result, Ok(ApprovalStatus::Approved)), approved);
            assert_eq!(service.tool_calls.lock().unwrap()[0].2, "call_1");
        }

        // With auto-approve the service is never consulted.
        let service = ScriptedApprovals::new(|| unreachable!(), || unreachable!());
        let result = request_permission_approval(
            true,
            Some(service.clone()),
            "bash",
            serde_json::json!({}),
            "c",
            cancel(),
        )
        .await;
        assert!(matches!(result, Ok(ApprovalStatus::Approved)));
        assert!(service.tool_calls.lock().unwrap().is_empty());

        assert!(matches!(
            request_user_question(None, &[], "c", cancel()).await,
            Err(ExecutorApprovalError::ServiceUnavailable)
        ));
    }
}

#[cfg(test)]
mod control_tests {
    use std::pin::Pin;

    use super::*;

    type Req = Pin<Box<dyn Future<Output = Result<(), ExecutorError>> + Send>>;

    fn ok() -> Req {
        Box::pin(async { Ok(()) })
    }

    fn failed() -> Req {
        Box::pin(async { Err(ExecutorError::Io(io::Error::other("HTTP 500"))) })
    }

    fn never() -> Req {
        Box::pin(std::future::pending())
    }

    async fn run(req: Req, events: Vec<ControlEvent>, close: bool) -> Result<(), ExecutorError> {
        run_cancelled(req, events, close, false).await
    }

    async fn run_cancelled(
        req: Req,
        events: Vec<ControlEvent>,
        close: bool,
        cancelled: bool,
    ) -> Result<(), ExecutorError> {
        let (tx, mut rx) = mpsc::unbounded_channel();
        for event in events {
            tx.send(event).unwrap();
        }
        if close {
            drop(tx);
        } else {
            std::mem::forget(tx);
        }
        let cancel = CancellationToken::new();
        if cancelled {
            cancel.cancel();
        }
        tokio::time::timeout(
            Duration::from_secs(5),
            run_request_with_control(req, &mut rx, cancel),
        )
        .await
        .expect("run_request_with_control hung")
    }

    fn message(result: Result<(), ExecutorError>) -> String {
        result.expect_err("expected an error").to_string()
    }

    #[tokio::test]
    async fn request_then_idle_succeeds() {
        assert!(run(ok(), vec![ControlEvent::Idle], false).await.is_ok());
        // Idle seen while the request was still running.
        let (tx, mut rx) = mpsc::unbounded_channel();
        tx.send(ControlEvent::Idle).unwrap();
        let req: Req = Box::pin(async {
            tokio::time::sleep(Duration::from_millis(30)).await;
            Ok(())
        });
        let result = run_request_with_control(req, &mut rx, CancellationToken::new()).await;
        assert!(result.is_ok());
        drop(tx);
    }

    #[tokio::test]
    async fn a_closed_control_channel_ends_the_wait_for_idle() {
        assert!(run(ok(), vec![], true).await.is_ok());
    }

    #[tokio::test]
    async fn auth_required_fails_with_its_own_error() {
        let err = run(
            never(),
            vec![ControlEvent::AuthRequired {
                message: "login please".into(),
            }],
            false,
        )
        .await
        .unwrap_err();
        assert!(matches!(err, ExecutorError::AuthRequired(ref m) if m == "login please"));

        // Also while waiting for idle after the request returned.
        let err = run(
            ok(),
            vec![ControlEvent::AuthRequired {
                message: "late".into(),
            }],
            false,
        )
        .await
        .unwrap_err();
        assert!(matches!(err, ExecutorError::AuthRequired(_)));
    }

    #[tokio::test]
    async fn session_errors_are_reported_after_idle() {
        let msg = message(
            run(
                ok(),
                vec![
                    ControlEvent::SessionError {
                        message: "rate limited".into(),
                    },
                    ControlEvent::SessionError {
                        message: "gave up".into(),
                    },
                    ControlEvent::Idle,
                ],
                false,
            )
            .await,
        );
        assert!(msg.contains("rate limited\ngave up"), "{msg}");
    }

    #[tokio::test]
    async fn session_error_during_the_request_is_kept() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        tx.send(ControlEvent::SessionError {
            message: "early".into(),
        })
        .unwrap();
        let tx2 = tx.clone();
        let req: Req = Box::pin(async move {
            tokio::time::sleep(Duration::from_millis(20)).await;
            tx2.send(ControlEvent::Idle).unwrap();
            Ok(())
        });
        let result = run_request_with_control(req, &mut rx, CancellationToken::new()).await;
        assert!(message(result).contains("early"));
        drop(tx);
    }

    #[tokio::test]
    async fn disconnects_fail_the_request() {
        let msg = message(run(never(), vec![ControlEvent::Disconnected], false).await);
        assert!(msg.contains("while request was running"), "{msg}");

        // Disconnect only after the request has returned.
        let (tx, mut rx) = mpsc::unbounded_channel();
        let sender = tx.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(30)).await;
            sender.send(ControlEvent::Disconnected).unwrap();
        });
        let msg = message(run_request_with_control(ok(), &mut rx, CancellationToken::new()).await);
        assert!(msg.contains("waiting for session to go idle"), "{msg}");
        drop(tx);
    }

    #[tokio::test]
    async fn request_errors_propagate() {
        let msg = message(run(failed(), vec![], false).await);
        assert!(msg.contains("HTTP 500"), "{msg}");
    }

    #[tokio::test]
    async fn cancellation_wins_over_everything() {
        assert!(run_cancelled(never(), vec![], false, true).await.is_ok());
        assert!(run_cancelled(failed(), vec![], false, true).await.is_ok());
        assert!(
            run_cancelled(ok(), vec![ControlEvent::Disconnected], false, true)
                .await
                .is_ok()
        );
    }

    #[tokio::test]
    async fn log_writer_writes_one_json_event_per_line() {
        use tokio::io::AsyncReadExt;

        let (writer, mut reader) = tokio::io::duplex(4096);
        let log = LogWriter::new(writer);
        log.log_error("bad".into()).await.unwrap();
        log.log_slash_command_result("ok".into()).await.unwrap();
        log.log_event(&OpencodeExecutorEvent::Done).await.unwrap();
        drop(log);
        let mut raw = String::new();
        reader.read_to_string(&mut raw).await.unwrap();
        assert_eq!(
            raw,
            "{\"type\":\"error\",\"message\":\"bad\"}\n\
             {\"type\":\"slash_command_result\",\"message\":\"ok\"}\n\
             {\"type\":\"done\"}\n"
        );
    }
}

/// The HTTP client against an in-process fake `opencode serve`.
#[cfg(test)]
mod http_tests {
    use serde_json::json;

    use super::*;
    use crate::executors::opencode::fake_server::{FakeOpencode, Reply};

    const DIR: &str = "/tmp/wt";

    fn client() -> reqwest::Client {
        reqwest::Client::builder()
            .no_proxy()
            .default_headers(build_default_headers(DIR, "pw"))
            .build()
            .unwrap()
    }

    fn err_text<T: std::fmt::Debug>(result: Result<T, ExecutorError>) -> String {
        result.expect_err("expected an error").to_string()
    }

    fn model(provider: &str, model: &str) -> ModelSpec {
        ModelSpec {
            provider_id: provider.into(),
            model_id: model.into(),
        }
    }

    #[tokio::test]
    async fn health_is_polled_until_the_server_reports_healthy() {
        let server = FakeOpencode::start().await;
        server
            .on("GET /global/health", Reply::Text(503, "starting".into()))
            .on("GET /global/health", Reply::Text(200, "not json".into()))
            .on(
                "GET /global/health",
                Reply::Json(200, json!({ "healthy": false, "version": "1.18.15" })),
            )
            .on(
                "GET /global/health",
                Reply::Json(200, json!({ "healthy": true, "version": "1.18.15" })),
            );
        wait_for_health(&client(), &server.base_url).await.unwrap();
        let requests = server.requests_to("GET /global/health");
        assert_eq!(requests.len(), 4);
        assert_eq!(requests[0].headers["x-opencode-directory"], DIR);
        assert_eq!(
            requests[0].headers["authorization"],
            "Basic b3BlbmNvZGU6cHc="
        );
    }

    #[tokio::test]
    async fn sessions_are_created_and_forked_in_the_directory() {
        let server = FakeOpencode::start().await;
        server
            .on(
                "POST /session",
                Reply::Json(200, json!({ "id": "ses_new" })),
            )
            .on(
                "POST /session/ses_old/fork",
                Reply::Json(200, json!({ "id": "ses_fork" })),
            );
        let c = client();
        assert_eq!(
            create_session(&c, &server.base_url, DIR).await.unwrap(),
            "ses_new"
        );
        assert_eq!(
            fork_session(&c, &server.base_url, DIR, "ses_old")
                .await
                .unwrap(),
            "ses_fork"
        );
        let created = &server.requests_to("POST /session")[0];
        assert_eq!(created.query["directory"], DIR);
        assert_eq!(created.body, json!({}));
        assert_eq!(server.requests_to("POST /session/ses_old/fork").len(), 1);
    }

    #[tokio::test]
    async fn session_create_and_fork_report_http_failures() {
        let server = FakeOpencode::start().await;
        server
            .on("POST /session", Reply::Text(500, "boom".into()))
            .on(
                "POST /session/s/fork",
                Reply::Json(200, json!({ "nope": 1 })),
            );
        let c = client();
        let msg = err_text(create_session(&c, &server.base_url, DIR).await);
        assert!(msg.contains("session.create failed: HTTP 500"), "{msg}");
        // A 2xx without an id is a decode error, not a session.
        assert!(fork_session(&c, &server.base_url, DIR, "s").await.is_err());
        let msg = err_text(fork_session(&c, &server.base_url, DIR, "missing").await);
        assert!(msg.contains("session.fork failed: HTTP 404"), "{msg}");
    }

    #[tokio::test]
    async fn prompt_sends_model_agent_and_variant() {
        let server = FakeOpencode::start().await;
        server.on(
            "POST /session/s1/message",
            Reply::Json(200, json!({ "info": {}, "parts": [] })),
        );
        prompt(
            &client(),
            &server.base_url,
            DIR,
            "s1",
            "do it",
            Some(model("xai", "grok-4.5")),
            Some("high".into()),
            Some("build".into()),
        )
        .await
        .unwrap();
        let req = &server.requests_to("POST /session/s1/message")[0];
        assert_eq!(req.query["directory"], DIR);
        assert_eq!(
            req.body,
            json!({
                "model": { "providerID": "xai", "modelID": "grok-4.5" },
                "agent": "build",
                "variant": "high",
                "parts": [{ "type": "text", "text": "do it" }]
            })
        );
    }

    async fn prompt_error(server: &FakeOpencode, model_spec: Option<ModelSpec>) -> String {
        err_text(
            prompt(
                &client(),
                &server.base_url,
                DIR,
                "s1",
                "x",
                model_spec,
                None,
                None,
            )
            .await,
        )
    }

    #[tokio::test]
    async fn prompt_failures_are_described() {
        let server = FakeOpencode::start().await;
        let route = "POST /session/s1/message";
        server
            .on(route, Reply::Text(400, "bad request".into()))
            .on(
                route,
                Reply::Json(
                    200,
                    json!({ "name": "ProviderModelNotFoundError", "data": { "message": "no such model" } }),
                ),
            )
            .on(route, Reply::Json(200, json!({ "name": "UnknownError" })))
            .on(route, Reply::Json(200, json!({ "something": "else" })))
            .on(route, Reply::Text(200, "<html>".into()))
            .on(route, Reply::Text(200, "  ".into()));

        let msg = prompt_error(&server, None).await;
        assert!(msg.contains("HTTP 400 Bad Request bad request"), "{msg}");
        let msg = prompt_error(&server, None).await;
        assert!(
            msg.ends_with("ProviderModelNotFoundError: no such model"),
            "{msg}"
        );
        // No data.message: the raw body stands in.
        let msg = prompt_error(&server, None).await;
        assert!(
            msg.contains("UnknownError: {\"name\":\"UnknownError\"}"),
            "{msg}"
        );
        let msg = prompt_error(&server, None).await;
        assert!(
            msg.contains("unexpected response: {\"something\":\"else\"}"),
            "{msg}"
        );
        assert!(prompt_error(&server, None).await.contains("expected value"));
        // Empty body without a requested model: no provider lookup.
        let msg = prompt_error(&server, None).await;
        assert!(msg.ends_with("returned empty response body"), "{msg}");
        assert!(server.requests_to("GET /provider").is_empty());
    }

    #[tokio::test]
    async fn an_empty_prompt_response_explains_an_unusable_model() {
        let server = FakeOpencode::start().await;
        server
            .on("POST /session/s1/message", Reply::Text(200, String::new()))
            .on(
                "GET /provider",
                Reply::Json(
                    200,
                    json!({
                        "all": [
                            { "id": "anthropic", "models": { "claude-sonnet-4-5": {} } },
                            { "id": "xai", "models": { "grok-4.5": {} } }
                        ],
                        "default": {},
                        "connected": ["xai", "anthropic"]
                    }),
                ),
            );

        let msg = prompt_error(&server, Some(model("mistral", "large"))).await;
        assert!(
            msg.ends_with(
                "Provider 'mistral' is unknown to this OpenCode server (connected providers: anthropic, xai)."
            ),
            "{msg}"
        );
        let msg = prompt_error(&server, Some(model("xai", "grok-9"))).await;
        assert!(
            msg.ends_with("Provider 'xai' does not expose model 'grok-9'."),
            "{msg}"
        );
        // A usable model leaves the plain message.
        let msg = prompt_error(&server, Some(model("xai", "grok-4.5"))).await;
        assert!(msg.ends_with("returned empty response body"), "{msg}");
    }

    #[tokio::test]
    async fn an_empty_prompt_response_explains_an_unauthenticated_provider() {
        let server = FakeOpencode::start().await;
        server
            .on("POST /session/s1/message", Reply::Text(200, String::new()))
            .on(
                "GET /provider",
                Reply::Json(
                    200,
                    json!({
                        "all": [{ "id": "anthropic", "models": {} }],
                        "default": {},
                        "connected": []
                    }),
                ),
            )
            .on("GET /provider", Reply::Text(500, "down".into()));
        let msg = prompt_error(&server, Some(model("anthropic", "x"))).await;
        assert!(
            msg.contains("Provider 'anthropic' is not authenticated in this OpenCode server (connected providers: none)."),
            "{msg}"
        );
        assert!(msg.contains("opencode auth login"), "{msg}");
        // Provider list unavailable: fall back to the plain message.
        let msg = prompt_error(&server, Some(model("anthropic", "x"))).await;
        assert!(msg.ends_with("returned empty response body"), "{msg}");
    }

    #[tokio::test]
    async fn session_command_mirrors_prompt_handling() {
        let server = FakeOpencode::start().await;
        let route = "POST /session/s1/command";
        server
            .on(route, Reply::Json(200, json!({ "info": {}, "parts": [] })))
            .on(route, Reply::Text(500, "oops".into()))
            .on(route, Reply::Text(200, "".into()))
            .on(
                route,
                Reply::Json(
                    200,
                    json!({ "name": "CommandError", "data": { "message": "no such command" } }),
                ),
            )
            .on(route, Reply::Json(200, json!({ "name": "Bare" })))
            .on(route, Reply::Json(200, json!([1, 2])));
        let c = client();
        let run = || {
            session_command(
                &c,
                &server.base_url,
                DIR,
                "s1",
                "review".into(),
                "HEAD~1".into(),
                Some("plan".into()),
                Some("xai/grok-4.5".into()),
                None,
            )
        };
        run().await.unwrap();
        assert_eq!(
            server.requests_to(route)[0].body,
            json!({ "command": "review", "arguments": "HEAD~1", "agent": "plan", "model": "xai/grok-4.5" })
        );
        assert!(err_text(run().await).contains("session.command failed: HTTP 500"));
        assert!(err_text(run().await).contains("empty response body"));
        assert!(err_text(run().await).ends_with("CommandError: no such command"));
        assert!(err_text(run().await).contains("Bare: {\"name\":\"Bare\"}"));
        assert!(err_text(run().await).contains("unexpected response: [1,2]"));
    }

    #[tokio::test]
    async fn summarize_posts_the_model() {
        let server = FakeOpencode::start().await;
        let route = "POST /session/s1/summarize";
        server
            .on(route, Reply::Json(200, json!(true)))
            .on(route, Reply::Text(409, "busy".into()));
        let c = client();
        session_summarize(&c, &server.base_url, DIR, "s1", model("xai", "grok-4.5"))
            .await
            .unwrap();
        assert_eq!(
            server.requests_to(route)[0].body,
            json!({ "providerID": "xai", "modelID": "grok-4.5", "auto": false })
        );
        let msg = err_text(
            session_summarize(&c, &server.base_url, DIR, "s1", model("xai", "grok-4.5")).await,
        );
        assert!(
            msg.contains("OpenCode session.summarize failed: HTTP 409 Conflict busy"),
            "{msg}"
        );
    }

    #[tokio::test]
    async fn listing_endpoints_decode_or_report_their_failure() {
        let server = FakeOpencode::start().await;
        server
            .on(
                "GET /command",
                Reply::Json(200, json!([{ "name": "init", "description": "make AGENTS.md" }, { "name": "review" }])),
            )
            .on("GET /agent", Reply::Json(200, json!([{ "name": "build" }])))
            .on("GET /config", Reply::Json(200, json!({ "model": "xai/grok-4.5" })))
            .on(
                "GET /config/providers",
                Reply::Json(200, json!({ "providers": [{ "id": "xai" }], "default": { "xai": "grok-4.5" } })),
            )
            .on(
                "GET /provider",
                Reply::Json(200, json!({ "all": [], "default": {}, "connected": ["xai"] })),
            )
            .on("GET /mcp", Reply::Json(200, json!({ "vibe_kanban": { "status": "connected" } })))
            .on(
                "GET /lsp",
                Reply::Json(200, json!([{ "name": "rust", "root": "/tmp/wt", "status": "connected" }])),
            )
            .on(
                "GET /formatter",
                Reply::Json(200, json!([{ "name": "rustfmt", "extensions": [".rs"], "enabled": true }])),
            );
        let (c, url) = (client(), server.base_url.as_str());

        let commands = list_commands(&c, url, DIR).await.unwrap();
        assert_eq!(commands.len(), 2);
        assert_eq!(commands[0].description.as_deref(), Some("make AGENTS.md"));
        assert_eq!(list_agents(&c, url, DIR).await.unwrap()[0].name, "build");
        let config = config_get(&c, url, DIR).await.unwrap();
        assert_eq!(config.model.as_deref(), Some("xai/grok-4.5"));
        assert!(config.plugin.is_empty());
        assert_eq!(
            list_config_providers(&c, url, DIR).await.unwrap().default["xai"],
            "grok-4.5"
        );
        assert_eq!(
            list_providers(&c, url, DIR).await.unwrap().connected,
            vec!["xai"]
        );
        assert!(
            mcp_status(&c, url, DIR)
                .await
                .unwrap()
                .contains_key("vibe_kanban")
        );
        assert_eq!(
            lsp_status(&c, url, DIR).await.unwrap()[0].status,
            "connected"
        );
        assert!(formatter_status(&c, url, DIR).await.unwrap()[0].enabled);
        assert!(
            server
                .requests()
                .iter()
                .all(|r| r.query.get("directory").map(String::as_str) == Some(DIR))
        );

        // Every one of them reports a non-2xx with its operation name.
        let broken = FakeOpencode::start().await;
        let (c, url) = (client(), broken.base_url.as_str());
        let failures = [
            err_text(list_commands(&c, url, DIR).await),
            err_text(list_agents(&c, url, DIR).await),
            err_text(config_get(&c, url, DIR).await),
            err_text(list_config_providers(&c, url, DIR).await),
            err_text(list_providers(&c, url, DIR).await),
            err_text(mcp_status(&c, url, DIR).await),
            err_text(lsp_status(&c, url, DIR).await),
            err_text(formatter_status(&c, url, DIR).await),
        ];
        let ops = [
            "command.list",
            "agent.list",
            "config.get",
            "config.providers",
            "provider.list",
            "mcp.status",
            "lsp.status",
            "formatter.status",
        ];
        for (msg, op) in failures.iter().zip(ops) {
            assert!(
                msg.contains(&format!(
                    "OpenCode {op} failed: HTTP 404 Not Found no fake reply"
                )),
                "{msg}"
            );
        }
    }

    #[tokio::test]
    async fn compaction_model_resolution_order() {
        let c = client();

        // 1. An explicitly configured model wins without asking the server.
        let server = FakeOpencode::start().await;
        let m = resolve_compaction_model(&c, &server.base_url, DIR, Some("xai/grok-4.5"))
            .await
            .unwrap();
        assert_eq!(
            (m.provider_id.as_str(), m.model_id.as_str()),
            ("xai", "grok-4.5")
        );
        assert!(server.requests().is_empty());

        // 2. Then the server config's model.
        let server = FakeOpencode::start().await;
        server.on(
            "GET /config",
            Reply::Json(200, json!({ "model": "anthropic/claude" })),
        );
        let m = resolve_compaction_model(&c, &server.base_url, DIR, Some("no-slash"))
            .await
            .unwrap();
        assert_eq!(m.provider_id, "anthropic");

        // 3. Then the alphabetically first provider default.
        let server = FakeOpencode::start().await;
        server.on("GET /config", Reply::Json(200, json!({}))).on(
            "GET /config/providers",
            Reply::Json(
                200,
                json!({ "providers": [], "default": { "xai": "grok-4.5", "anthropic": "claude" } }),
            ),
        );
        let m = resolve_compaction_model(&c, &server.base_url, DIR, None)
            .await
            .unwrap();
        assert_eq!(
            (m.provider_id.as_str(), m.model_id.as_str()),
            ("anthropic", "claude")
        );

        // 4. Then any model of the first provider.
        let server = FakeOpencode::start().await;
        server.on("GET /config", Reply::Json(200, json!({}))).on(
            "GET /config/providers",
            Reply::Json(
                200,
                json!({ "providers": [{ "id": "local", "models": { "llama": {} } }], "default": {} }),
            ),
        );
        let m = resolve_compaction_model(&c, &server.base_url, DIR, None)
            .await
            .unwrap();
        assert_eq!(
            (m.provider_id.as_str(), m.model_id.as_str()),
            ("local", "llama")
        );

        // 5. Nothing at all.
        let server = FakeOpencode::start().await;
        server.on("GET /config", Reply::Json(200, json!({}))).on(
            "GET /config/providers",
            Reply::Json(
                200,
                json!({ "providers": [{ "id": "empty" }], "default": {} }),
            ),
        );
        let msg = err_text(resolve_compaction_model(&c, &server.base_url, DIR, None).await);
        assert!(msg.contains("requires a configured model"), "{msg}");

        // Server errors propagate.
        let server = FakeOpencode::start().await;
        assert!(
            err_text(resolve_compaction_model(&c, &server.base_url, DIR, None).await)
                .contains("config.get failed")
        );
    }

    #[tokio::test]
    async fn event_stream_resumes_from_the_last_event_id() {
        let server = FakeOpencode::start().await;
        server
            .on("GET /event", Reply::SseThenClose(vec![]))
            .on("GET /event", Reply::Text(502, "bad gateway".into()));
        let c = client();
        connect_event_stream(&c, &server.base_url, DIR, Some("evt_42"))
            .await
            .unwrap();
        let req = &server.requests_to("GET /event")[0];
        assert_eq!(req.headers["last-event-id"], "evt_42");
        assert_eq!(req.headers["accept"], "text/event-stream");
        assert_eq!(req.query["directory"], DIR);

        let msg = err_text(connect_event_stream(&c, &server.base_url, DIR, None).await);
        assert!(
            msg.contains("event stream failed: HTTP 502 Bad Gateway bad gateway"),
            "{msg}"
        );
        assert!(
            server.requests_to("GET /event")[1]
                .headers
                .get("last-event-id")
                .is_none()
        );
    }

    #[tokio::test]
    async fn abort_is_best_effort() {
        let server = FakeOpencode::start().await;
        server.on("POST /session/s1/abort", Reply::Json(200, json!(true)));
        send_abort(&client(), &server.base_url, DIR, "s1").await;
        assert_eq!(server.requests_to("POST /session/s1/abort").len(), 1);
        // Nothing listening: returns without error.
        send_abort(&client(), "http://127.0.0.1:9", DIR, "s1").await;
    }
}

/// The SSE event loop: session filtering, control signals, approvals and
/// questions, reconnects.
#[cfg(test)]
mod stream_tests {
    use serde_json::json;
    use workspace_utils::approvals::QuestionAnswer;

    use super::*;
    use crate::executors::opencode::fake_server::{
        CapturedLog, FakeOpencode, Recorded, Reply, ScriptedApprovals, event, kinds, sse,
    };

    const DIR: &str = "/tmp/wt";
    const SES: &str = "ses_1";

    fn client() -> reqwest::Client {
        reqwest::Client::builder().no_proxy().build().unwrap()
    }

    struct StreamRun {
        outcome: Result<EventStreamOutcome, ExecutorError>,
        last_event_id: Option<String>,
        retry: Duration,
        control: Vec<ControlEvent>,
        log: CapturedLog,
    }

    async fn run_stream(
        server: &FakeOpencode,
        approvals: Option<Arc<dyn ExecutorApprovalService>>,
        auto_approve: bool,
        frames: Vec<String>,
    ) -> StreamRun {
        server.on("GET /event", Reply::SseThenClose(frames));
        let c = client();
        let resp = connect_event_stream(&c, &server.base_url, DIR, None)
            .await
            .unwrap();
        let log = CapturedLog::new();
        let (control_tx, mut control_rx) = mpsc::unbounded_channel();
        let mut seen = HashSet::new();
        let mut retry = Duration::from_millis(3000);
        let mut last_event_id = None;
        let models_cache_key = uuid::Uuid::new_v4().to_string();
        let outcome = tokio::time::timeout(
            Duration::from_secs(5),
            process_event_stream(
                EventStreamContext {
                    seen_permissions: &mut seen,
                    client: &c,
                    base_url: &server.base_url,
                    directory: DIR,
                    session_id: SES,
                    log_writer: &log.writer,
                    approvals,
                    auto_approve,
                    control_tx: &control_tx,
                    base_retry_delay: &mut retry,
                    last_event_id: &mut last_event_id,
                    models_cache_key: &models_cache_key,
                    cancel: CancellationToken::new(),
                },
                resp,
            ),
        )
        .await
        .expect("process_event_stream hung");
        let mut control = Vec::new();
        while let Ok(event) = control_rx.try_recv() {
            control.push(event);
        }
        StreamRun {
            outcome,
            last_event_id,
            retry,
            control,
            log,
        }
    }

    fn ev(type_: &str, properties: Value) -> Value {
        json!({ "type": type_, "properties": properties })
    }

    fn idle() -> String {
        sse(&ev("session.idle", json!({ "sessionID": SES })))
    }

    fn permission_asked(id: &str, permission: &str, call_id: Option<&str>) -> String {
        let mut props = json!({ "id": id, "sessionID": SES, "permission": permission, "patterns": ["*"], "metadata": {} });
        if let Some(call_id) = call_id {
            props["tool"] = json!({ "messageID": "m", "callID": call_id });
        }
        sse(&ev("permission.asked", props))
    }

    fn question_asked(id: &str, questions: Value, call_id: Option<&str>) -> String {
        let mut props = json!({ "id": id, "sessionID": SES, "questions": questions });
        if let Some(call_id) = call_id {
            props["tool"] = json!({ "messageID": "m", "callID": call_id });
        }
        sse(&ev("question.asked", props))
    }

    async fn permission_reply(server: &FakeOpencode, id: &str) -> Recorded {
        server
            .wait_for(&format!("POST /permission/{id}/reply"), 1)
            .await
            .remove(0)
    }

    #[tokio::test]
    async fn only_this_sessions_json_events_are_logged() {
        let server = FakeOpencode::start().await;
        let mut run = run_stream(
            &server,
            None,
            true,
            vec![
                format!(
                    "retry: 7\nid: evt_1\ndata: {}",
                    ev(
                        "message.part.delta",
                        json!({ "sessionID": SES, "messageID": "m", "delta": "hi" })
                    )
                ),
                sse(&ev(
                    "message.part.delta",
                    json!({ "sessionID": "someone_else", "messageID": "m", "delta": "x" }),
                )),
                "data: not json".into(),
                "data: {\"no\":\"type\"}".into(),
                ": keep-alive comment".into(),
                idle(),
                // Never reached: idle ends this stream.
                sse(&ev(
                    "todo.updated",
                    json!({ "sessionID": SES, "todos": [] }),
                )),
            ],
        )
        .await;

        assert!(matches!(run.outcome, Ok(EventStreamOutcome::Idle)));
        assert_eq!(run.last_event_id.as_deref(), Some("evt_1"));
        assert_eq!(run.retry, Duration::from_millis(7));
        assert!(matches!(run.control[..], [ControlEvent::Idle]));

        let lines = run.log.lines().await;
        assert_eq!(kinds(&lines), vec!["sdk_event", "error", "sdk_event"]);
        assert_eq!(lines[0]["event"]["properties"]["delta"], "hi");
        assert_eq!(
            lines[1]["message"],
            "OpenCode event stream delivered non-JSON event payload: not json"
        );
        assert_eq!(lines[2]["event"]["type"], "session.idle");
    }

    #[tokio::test]
    async fn a_closed_stream_is_a_disconnect() {
        let server = FakeOpencode::start().await;
        let run = run_stream(&server, None, true, vec![]).await;
        assert!(matches!(run.outcome, Ok(EventStreamOutcome::Disconnected)));
        assert!(run.control.is_empty());
    }

    #[tokio::test]
    async fn session_errors_are_forwarded_and_auth_errors_end_the_stream() {
        let server = FakeOpencode::start().await;
        let run = run_stream(
            &server,
            None,
            true,
            vec![
                sse(&ev("session.error", json!({ "sessionID": SES, "error": { "name": "APIError", "data": { "message": "overloaded" } } }))),
                sse(&ev("session.error", json!({ "sessionID": SES, "error": { "type": "Weird", "message": "flat message" } }))),
                sse(&ev("session.error", json!({ "sessionID": SES }))),
                sse(&ev("session.error", json!({ "sessionID": SES, "error": { "name": "ProviderAuthError", "data": { "message": "log in to anthropic" } } }))),
                idle(),
            ],
        )
        .await;
        assert!(matches!(run.outcome, Ok(EventStreamOutcome::Terminal)));
        let got: Vec<String> = run
            .control
            .iter()
            .map(|c| match c {
                ControlEvent::SessionError { message } => format!("error: {message}"),
                ControlEvent::AuthRequired { message } => format!("auth: {message}"),
                other => format!("{other:?}"),
            })
            .collect();
        assert_eq!(
            got,
            vec![
                "error: overloaded",
                "error: flat message",
                "error: OpenCode session error",
                "auth: log in to anthropic",
            ]
        );
    }

    #[tokio::test]
    async fn opencodes_question_permission_is_redirected_to_the_mcp_tool() {
        let server = FakeOpencode::start().await;
        let approvals = ScriptedApprovals::new(|| unreachable!(), || unreachable!());
        let mut run = run_stream(
            &server,
            Some(approvals.clone()),
            false,
            vec![
                permission_asked("per_q", "question", Some("call_q")),
                idle(),
            ],
        )
        .await;
        let reply = permission_reply(&server, "per_q").await;
        assert_eq!(reply.query["directory"], DIR);
        assert_eq!(
            reply.body,
            json!({ "reply": "reject", "message": QUESTION_REDIRECT_MESSAGE })
        );
        // Not shown as an approval.
        assert!(approvals.tool_calls.lock().unwrap().is_empty());
        assert!(!kinds(&run.log.lines().await).contains(&"approval_response".to_string()));
    }

    #[tokio::test]
    async fn auto_approve_replies_once_and_logs_the_approval() {
        let server = FakeOpencode::start().await;
        let mut run = run_stream(
            &server,
            None,
            true,
            vec![
                permission_asked("per_1", "bash", Some("call_1")),
                // Repeats of the same request are ignored.
                permission_asked("per_1", "bash", Some("call_1")),
                // So are requests without an id.
                permission_asked("", "bash", Some("call_x")),
                idle(),
            ],
        )
        .await;
        let reply = permission_reply(&server, "per_1").await;
        assert_eq!(reply.body, json!({ "reply": "once" }));
        let logged = run.log.wait_for(|l| l["type"] == "approval_response").await;
        assert!(matches!(
            event(&logged),
            OpencodeExecutorEvent::ApprovalResponse { ref tool_call_id, status: ApprovalStatus::Approved }
                if tool_call_id == "call_1"
        ));
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(server.requests_to("POST /permission/per_1/reply").len(), 1);
        assert_eq!(
            server
                .requests()
                .iter()
                .filter(|r| r.path.starts_with("/permission/"))
                .count(),
            1
        );
    }

    async fn reply_for(status: ApprovalStatus) -> (Value, Vec<(String, Value, String)>) {
        let server = FakeOpencode::start().await;
        let approvals = ScriptedApprovals::new(move || Ok(status.clone()), || unreachable!());
        let _run = run_stream(
            &server,
            Some(approvals.clone()),
            false,
            // No tool: the request id doubles as the call id.
            vec![permission_asked("per_9", "edit", None), idle()],
        )
        .await;
        let body = permission_reply(&server, "per_9").await.body;
        let calls = approvals.tool_calls.lock().unwrap().clone();
        (body, calls)
    }

    #[tokio::test]
    async fn approval_outcomes_become_opencode_replies() {
        let (body, calls) = reply_for(ApprovalStatus::Approved).await;
        assert_eq!(body, json!({ "reply": "once" }));
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].0, "edit");
        assert_eq!(calls[0].2, "per_9");
        // The whole permission request goes to the approval UI.
        assert_eq!(calls[0].1["permission"], "edit");
        assert_eq!(calls[0].1["patterns"], json!(["*"]));

        let reject = |message: &str| json!({ "reply": "reject", "message": message });
        let denied_default = "User denied this tool use request";
        let cases = [
            (
                ApprovalStatus::Denied {
                    reason: Some("  use git mv  ".into()),
                },
                reject("use git mv"),
            ),
            (
                ApprovalStatus::Denied { reason: None },
                reject(denied_default),
            ),
            (
                ApprovalStatus::Denied {
                    reason: Some("   ".into()),
                },
                reject(denied_default),
            ),
            (
                ApprovalStatus::TimedOut,
                reject("Approval request timed out; proceed without using this tool call."),
            ),
            (
                ApprovalStatus::Pending,
                reject(
                    "Approval request could not be completed; proceed without using this tool call.",
                ),
            ),
            (
                ApprovalStatus::Answered { answers: vec![] },
                reject("(no answer given)"),
            ),
        ];
        for (status, expected) in cases {
            let (body, _) = reply_for(status.clone()).await;
            assert_eq!(body, expected, "{status:?}");
        }
        let (body, _) = reply_for(ApprovalStatus::Answered {
            answers: vec![QuestionAnswer {
                header: "Q".into(),
                selected: vec!["Yes".into()],
                free_text: None,
            }],
        })
        .await;
        assert_eq!(body["reply"], "reject");
        assert!(body["message"].as_str().unwrap().contains("Yes"), "{body}");
    }

    #[tokio::test]
    async fn failed_or_cancelled_approvals_send_no_reply() {
        for err in [
            (|| ExecutorApprovalError::Cancelled) as fn() -> ExecutorApprovalError,
            || ExecutorApprovalError::RequestFailed("db down".into()),
        ] {
            let server = FakeOpencode::start().await;
            let approvals = ScriptedApprovals::new(move || Err(err()), || unreachable!());
            let mut run = run_stream(
                &server,
                Some(approvals.clone()),
                false,
                vec![permission_asked("per_c", "bash", Some("c")), idle()],
            )
            .await;
            tokio::time::sleep(Duration::from_millis(100)).await;
            assert_eq!(approvals.tool_calls.lock().unwrap().len(), 1);
            assert!(
                server
                    .requests_to("POST /permission/per_c/reply")
                    .is_empty()
            );
            assert!(!kinds(&run.log.lines().await).contains(&"approval_response".to_string()));
        }
    }

    fn one_question() -> Value {
        json!([{ "header": "Db", "question": "Which db?", "options": [{ "label": "Postgres" }, { "label": "SQLite" }] }])
    }

    #[tokio::test]
    async fn answered_questions_are_replied_with_labels() {
        let server = FakeOpencode::start().await;
        let approvals = ScriptedApprovals::new(
            || unreachable!(),
            || {
                Ok(ApprovalStatus::Answered {
                    answers: vec![QuestionAnswer {
                        header: "Db".into(),
                        selected: vec!["SQLite".into()],
                        free_text: Some("in-memory".into()),
                    }],
                })
            },
        );
        let _run = run_stream(
            &server,
            Some(approvals.clone()),
            false,
            vec![
                question_asked("que_1", one_question(), Some("call_q")),
                question_asked("que_1", one_question(), Some("call_q")),
                idle(),
            ],
        )
        .await;
        let reply = server.wait_for("POST /question/que_1/reply", 1).await;
        assert_eq!(
            reply[0].body,
            json!({ "answers": [["SQLite", "in-memory"]] })
        );
        assert_eq!(reply[0].query["directory"], DIR);
        let calls = approvals.question_calls.lock().unwrap().clone();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].1, "call_q");
        assert_eq!(calls[0].0[0].question, "Which db?");
    }

    #[tokio::test]
    async fn unanswerable_questions_are_rejected() {
        // No questions in the payload; no approval service; the user dismissed
        // it; the service failed; an answer with nothing in it.
        let cases: Vec<(Value, Option<Arc<dyn ExecutorApprovalService>>)> = vec![
            (json!([]), None),
            (one_question(), None),
            (
                one_question(),
                Some(ScriptedApprovals::new(
                    || unreachable!(),
                    || Err(ExecutorApprovalError::Cancelled),
                )),
            ),
            (
                one_question(),
                Some(ScriptedApprovals::new(
                    || unreachable!(),
                    || Err(ExecutorApprovalError::RequestFailed("x".into())),
                )),
            ),
            (
                one_question(),
                Some(ScriptedApprovals::new(
                    || unreachable!(),
                    || Ok(ApprovalStatus::Denied { reason: None }),
                )),
            ),
        ];
        for (i, (questions, approvals)) in cases.into_iter().enumerate() {
            let server = FakeOpencode::start().await;
            // An empty callID falls back to the request id.
            let _run = run_stream(
                &server,
                approvals,
                false,
                vec![question_asked("que_r", questions, Some("")), idle()],
            )
            .await;
            let reject = server.wait_for("POST /question/que_r/reject", 1).await;
            assert_eq!(reject[0].body, Value::Null, "case {i}");
            assert!(
                server.requests_to("POST /question/que_r/reply").is_empty(),
                "case {i}"
            );
        }
    }

    #[tokio::test]
    async fn listener_reconnects_with_the_last_event_id_and_stops_on_cancel() {
        let server = FakeOpencode::start().await;
        // The reconnect gets a stream that stays open.
        server.on(
            "GET /event",
            Reply::Sse(vec![format!(
                "id: evt_2\ndata: {}",
                ev("todo.updated", json!({ "sessionID": SES, "todos": [] }))
            )]),
        );
        let c = client();
        // First connection: tiny retry, one event, then the server drops it.
        let first = {
            let s = FakeOpencode::start().await;
            s.on(
                "GET /event",
                Reply::SseThenClose(vec![format!(
                    "retry: 1\nid: evt_1\ndata: {}",
                    ev("session.idle", json!({ "sessionID": SES }))
                )]),
            );
            let resp = connect_event_stream(&c, &s.base_url, DIR, None)
                .await
                .unwrap();
            (s, resp)
        };
        let mut log = CapturedLog::new();
        let (control_tx, mut control_rx) = mpsc::unbounded_channel();
        let cancel = CancellationToken::new();
        let handle = tokio::spawn(spawn_event_listener(
            EventListenerConfig {
                client: c.clone(),
                base_url: server.base_url.clone(),
                directory: DIR.into(),
                session_id: SES.into(),
                log_writer: log.writer.clone(),
                approvals: None,
                auto_approve: true,
                control_tx,
                models_cache_key: "k".into(),
                cancel: cancel.clone(),
            },
            first.1,
        ));

        assert!(matches!(control_rx.recv().await, Some(ControlEvent::Idle)));
        let reconnect = server.wait_for("GET /event", 1).await;
        assert_eq!(reconnect[0].headers["last-event-id"], "evt_1");
        log.wait_for(|l| l["event"]["type"] == "todo.updated").await;

        cancel.cancel();
        tokio::time::timeout(Duration::from_secs(5), handle)
            .await
            .expect("listener stops on cancel")
            .unwrap();
        // Cancelling is not a disconnect.
        assert!(control_rx.try_recv().is_err());
    }

    #[tokio::test]
    async fn failed_reconnects_are_logged() {
        let server = FakeOpencode::start().await;
        server
            .on("GET /event", Reply::Text(503, "restarting".into()))
            .on(
                "GET /event",
                Reply::Sse(vec![sse(&ev(
                    "session.error",
                    json!({ "sessionID": SES, "error": { "name": "APIError", "data": { "message": "back" } } }),
                ))]),
            );
        let c = client();
        let initial = {
            let s = FakeOpencode::start().await;
            // `retry` only takes effect on a frame that carries data.
            s.on(
                "GET /event",
                Reply::SseThenClose(vec![format!(
                    "retry: 1\ndata: {}",
                    ev("server.connected", json!({}))
                )]),
            );
            connect_event_stream(&c, &s.base_url, DIR, None)
                .await
                .unwrap()
        };
        let mut log = CapturedLog::new();
        let (control_tx, mut control_rx) = mpsc::unbounded_channel();
        let handle = tokio::spawn(spawn_event_listener(
            EventListenerConfig {
                client: c,
                base_url: server.base_url.clone(),
                directory: DIR.into(),
                session_id: SES.into(),
                log_writer: log.writer.clone(),
                approvals: None,
                auto_approve: true,
                control_tx,
                models_cache_key: "k".into(),
                cancel: CancellationToken::new(),
            },
            initial,
        ));
        let logged = log.wait_for(|l| l["type"] == "error").await;
        assert!(
            logged["message"]
                .as_str()
                .unwrap()
                .contains("OpenCode event stream reconnect failed"),
            "{logged}"
        );
        // ...and the listener keeps going until a stream comes back.
        assert!(matches!(
            tokio::time::timeout(Duration::from_secs(5), control_rx.recv()).await,
            Ok(Some(ControlEvent::SessionError { ref message })) if message == "back"
        ));
        handle.abort();
    }
}

/// Token usage: `message.updated` -> provider context window -> `token_usage`.
#[cfg(test)]
mod token_usage_tests {
    use serde_json::json;

    use super::*;
    use crate::executors::opencode::fake_server::{CapturedLog, FakeOpencode, Reply, kinds};

    async fn emit(server: &FakeOpencode, log: &CapturedLog, cache_key: &str, event: Value) {
        let c = reqwest::Client::builder().no_proxy().build().unwrap();
        let (control_tx, _rx) = mpsc::unbounded_channel();
        let mut seen = HashSet::new();
        let mut retry = Duration::ZERO;
        let mut last = None;
        let ctx = EventStreamContext {
            seen_permissions: &mut seen,
            client: &c,
            base_url: &server.base_url,
            directory: "/tmp/wt",
            session_id: "s",
            log_writer: &log.writer,
            approvals: None,
            auto_approve: true,
            control_tx: &control_tx,
            base_retry_delay: &mut retry,
            last_event_id: &mut last,
            models_cache_key: cache_key,
            cancel: CancellationToken::new(),
        };
        crate::executors::opencode::models::maybe_emit_token_usage(&ctx, &event).await;
    }

    fn updated(
        role: &str,
        provider: Option<&str>,
        input: f64,
        output: f64,
        cache_read: f64,
    ) -> Value {
        let mut info = json!({
            "id": "m", "sessionID": "s", "role": role,
            "tokens": { "input": input, "output": output, "reasoning": 0, "cache": { "read": cache_read, "write": 0 } }
        });
        if let Some(provider) = provider {
            info["providerID"] = json!(provider);
            info["modelID"] = json!("big");
        }
        json!({ "type": "message.updated", "properties": { "info": info } })
    }

    fn providers() -> Reply {
        Reply::Json(
            200,
            json!({
                "all": [
                    { "id": "xai", "models": { "big": { "limit": { "context": 256000.0, "output": 8192 } } } },
                    { "id": "local", "models": { "big": { "limit": { "context": 0 } }, "other": {} } }
                ],
                "default": {}, "connected": []
            }),
        )
    }

    #[tokio::test]
    async fn assistant_tokens_are_reported_against_the_context_window() {
        let server = FakeOpencode::start().await;
        server.on("GET /provider", providers());
        let mut log = CapturedLog::new();
        let key = uuid::Uuid::new_v4().to_string();

        emit(
            &server,
            &log,
            &key,
            updated("assistant", Some("xai"), 1000.4, 200.0, 50.0),
        )
        .await;
        // Cached: no second provider lookup.
        emit(
            &server,
            &log,
            &key,
            updated("assistant", Some("xai"), 2000.0, 0.0, 0.0),
        )
        .await;

        let lines = log.lines().await;
        assert_eq!(
            lines,
            vec![
                json!({ "type": "token_usage", "total_tokens": 1250, "model_context_window": 256000 }),
                json!({ "type": "token_usage", "total_tokens": 2000, "model_context_window": 256000 }),
            ]
        );
        assert_eq!(server.requests_to("GET /provider").len(), 1);
    }

    #[tokio::test]
    async fn nothing_is_reported_without_usable_numbers() {
        let server = FakeOpencode::start().await;
        server.on("GET /provider", providers());
        let mut log = CapturedLog::new();
        let key = uuid::Uuid::new_v4().to_string();

        emit(
            &server,
            &log,
            &key,
            updated("user", Some("xai"), 10.0, 10.0, 0.0),
        )
        .await;
        emit(
            &server,
            &log,
            &key,
            updated("assistant", Some("xai"), 0.0, 0.0, 0.0),
        )
        .await;
        emit(
            &server,
            &log,
            &key,
            updated("assistant", None, 10.0, 0.0, 0.0),
        )
        .await;
        emit(
            &server,
            &log,
            &key,
            json!({ "type": "message.updated", "properties": {} }),
        )
        .await;
        emit(
            &server,
            &log,
            &key,
            json!({ "type": "session.idle", "properties": {} }),
        )
        .await;
        // Context window 0 counts as unknown; it is remembered as such.
        emit(
            &server,
            &log,
            &key,
            updated("assistant", Some("local"), 10.0, 0.0, 0.0),
        )
        .await;
        emit(
            &server,
            &log,
            &key,
            updated("assistant", Some("local"), 10.0, 0.0, 0.0),
        )
        .await;

        assert!(kinds(&log.lines().await).is_empty());
        assert_eq!(server.requests_to("GET /provider").len(), 1);
    }

    #[tokio::test]
    async fn provider_lookup_failures_are_not_cached() {
        let server = FakeOpencode::start().await;
        server
            .on("GET /provider", Reply::Text(500, "down".into()))
            .on(
                "GET /provider",
                Reply::Json(200, json!({ "unexpected": true })),
            )
            .on("GET /provider", providers());
        let mut log = CapturedLog::new();
        let key = uuid::Uuid::new_v4().to_string();
        for _ in 0..3 {
            emit(
                &server,
                &log,
                &key,
                updated("assistant", Some("xai"), 5.0, 5.0, 0.0),
            )
            .await;
        }
        assert_eq!(kinds(&log.lines().await), vec!["token_usage"]);
        assert_eq!(server.requests_to("GET /provider").len(), 3);
    }
}

/// `run_session` end to end against the fake server.
#[cfg(test)]
mod session_tests {
    use serde_json::json;

    use super::*;
    use crate::executors::opencode::fake_server::{CapturedLog, FakeOpencode, Reply, kinds, sse};

    const SES: &str = "ses_1";

    fn config(server: &FakeOpencode, directory: &str) -> RunConfig {
        RunConfig {
            base_url: server.base_url.clone(),
            directory: directory.to_string(),
            prompt: "Rename a to b".into(),
            resume_session_id: None,
            model: Some("xai/grok-4.5".into()),
            model_variant: Some("high".into()),
            agent: Some("build".into()),
            approvals: None,
            auto_approve: true,
            server_password: "pw".into(),
            models_cache_key: uuid::Uuid::new_v4().to_string(),
            commit_reminder: false,
            commit_reminder_prompt: "Please commit.".into(),
            repo_context: RepoContext::default(),
        }
    }

    fn idle(session: &str) -> String {
        sse(&json!({ "type": "session.idle", "properties": { "sessionID": session } }))
    }

    /// Event stream that answers the `n`th prompt with idle.
    fn idle_after_prompt(server: &FakeOpencode, session: &str, n: usize) {
        server.on(
            "GET /event",
            Reply::SseAfter {
                route: format!("POST /session/{session}/message"),
                count: n,
                frames: vec![
                    sse(&json!({ "type": "message.part.delta", "properties": {
                        "sessionID": session, "messageID": "m", "field": "text", "delta": format!("reply {n}")
                    }})),
                    idle(session),
                ],
            },
        );
    }

    fn prompt_ok(server: &FakeOpencode, session: &str) {
        server.on(
            &format!("POST /session/{session}/message"),
            Reply::Json(200, json!({ "info": { "id": "m" }, "parts": [] })),
        );
    }

    async fn run(
        config: RunConfig,
        cancel: CancellationToken,
    ) -> (Result<(), ExecutorError>, Vec<Value>) {
        let mut log = CapturedLog::new();
        let result = tokio::time::timeout(
            Duration::from_secs(10),
            run_session(config, log.writer.clone(), cancel),
        )
        .await
        .expect("run_session hung");
        (result, log.lines().await)
    }

    #[tokio::test]
    async fn a_new_session_runs_one_prompt_to_idle() {
        let server = FakeOpencode::start().await;
        server.healthy(SES);
        idle_after_prompt(&server, SES, 1);
        server.on("GET /event", Reply::Sse(vec![]));
        prompt_ok(&server, SES);

        let (result, lines) = run(config(&server, "/tmp/wt"), CancellationToken::new()).await;
        result.unwrap();
        assert_eq!(
            kinds(&lines),
            vec!["session_start", "sdk_event", "sdk_event", "done"]
        );
        assert_eq!(lines[0]["session_id"], SES);
        assert_eq!(lines[1]["event"]["properties"]["delta"], "reply 1");

        let prompt = &server.requests_to("POST /session/ses_1/message")[0];
        assert_eq!(
            prompt.body["model"],
            json!({ "providerID": "xai", "modelID": "grok-4.5" })
        );
        assert_eq!(prompt.body["variant"], "high");
        assert_eq!(prompt.body["agent"], "build");
        assert_eq!(prompt.body["parts"][0]["text"], "Rename a to b");
        assert_eq!(prompt.headers["authorization"], "Basic b3BlbmNvZGU6cHc=");
        assert_eq!(prompt.headers["x-opencode-directory"], "/tmp/wt");
        assert!(server.requests_to("POST /session/ses_1/abort").is_empty());
    }

    #[tokio::test]
    async fn a_follow_up_forks_the_previous_session() {
        let server = FakeOpencode::start().await;
        server
            .on(
                "GET /global/health",
                Reply::Json(200, json!({ "healthy": true, "version": "x" })),
            )
            .on(
                "POST /session/ses_old/fork",
                Reply::Json(200, json!({ "id": "ses_forked" })),
            );
        idle_after_prompt(&server, "ses_forked", 1);
        prompt_ok(&server, "ses_forked");
        let mut cfg = config(&server, "/tmp/wt");
        cfg.resume_session_id = Some("ses_old".into());
        cfg.model = None;

        let (result, lines) = run(cfg, CancellationToken::new()).await;
        result.unwrap();
        assert_eq!(lines[0]["session_id"], "ses_forked");
        assert!(server.requests_to("POST /session").is_empty());
        let prompt = &server.requests_to("POST /session/ses_forked/message")[0];
        assert!(prompt.body.get("model").is_none());
    }

    #[tokio::test]
    async fn a_failed_prompt_fails_the_run_without_done() {
        let server = FakeOpencode::start().await;
        server.healthy(SES);
        server.on("GET /event", Reply::Sse(vec![]));
        server.on(
            "POST /session/ses_1/message",
            Reply::Json(
                200,
                json!({ "name": "APIError", "data": { "message": "quota" } }),
            ),
        );
        let (result, lines) = run(config(&server, "/tmp/wt"), CancellationToken::new()).await;
        assert!(result.unwrap_err().to_string().contains("APIError: quota"));
        assert_eq!(kinds(&lines), vec!["session_start"]);
    }

    #[tokio::test]
    async fn setup_failures_fail_the_run() {
        let server = FakeOpencode::start().await;
        server
            .on(
                "GET /global/health",
                Reply::Json(200, json!({ "healthy": true, "version": "x" })),
            )
            .on("POST /session", Reply::Text(500, "db locked".into()));
        let (result, lines) = run(config(&server, "/tmp/wt"), CancellationToken::new()).await;
        assert!(
            result
                .unwrap_err()
                .to_string()
                .contains("session.create failed")
        );
        assert!(lines.is_empty());

        let server = FakeOpencode::start().await;
        server.healthy(SES);
        server.on("GET /event", Reply::Text(500, "no events".into()));
        let (result, _) = run(config(&server, "/tmp/wt"), CancellationToken::new()).await;
        assert!(
            result
                .unwrap_err()
                .to_string()
                .contains("event stream failed")
        );
    }

    #[tokio::test]
    async fn cancelling_mid_prompt_aborts_the_session() {
        let server = FakeOpencode::start().await;
        server.healthy(SES);
        // The prompt never gets its idle; cancel instead.
        server.on("GET /event", Reply::Sse(vec![]));
        prompt_ok(&server, SES);
        server.on("POST /session/ses_1/abort", Reply::Json(200, json!(true)));

        let cancel = CancellationToken::new();
        let mut log = CapturedLog::new();
        let task = tokio::spawn(run_session(
            config(&server, "/tmp/wt"),
            log.writer.clone(),
            cancel.clone(),
        ));
        server.wait_for("POST /session/ses_1/message", 1).await;
        cancel.cancel();
        tokio::time::timeout(Duration::from_secs(5), task)
            .await
            .expect("run_session stops on cancel")
            .unwrap()
            .unwrap();
        let lines = log.lines().await;
        assert_eq!(server.requests_to("POST /session/ses_1/abort").len(), 1);
        assert!(!kinds(&lines).contains(&"done".to_string()));
    }

    #[tokio::test]
    async fn an_already_cancelled_run_does_nothing() {
        let server = FakeOpencode::start().await;
        let cancel = CancellationToken::new();
        cancel.cancel();
        let (result, lines) = run(config(&server, "/tmp/wt"), cancel).await;
        result.unwrap();
        assert!(lines.is_empty());
    }

    #[tokio::test]
    async fn uncommitted_changes_trigger_a_commit_reminder_prompt() {
        let root = std::env::temp_dir().join(format!("lr-oc-reminder-{}", uuid::Uuid::new_v4()));
        let repo = root.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        let git = std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(&repo)
            .status()
            .unwrap();
        assert!(git.success());
        std::fs::write(repo.join("new.txt"), "uncommitted").unwrap();

        let server = FakeOpencode::start().await;
        server.healthy(SES);
        idle_after_prompt(&server, SES, 1);
        idle_after_prompt(&server, SES, 2);
        server.on("GET /event", Reply::Sse(vec![]));
        prompt_ok(&server, SES);
        let mut cfg = config(&server, root.to_str().unwrap());
        cfg.commit_reminder = true;
        cfg.repo_context = RepoContext::new(root.clone(), vec!["repo".into()]);

        let (result, lines) = run(cfg, CancellationToken::new()).await;
        let _ = std::fs::remove_dir_all(&root);
        result.unwrap();

        let prompts = server.requests_to("POST /session/ses_1/message");
        assert_eq!(prompts.len(), 2);
        let reminder = prompts[1].body["parts"][0]["text"].as_str().unwrap();
        assert!(reminder.starts_with("Please commit.\n"), "{reminder}");
        assert!(reminder.contains("new.txt"), "{reminder}");
        // Same model settings as the main prompt.
        assert_eq!(prompts[1].body["variant"], "high");

        let k = kinds(&lines);
        let system = k
            .iter()
            .position(|k| k == "system_message")
            .expect("reminder logged");
        assert_eq!(lines[system]["content"], reminder);
        assert_eq!(k.last().map(String::as_str), Some("done"));
    }

    #[tokio::test]
    async fn without_repos_there_is_no_commit_reminder() {
        // No repos at all: nothing to check.
        let server = FakeOpencode::start().await;
        server.healthy(SES);
        idle_after_prompt(&server, SES, 1);
        server.on("GET /event", Reply::Sse(vec![]));
        prompt_ok(&server, SES);
        let mut cfg = config(&server, "/tmp/wt");
        cfg.commit_reminder = true;
        let (result, _) = run(cfg, CancellationToken::new()).await;
        result.unwrap();
        assert_eq!(server.requests_to("POST /session/ses_1/message").len(), 1);
    }
}
