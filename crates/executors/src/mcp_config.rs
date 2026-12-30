//! Utilities for reading and writing external agent config files (not the server's own config).
//!
//! These helpers abstract over JSON vs TOML vs JSONC formats used by different agents.
//! JSONC (JSON with Comments) is supported with comment preservation using jsonc-parser's CST.

use std::{collections::HashMap, path::Path, sync::LazyLock};

use jsonc_parser::{
    ParseOptions,
    cst::{CstObject, CstRootNode},
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use tokio::fs;
use ts_rs::TS;

use crate::executors::{CodingAgent, ExecutorError, StandardCodingAgentExecutor};

fn is_jsonc_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("jsonc"))
}

static DEFAULT_MCP_JSON: &str = include_str!("../default_mcp.json");
pub static PRECONFIGURED_MCP_SERVERS: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str::<Value>(DEFAULT_MCP_JSON).expect("Failed to parse default MCP JSON")
});

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct McpConfig {
    servers: HashMap<String, serde_json::Value>,
    pub servers_path: Vec<String>,
    pub template: serde_json::Value,
    pub preconfigured: serde_json::Value,
    pub is_toml_config: bool,
}

impl McpConfig {
    pub fn new(
        servers_path: Vec<String>,
        template: serde_json::Value,
        preconfigured: serde_json::Value,
        is_toml_config: bool,
    ) -> Self {
        Self {
            servers: HashMap::new(),
            servers_path,
            template,
            preconfigured,
            is_toml_config,
        }
    }
    pub fn set_servers(&mut self, servers: HashMap<String, serde_json::Value>) {
        self.servers = servers;
    }
}

pub async fn read_agent_config(
    config_path: &std::path::Path,
    mcp_config: &McpConfig,
) -> Result<Value, ExecutorError> {
    if let Ok(file_content) = fs::read_to_string(config_path).await {
        if mcp_config.is_toml_config {
            if file_content.trim().is_empty() {
                return Ok(serde_json::json!({}));
            }
            let toml_val: toml::Value = toml::from_str(&file_content)?;
            let json_string = serde_json::to_string(&toml_val)?;
            Ok(serde_json::from_str(&json_string)?)
        } else if is_jsonc_file(config_path) {
            if file_content.trim().is_empty() {
                return Ok(serde_json::json!({}));
            }
            // Option: a file holding only comments parses as `None`.
            match jsonc_parser::parse_to_serde_value::<Option<Value>>(
                &file_content,
                &ParseOptions::default(),
            ) {
                Ok(Some(value)) => Ok(value),
                Ok(None) => Ok(serde_json::json!({})),
                Err(_) => Ok(serde_json::from_str(&file_content)?),
            }
        } else {
            Ok(serde_json::from_str(&file_content)?)
        }
    } else {
        Ok(mcp_config.template.clone())
    }
}

pub async fn write_agent_config(
    config_path: &std::path::Path,
    mcp_config: &McpConfig,
    config: &Value,
) -> Result<(), ExecutorError> {
    if mcp_config.is_toml_config {
        let toml_value: toml::Value = serde_json::from_str(&serde_json::to_string(config)?)?;
        let toml_content = toml::to_string_pretty(&toml_value)?;
        fs::write(config_path, toml_content).await?;
    } else if is_jsonc_file(config_path) {
        write_jsonc_preserving_comments(config_path, config).await?;
    } else {
        let json_content = serde_json::to_string_pretty(config)?;
        fs::write(config_path, json_content).await?;
    }
    Ok(())
}

async fn write_jsonc_preserving_comments(
    config_path: &std::path::Path,
    new_config: &Value,
) -> Result<(), ExecutorError> {
    let current_content = fs::read_to_string(config_path)
        .await
        .unwrap_or_else(|_| "{}".to_string());

    let output = update_jsonc_content(&current_content, new_config);

    fs::write(config_path, output).await?;
    Ok(())
}

fn update_jsonc_content(current_content: &str, new_config: &Value) -> String {
    let root = CstRootNode::parse(current_content, &ParseOptions::default())
        .unwrap_or_else(|_| CstRootNode::parse("{}", &ParseOptions::default()).unwrap());

    let root_obj = root.object_value_or_set();

    if let Some(obj) = new_config.as_object() {
        deep_merge_cst_object(&root_obj, obj);
    }

    root.to_string()
}

/// Recursively merges a serde_json Map into an existing CST object.
/// This preserves comments by navigating into existing nested objects rather than replacing them.
fn deep_merge_cst_object(cst_obj: &CstObject, new_obj: &Map<String, Value>) {
    let existing_keys: Vec<String> = cst_obj
        .properties()
        .iter()
        .filter_map(|p| p.name().and_then(|n| n.decoded_value().ok()))
        .collect();

    for key in &existing_keys {
        if !new_obj.contains_key(key)
            && let Some(prop) = cst_obj.get(key)
        {
            prop.remove();
        }
    }

    for (key, new_value) in new_obj {
        if let Some(prop) = cst_obj.get(key) {
            if let (Some(existing_obj), Some(new_obj_map)) =
                (prop.object_value(), new_value.as_object())
            {
                deep_merge_cst_object(&existing_obj, new_obj_map);
            } else {
                prop.set_value(serde_json_to_cst_input(new_value));
            }
        } else {
            cst_obj.append(key, serde_json_to_cst_input(new_value));
        }
    }
}

fn serde_json_to_cst_input(value: &Value) -> jsonc_parser::cst::CstInputValue {
    use jsonc_parser::cst::CstInputValue;

    match value {
        Value::Null => CstInputValue::Null,
        Value::Bool(b) => CstInputValue::Bool(*b),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                CstInputValue::Number(i.to_string())
            } else if let Some(f) = n.as_f64() {
                CstInputValue::Number(f.to_string())
            } else {
                CstInputValue::Number(n.to_string())
            }
        }
        Value::String(s) => CstInputValue::String(s.clone()),
        Value::Array(arr) => {
            CstInputValue::Array(arr.iter().map(serde_json_to_cst_input).collect())
        }
        Value::Object(obj) => CstInputValue::Object(
            obj.iter()
                .map(|(k, v)| (k.clone(), serde_json_to_cst_input(v)))
                .collect(),
        ),
    }
}

type ServerMap = Map<String, Value>;

fn is_http_server(s: &Map<String, Value>) -> bool {
    matches!(s.get("type").and_then(Value::as_str), Some("http"))
}

fn is_stdio(s: &Map<String, Value>) -> bool {
    !is_http_server(s) && s.get("command").is_some()
}

fn extract_meta(mut obj: ServerMap) -> (ServerMap, Option<Value>) {
    let meta = obj.remove("meta");
    (obj, meta)
}

fn attach_meta(mut obj: ServerMap, meta: Option<Value>) -> Value {
    if let Some(m) = meta {
        obj.insert("meta".to_string(), m);
    }
    Value::Object(obj)
}

fn ensure_header(headers: &mut Map<String, Value>, key: &str, val: &str) {
    match headers.get_mut(key) {
        Some(Value::String(_)) => {}
        _ => {
            headers.insert(key.to_string(), Value::String(val.to_string()));
        }
    }
}

fn transform_http_servers<F>(mut servers: ServerMap, mut f: F) -> ServerMap
where
    F: FnMut(Map<String, Value>) -> Map<String, Value>,
{
    for (_k, v) in servers.iter_mut() {
        if let Value::Object(s) = v
            && is_http_server(s)
        {
            let taken = std::mem::take(s);
            *s = f(taken);
        }
    }
    servers
}

// --- Adapters ---------------------------------------------------------------

fn adapt_passthrough(servers: ServerMap, meta: Option<Value>) -> Value {
    attach_meta(servers, meta)
}

fn adapt_gemini(servers: ServerMap, meta: Option<Value>) -> Value {
    let servers = transform_http_servers(servers, |mut s| {
        let url = s
            .remove("url")
            .unwrap_or_else(|| Value::String(String::new()));
        let mut headers = s
            .remove("headers")
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default();

        ensure_header(
            &mut headers,
            "Accept",
            "application/json, text/event-stream",
        );
        Map::from_iter([
            ("httpUrl".to_string(), url),
            ("headers".to_string(), Value::Object(headers)),
        ])
    });
    attach_meta(servers, meta)
}

fn adapt_cursor(servers: ServerMap, meta: Option<Value>) -> Value {
    let servers = transform_http_servers(servers, |mut s| {
        let url = s
            .remove("url")
            .unwrap_or_else(|| Value::String(String::new()));
        let headers = s
            .remove("headers")
            .unwrap_or_else(|| Value::Object(Default::default()));
        Map::from_iter([("url".to_string(), url), ("headers".to_string(), headers)])
    });
    attach_meta(servers, meta)
}

fn adapt_codex(mut servers: ServerMap, mut meta: Option<Value>) -> Value {
    servers.retain(|_, v| v.as_object().map(is_stdio).unwrap_or(false));

    if let Some(Value::Object(ref mut m)) = meta {
        m.retain(|k, _| servers.contains_key(k));
        servers.insert("meta".to_string(), Value::Object(std::mem::take(m)));
        meta = None; // already attached above
    }
    attach_meta(servers, meta)
}

fn adapt_opencode(servers: ServerMap, meta: Option<Value>) -> Value {
    let mut servers = transform_http_servers(servers, |mut s| {
        let url = s
            .remove("url")
            .unwrap_or_else(|| Value::String(String::new()));

        let mut headers = s
            .remove("headers")
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default();

        ensure_header(
            &mut headers,
            "Accept",
            "application/json, text/event-stream",
        );

        Map::from_iter([
            ("type".to_string(), Value::String("remote".to_string())),
            ("url".to_string(), url),
            ("headers".to_string(), Value::Object(headers)),
            ("enabled".to_string(), Value::Bool(true)),
        ])
    });

    for (_k, v) in servers.iter_mut() {
        if let Value::Object(s) = v
            && is_stdio(s)
        {
            let command_str = s
                .remove("command")
                .and_then(|v| match v {
                    Value::String(s) => Some(s),
                    _ => None,
                })
                .unwrap_or_default();

            let mut cmd_vec: Vec<Value> = Vec::new();
            if !command_str.is_empty() {
                cmd_vec.push(Value::String(command_str));
            }

            if let Some(arr) = s.remove("args").and_then(|v| match v {
                Value::Array(arr) => Some(arr),
                _ => None,
            }) {
                for a in arr {
                    match a {
                        Value::String(s) => cmd_vec.push(Value::String(s)),
                        other => cmd_vec.push(other), // fall back to raw value if not string
                    }
                }
            }

            let mut new_map = Map::new();
            new_map.insert("type".to_string(), Value::String("local".to_string()));
            new_map.insert("command".to_string(), Value::Array(cmd_vec));
            new_map.insert("enabled".to_string(), Value::Bool(true));
            *s = new_map;
        }
    }

    attach_meta(servers, meta)
}

fn adapt_copilot(mut servers: ServerMap, meta: Option<Value>) -> Value {
    for (_, value) in servers.iter_mut() {
        if let Value::Object(s) = value
            && !s.contains_key("tools")
        {
            s.insert(
                "tools".to_string(),
                Value::Array(vec![Value::String("*".to_string())]),
            );
        }
    }
    attach_meta(servers, meta)
}

enum Adapter {
    Passthrough,
    Gemini,
    Cursor,
    Codex,
    Opencode,
    Copilot,
}

fn apply_adapter(adapter: Adapter, canonical: Value) -> Value {
    let (servers_only, meta) = match canonical.as_object() {
        Some(map) => extract_meta(map.clone()),
        None => (ServerMap::new(), None),
    };

    match adapter {
        Adapter::Passthrough => adapt_passthrough(servers_only, meta),
        Adapter::Gemini => adapt_gemini(servers_only, meta),
        Adapter::Cursor => adapt_cursor(servers_only, meta),
        Adapter::Codex => adapt_codex(servers_only, meta),
        Adapter::Opencode => adapt_opencode(servers_only, meta),
        Adapter::Copilot => adapt_copilot(servers_only, meta),
    }
}

fn adapter_for(agent: &CodingAgent) -> Adapter {
    use Adapter::*;

    match agent {
        CodingAgent::ClaudeCode(_) | CodingAgent::Amp(_) | CodingAgent::Droid(_) => Passthrough,
        // Antigravity's `mcp_config.json` reads `command`/`args`/`env`, and
        // takes `url` as an alias for its own `serverUrl`.
        CodingAgent::Antigravity(_) => Passthrough,
        CodingAgent::QwenCode(_) | CodingAgent::Gemini(_) => Gemini,
        CodingAgent::CursorAgent(_) => Cursor,
        CodingAgent::Codex(_) => Codex,
        CodingAgent::Opencode(_) => Opencode,
        CodingAgent::Copilot(..) => Copilot,
        #[cfg(feature = "qa-mode")]
        CodingAgent::QaMock(_) => Passthrough, // QA mock doesn't need MCP
    }
}

impl CodingAgent {
    pub fn preconfigured_mcp(&self) -> Value {
        apply_adapter(adapter_for(self), PRECONFIGURED_MCP_SERVERS.clone())
    }
}

/// Name of the MCP server entry LR manages in agent configs.
pub const LR_SERVER_NAME: &str = "vibe_kanban";

/// Note written beside the entry so someone reading the config knows why it is
/// there. A sibling of the servers object, never a key inside the server
/// definition: Cursor hashes the definition to compute its approval id, so a
/// comment inside it would silently un-approve the server whenever the wording
/// changed.
pub const LR_CONFIG_NOTE: &str = "The vibe_kanban entry is managed by Loop Rodeo so agents can ask you questions. Remove it to opt out.";

/// Earlier wordings of [`LR_CONFIG_NOTE`], still found in configs written before
/// the rename. Ours to replace or remove, like the current one.
const LEGACY_LR_CONFIG_NOTES: &[&str] = &[
    "The vibe_kanban entry is managed by Vibe Kanban so agents can ask you questions. Remove it to opt out.",
];

/// The key the note lives under: the `"//": "..."` convention for a comment in a
/// plain JSON file.
const NOTE_KEY: &str = "//";

/// Whether this agent's config loader tolerates the sibling note key.
///
/// OpenCode validates its whole config against a strict schema and refuses to
/// start on an unrecognized key - `Unrecognized key: //` - so it gets no note.
/// Anything not listed here defaults to no note: a config the agent will not
/// load is a much worse outcome than a missing comment.
fn tolerates_note_key(agent: &CodingAgent) -> bool {
    matches!(
        agent,
        CodingAgent::ClaudeCode(_)
            | CodingAgent::Amp(_)
            | CodingAgent::Gemini(_)
            | CodingAgent::QwenCode(_)
            | CodingAgent::CursorAgent(_)
    )
}

/// Bring the note in line with `wanted`, returning whether the config changed.
///
/// Removal is the half that matters: LR wrote the note into every JSON config it
/// touched, including OpenCode's, where it is a hard startup error. The fix has
/// to clean up after itself or those users stay broken. Only LR's own wording is
/// removed - a hand-written `//` entry belongs to the user.
fn sync_note(config: &mut Value, wanted: bool) -> bool {
    let Some(root) = config.as_object_mut() else {
        return false;
    };
    let note = root.get(NOTE_KEY).and_then(Value::as_str);
    let current = note == Some(LR_CONFIG_NOTE);
    let ours = current || note.is_some_and(|n| LEGACY_LR_CONFIG_NOTES.contains(&n));

    match (wanted, current, ours) {
        (true, false, _) => {
            root.insert(
                NOTE_KEY.to_string(),
                Value::String(LR_CONFIG_NOTE.to_string()),
            );
            true
        }
        (false, _, true) => {
            root.remove(NOTE_KEY);
            true
        }
        _ => false,
    }
}

/// For tests that start a real agent (`crate::recording`): a test binary has no
/// MCP sibling, and the fallback would run the published npm package, so they
/// point this at the cargo target directory instead.
#[cfg(test)]
pub(crate) static MCP_BINARY_DIR_FOR_TESTS: std::sync::OnceLock<std::path::PathBuf> =
    std::sync::OnceLock::new();

/// The command that starts LR's MCP server, in canonical `{command, args}` form.
///
/// Prefers an MCP binary beside the running executable so the tools offered match
/// the server that is running. Only falls back to the published package when there
/// is no sibling, since otherwise a development build would be shadowed by
/// whatever is on npm and the tool set would quietly differ.
fn vibe_kanban_canonical_server() -> Value {
    let sibling_dir = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf));
    #[cfg(test)]
    let sibling_dir = MCP_BINARY_DIR_FOR_TESTS.get().cloned().or(sibling_dir);
    let server = canonical_server_in(sibling_dir.as_deref());
    if server["command"] == "npx" {
        tracing::warn!(
            dir = ?sibling_dir,
            "No Loop Rodeo MCP binary beside the server; agents get the published npm package, whose tools may not match this build"
        );
    }
    server
}

/// The `--mcp-config` value for agents that take LR's server per launch.
///
/// Handing the server over on the command line, rather than through a config
/// file the agent reads later, ties the agent to the LR that launched it: the
/// path is resolved from this process's own executable at spawn time, so it
/// cannot go stale when a checkout is moved or rebuilt, and two LR instances on
/// one machine cannot overwrite each other's entry. Claude Code gives a
/// `--mcp-config` server precedence over a same-named entry in `~/.claude.json`.
pub fn vibe_kanban_mcp_config_arg() -> String {
    serde_json::json!({ "mcpServers": { LR_SERVER_NAME: vibe_kanban_canonical_server() } })
        .to_string()
}

/// Agents that receive LR's server per launch (see
/// [`vibe_kanban_mcp_config_arg`]) and so must not have it written into their
/// config file.
fn registered_per_launch(agent: &CodingAgent) -> bool {
    matches!(agent, CodingAgent::ClaudeCode(_))
}

/// The names the MCP binary goes by: `vibe-kanban-mcp` once packaged for npm,
/// `mcp_task_server` in a cargo target directory.
const MCP_BINARY_NAMES: [&str; 2] = ["vibe-kanban-mcp", "mcp_task_server"];

/// Split out from [`vibe_kanban_canonical_server`] so the fallback is testable.
/// Silently falling back to the published package is the single most confusing
/// failure mode here - the tool set differs from the running server, and it looks
/// exactly like the agent ignoring the tool - so it is worth pinning.
fn canonical_server_in(dir: Option<&Path>) -> Value {
    if let Some(dir) = dir {
        for name in MCP_BINARY_NAMES {
            let candidate = dir.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
            if candidate.is_file() {
                return serde_json::json!({
                    "command": candidate.to_string_lossy(),
                    "args": [],
                });
            }
        }
    }

    serde_json::json!({ "command": "npx", "args": ["-y", "vibe-kanban@latest", "--mcp"] })
}

/// LR's MCP server definition in the shape this agent expects.
///
/// Built by running the canonical form through the same adapter as the
/// preconfigured servers, so each agent gets its own spelling - OpenCode wants
/// `{type: "local", command: [..]}`, Codex only accepts stdio, and so on - rather
/// than a hand-written shape that would fail to load for some of them.
pub fn vibe_kanban_server_definition(agent: &CodingAgent) -> Option<Value> {
    let canonical = serde_json::json!({ LR_SERVER_NAME: vibe_kanban_canonical_server() });
    apply_adapter(adapter_for(agent), canonical)
        .get(LR_SERVER_NAME)
        .cloned()
}

fn servers_at_path<'a>(config: &'a Value, path: &[String]) -> Option<&'a Map<String, Value>> {
    let mut current = config;
    for part in path {
        current = current.get(part)?;
    }
    current.as_object()
}

fn servers_at_path_mut<'a>(
    config: &'a mut Value,
    path: &[String],
) -> Option<&'a mut Map<String, Value>> {
    let mut current = config;
    for part in path {
        current = current.get_mut(part)?;
    }
    current.as_object_mut()
}

/// The keys of a server definition that say which program runs. Only these are
/// refreshed in an existing entry; anything else in it (`env`, `enabled`, ...)
/// may be the user's.
const LAUNCH_KEYS: [&str; 2] = ["command", "args"];

/// The program and arguments an entry launches, across the agents' spellings:
/// `{command: "prog", args: [..]}` or OpenCode's `{command: ["prog", ..]}`.
fn entry_argv(entry: &Value) -> Option<(String, Vec<String>)> {
    let strings = |v: &Value| -> Vec<String> {
        v.as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default()
    };
    match entry.get("command")? {
        Value::String(program) => Some((
            program.clone(),
            entry.get("args").map(strings).unwrap_or_default(),
        )),
        command @ Value::Array(_) => {
            let mut argv = strings(command).into_iter();
            Some((argv.next()?, argv.collect()))
        }
        _ => None,
    }
}

/// Whether an existing entry is one LR wrote, as opposed to one the user
/// pointed somewhere deliberately: it runs one of LR's MCP binaries or the
/// published package. Only LR's own entries are kept up to date.
fn is_lr_written(entry: &Value) -> bool {
    let Some((program, args)) = entry_argv(entry) else {
        return false;
    };
    // The stem drops `.exe` / `.cmd`; none of the names contain a dot.
    let stem = Path::new(&program)
        .file_stem()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    if MCP_BINARY_NAMES.contains(&stem) {
        return true;
    }
    stem == "npx"
        && args
            .iter()
            .any(|a| a == "vibe-kanban" || a.starts_with("vibe-kanban@"))
}

/// Insert `definition` under `LR_SERVER_NAME` at `path`, creating the path as
/// needed. Returns whether the config changed.
///
/// An existing entry that LR wrote is brought up to date: it holds an absolute
/// path to whichever LR build first registered it, and a path that outlives its
/// checkout (moved, renamed, cleaned) makes every later agent start without the
/// tools while appearing to run normally. Only the launch keys are rewritten,
/// so the entry is left alone once it is current. Cursor's approval hash does
/// change with them, which is why its approval pass runs after this one.
/// An entry that runs anything else is the user's and is never touched.
pub fn register_lr_server(config: &mut Value, path: &[String], definition: Value) -> bool {
    if path.is_empty() {
        return false;
    }
    if let Some(existing) = servers_at_path(config, path).and_then(|s| s.get(LR_SERVER_NAME)) {
        if !is_lr_written(existing) || !existing.is_object() {
            return false;
        }
        let stale = LAUNCH_KEYS
            .iter()
            .any(|key| existing.get(key) != definition.get(key));
        if !stale {
            return false;
        }
        let entry = servers_at_path_mut(config, path)
            .and_then(|s| s.get_mut(LR_SERVER_NAME))
            .and_then(Value::as_object_mut)
            .expect("checked above");
        for key in LAUNCH_KEYS {
            match definition.get(key) {
                Some(value) => entry.insert(key.to_string(), value.clone()),
                None => entry.remove(key),
            };
        }
        return true;
    }

    if !config.is_object() {
        *config = serde_json::json!({});
    }

    let mut current = config;
    for part in path {
        if !current.get(part).map(Value::is_object).unwrap_or(false) {
            current
                .as_object_mut()
                .expect("object by construction")
                .insert(part.to_string(), serde_json::json!({}));
        }
        current = current.get_mut(part).expect("just inserted");
    }

    current
        .as_object_mut()
        .expect("object by construction")
        .insert(LR_SERVER_NAME.to_string(), definition);
    true
}

/// Ensure LR's MCP server is registered in this agent's config, so the agent can
/// reach the user through `ask_user_question`.
///
/// Returns whether the config was changed. Agents that take the server per
/// launch (Claude Code, via `--mcp-config`) are skipped: writing a machine-wide
/// file on their behalf is what let a stale path outlive its checkout.
pub async fn ensure_lr_server_registered(agent: &CodingAgent) -> Result<bool, ExecutorError> {
    if registered_per_launch(agent) {
        return Ok(false);
    }
    let Some(config_path) = agent.default_mcp_config_path() else {
        return Ok(false);
    };
    let Some(definition) = vibe_kanban_server_definition(agent) else {
        return Ok(false);
    };
    let mcpc = agent.get_mcp_config();

    let mut config = match fs::read_to_string(&config_path).await {
        Ok(content) if content.trim().is_empty() => serde_json::json!({}),
        Ok(_) => match read_agent_config(&config_path, &mcpc).await {
            Ok(value) => value,
            Err(err) => {
                // Never overwrite a config that will not parse; that would
                // discard the user's other servers.
                tracing::warn!(
                    error = %err,
                    path = %config_path.display(),
                    "Agent MCP config is unreadable; leaving it untouched"
                );
                return Ok(false);
            }
        },
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => serde_json::json!({}),
        Err(err) => return Err(ExecutorError::Io(err)),
    };

    let registered = register_lr_server(&mut config, &mcpc.servers_path, definition);

    // TOML has no place for a loose note key, and a stray top-level string would
    // be a parse hazard rather than a help.
    let note_wanted = !mcpc.is_toml_config && tolerates_note_key(agent);
    // Run even when the server was already registered: that is the path an
    // already-noted config takes, and a note we should not have written has to
    // come back out.
    let note_changed = sync_note(&mut config, note_wanted);

    if !registered && !note_changed {
        return Ok(false);
    }

    if let Some(parent) = config_path.parent() {
        fs::create_dir_all(parent).await?;
    }
    write_agent_config(&config_path, &mcpc, &config).await?;
    if registered {
        tracing::info!(
            path = %config_path.display(),
            "Registered (or refreshed) the Loop Rodeo MCP server so the agent can ask questions"
        );
    } else {
        tracing::info!(
            path = %config_path.display(),
            "Removed the Loop Rodeo note; this agent rejects unknown config keys"
        );
    }
    Ok(true)
}

#[cfg(test)]
mod lr_server_tests {
    use super::*;
    use crate::executors::CodingAgent;

    /// Agent structs have no Default, and the fields are irrelevant here: only
    /// the enum variant selects the adapter.
    fn agent(json: serde_json::Value) -> CodingAgent {
        serde_json::from_value(json).expect("agent should deserialize")
    }

    fn definition() -> Value {
        serde_json::json!({ "command": "/opt/lr/vibe-kanban-mcp", "args": [] })
    }

    #[test]
    fn registers_at_the_agents_own_servers_path() {
        // Each agent keeps its servers somewhere different; registration must
        // follow the agent's own path rather than assume `mcpServers`.
        for path in [
            vec!["mcpServers".to_string()],
            vec!["mcp".to_string()],
            vec!["mcp_servers".to_string()],
            vec!["amp.mcpServers".to_string()],
        ] {
            let mut config = serde_json::json!({});
            assert!(register_lr_server(&mut config, &path, definition()));

            let servers = servers_at_path(&config, &path).expect("servers object");
            assert!(
                servers.contains_key(LR_SERVER_NAME),
                "expected registration at {path:?}, got {config}"
            );
        }
    }

    #[test]
    fn keeps_the_users_other_servers() {
        let path = vec!["mcpServers".to_string()];
        let mut config = serde_json::json!({
            "mcpServers": { "playwright": { "command": "npx", "args": ["@playwright/mcp@latest"] } }
        });
        assert!(register_lr_server(&mut config, &path, definition()));

        assert_eq!(config["mcpServers"]["playwright"]["command"], "npx");
        assert!(config["mcpServers"][LR_SERVER_NAME].is_object());
    }

    /// Rewriting an existing entry would change Cursor's approval hash, which is
    /// computed over the server definition, silently un-approving it everywhere.
    #[test]
    fn leaves_an_existing_entry_untouched() {
        let path = vec!["mcpServers".to_string()];
        let mut config = serde_json::json!({
            "mcpServers": { LR_SERVER_NAME: { "command": "my-own-build" } }
        });
        assert!(!register_lr_server(&mut config, &path, definition()));
        assert_eq!(
            config["mcpServers"][LR_SERVER_NAME]["command"],
            "my-own-build"
        );
    }

    /// The failure that prompted this: an entry written by a build whose
    /// checkout was later renamed. The agent got ENOENT and ran without tools.
    #[test]
    fn refreshes_a_stale_entry_that_lr_wrote() {
        let path = vec!["mcpServers".to_string()];
        let mut config = serde_json::json!({
            "mcpServers": { LR_SERVER_NAME: {
                "command": "/home/me/old-checkout/target/release/mcp_task_server",
                "args": [],
                "env": { "RUST_LOG": "debug" }
            } }
        });
        assert!(register_lr_server(&mut config, &path, definition()));

        let entry = &config["mcpServers"][LR_SERVER_NAME];
        assert_eq!(entry["command"], "/opt/lr/vibe-kanban-mcp");
        // Only the launch keys are ours; the rest may be the user's.
        assert_eq!(entry["env"]["RUST_LOG"], "debug");

        // Once current, it is left alone - no rewrite on every launch.
        assert!(!register_lr_server(&mut config, &path, definition()));
    }

    #[test]
    fn refreshes_the_published_package_fallback() {
        let path = vec!["mcpServers".to_string()];
        let mut config = serde_json::json!({
            "mcpServers": { LR_SERVER_NAME: {
                "command": "npx", "args": ["-y", "vibe-kanban@latest", "--mcp"]
            } }
        });
        assert!(register_lr_server(&mut config, &path, definition()));
        assert_eq!(
            config["mcpServers"][LR_SERVER_NAME],
            definition(),
            "the fallback's args must not survive the refresh"
        );
    }

    /// OpenCode spells the launch as one argv array under `command`.
    #[test]
    fn refreshes_a_stale_opencode_entry() {
        let opencode = agent(serde_json::json!({ "OPENCODE": {} }));
        let path = vec!["mcp".to_string()];
        let mut config = serde_json::json!({
            "mcp": { LR_SERVER_NAME: {
                "type": "local",
                "command": ["/gone/mcp_task_server"],
                "enabled": true
            } }
        });
        let current = vibe_kanban_server_definition(&opencode).expect("definition");
        assert!(register_lr_server(&mut config, &path, current.clone()));
        assert_eq!(config["mcp"][LR_SERVER_NAME], current);
    }

    #[test]
    fn recognises_only_lr_launches_as_its_own() {
        for entry in [
            serde_json::json!({ "command": "/x/target/release/mcp_task_server" }),
            serde_json::json!({ "command": "/opt/lr/vibe-kanban-mcp", "args": [] }),
            serde_json::json!({ "command": "npx", "args": ["-y", "vibe-kanban", "--mcp"] }),
            serde_json::json!({ "command": ["/x/mcp_task_server"] }),
        ] {
            assert!(is_lr_written(&entry), "should be LR's: {entry}");
        }
        for entry in [
            serde_json::json!({ "command": "my-own-build" }),
            serde_json::json!({ "command": "npx", "args": ["-y", "some-other-mcp"] }),
            serde_json::json!({ "url": "http://localhost:1234/mcp" }),
        ] {
            assert!(!is_lr_written(&entry), "should be the user's: {entry}");
        }
    }

    /// Claude Code gets the server through `--mcp-config` at spawn, so LR must
    /// not also write it into the machine-wide `~/.claude.json`.
    #[test]
    fn claude_code_is_registered_per_launch_not_in_its_config_file() {
        assert!(registered_per_launch(&agent(
            serde_json::json!({ "CLAUDE_CODE": {} })
        )));
        assert!(!registered_per_launch(&agent(
            serde_json::json!({ "CURSOR_AGENT": {} })
        )));

        let arg: Value = serde_json::from_str(&vibe_kanban_mcp_config_arg()).expect("valid JSON");
        assert!(
            arg["mcpServers"][LR_SERVER_NAME]["command"].is_string(),
            "got {arg}"
        );
    }

    #[test]
    fn registration_is_idempotent() {
        let path = vec!["mcpServers".to_string()];
        let mut config = serde_json::json!({});
        assert!(register_lr_server(&mut config, &path, definition()));
        let after_first = config.clone();
        assert!(!register_lr_server(&mut config, &path, definition()));
        assert_eq!(config, after_first);
    }

    #[test]
    fn the_note_is_never_inside_the_server_definition() {
        let path = vec!["mcpServers".to_string()];
        let mut config = serde_json::json!({});
        register_lr_server(&mut config, &path, definition());
        assert!(
            config["mcpServers"][LR_SERVER_NAME].get("//").is_none(),
            "a note inside the definition would change Cursor's approval hash"
        );
    }

    /// OpenCode validates its whole config against a schema and dies with
    /// `Unrecognized key: //` rather than ignoring the note, so it must never be
    /// written there.
    #[test]
    fn opencode_gets_no_note_key() {
        assert!(!tolerates_note_key(&agent(
            serde_json::json!({ "OPENCODE": {} })
        )));
        assert!(tolerates_note_key(&agent(
            serde_json::json!({ "CLAUDE_CODE": {} })
        )));
    }

    #[test]
    fn the_note_is_added_once_and_taken_back_out() {
        let mut config = serde_json::json!({ "mcp": {} });
        assert!(sync_note(&mut config, true));
        assert_eq!(config[NOTE_KEY], LR_CONFIG_NOTE);
        // Already ours: nothing to write, so no needless rewrite of the file.
        assert!(!sync_note(&mut config, true));

        // The repair path for configs LR already broke.
        assert!(sync_note(&mut config, false));
        assert!(config.get(NOTE_KEY).is_none());
        assert!(!sync_note(&mut config, false));
    }

    /// Dropping the key from the in-memory value is only half the repair - the
    /// JSONC writer merges into the existing file, so it has to carry the
    /// deletion through to disk.
    #[test]
    fn removing_the_note_survives_the_jsonc_writer() {
        let existing = r#"{
  // the user's own comment
  "//": "The vibe_kanban entry is managed by Vibe Kanban so agents can ask you questions. Remove it to opt out.",
  "mcp": { "vibe_kanban": { "type": "local" } }
}"#;
        let mut config: Value =
            jsonc_parser::parse_to_serde_value(existing, &ParseOptions::default()).unwrap();
        assert!(sync_note(&mut config, false));

        let written = update_jsonc_content(existing, &config);
        assert!(!written.contains("\"//\""), "got {written}");
        assert!(written.contains("the user's own comment"), "got {written}");
        assert!(written.contains("vibe_kanban"), "got {written}");
    }

    /// Configs written before the rename carry the old wording. It is still
    /// ours: reworded where a note is wanted, removed where it is not.
    #[test]
    fn the_old_wording_of_the_note_is_still_ours() {
        let legacy = LEGACY_LR_CONFIG_NOTES[0];
        let mut config = serde_json::json!({ "//": legacy });
        assert!(sync_note(&mut config, true));
        assert_eq!(config[NOTE_KEY], LR_CONFIG_NOTE);

        let mut config = serde_json::json!({ "//": legacy });
        assert!(sync_note(&mut config, false));
        assert!(config.get(NOTE_KEY).is_none());
    }

    /// A `//` entry we did not write is the user's; dropping it would be LR
    /// editing a config it does not own.
    #[test]
    fn a_hand_written_note_is_left_alone() {
        let mut config = serde_json::json!({ "//": "my own comment" });
        assert!(!sync_note(&mut config, false));
        assert_eq!(config[NOTE_KEY], "my own comment");
    }

    /// Falling back to the published package means the agent gets a different
    /// tool set from the server that is running, and the failure is
    /// indistinguishable from the agent ignoring the tool. `make dev-server` and
    /// `make release-server` build the sibling binary to prevent it.
    #[test]
    fn prefers_a_sibling_mcp_binary_over_the_published_package() {
        let dir = std::env::temp_dir().join(format!("lr-mcp-probe-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");

        // Nothing beside the executable: fall back to npx.
        let fallback = canonical_server_in(Some(&dir));
        assert_eq!(fallback["command"], "npx");
        assert_eq!(canonical_server_in(None)["command"], "npx");

        // A cargo build leaves `mcp_task_server`; a packaged build leaves
        // `vibe-kanban-mcp`. Either should win over npx.
        for name in MCP_BINARY_NAMES {
            let binary = dir.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
            std::fs::write(&binary, b"").expect("write probe binary");

            let chosen = canonical_server_in(Some(&dir));
            assert_eq!(
                chosen["command"].as_str(),
                binary.to_str(),
                "expected the sibling binary to win, got {chosen}"
            );
            assert_eq!(chosen["args"], serde_json::json!([]));
            std::fs::remove_file(&binary).expect("cleanup");
        }

        std::fs::remove_dir_all(&dir).ok();
    }

    /// OpenCode will not load a server written in the `{command, args}` shape:
    /// it wants `{type: "local", command: [..]}`. Going through the agent's own
    /// adapter is what keeps each spelling correct.
    #[test]
    fn definitions_are_shaped_for_the_target_agent() {
        let opencode = agent(serde_json::json!({ "OPENCODE": {} }));
        let definition = vibe_kanban_server_definition(&opencode).expect("opencode definition");
        assert_eq!(definition["type"], "local");
        assert!(
            definition["command"].is_array(),
            "opencode expects an argv array, got {definition}"
        );

        // Passthrough agents keep the canonical stdio shape.
        let claude = agent(serde_json::json!({ "CLAUDE_CODE": {} }));
        let definition = vibe_kanban_server_definition(&claude).expect("claude definition");
        assert!(definition["command"].is_string(), "got {definition}");
    }
}
