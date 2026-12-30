//! A real `server` process per test, isolated from any real install.
//!
//! Every directory the server writes to (assets/database, worktrees, cache,
//! `$HOME`) lives in a temporary directory that is deleted with the
//! [`TestServer`]. Variables inherited from the shell that would point the
//! server somewhere real — `BACKEND_PORT`, `HOST`, the D-Bus session used for
//! desktop notifications — are overridden.

use std::{
    io::Read,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::OnceLock,
    time::{Duration, Instant},
};

use futures_util::StreamExt;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};
use tempfile::TempDir;
use tokio_tungstenite::{connect_async, tungstenite::Message};

const READY_TIMEOUT: Duration = Duration::from_secs(30);

pub struct TestServer {
    child: Child,
    dir: TempDir,
    pub base: String,
    pub http: reqwest::Client,
}

impl TestServer {
    pub async fn start() -> Self {
        Self::start_with(&[]).await
    }

    /// Start with extra environment variables, e.g. a slower mock agent.
    pub async fn start_with(env: &[(&str, &str)]) -> Self {
        let dir = tempfile::Builder::new()
            .prefix("lr-api-test-")
            .tempdir_in(sandbox_parent())
            .expect("tempdir");
        for sub in ["assets", "tmp", "cache", "home", "repos"] {
            std::fs::create_dir_all(dir.path().join(sub)).unwrap();
        }
        std::fs::write(
            dir.path().join("home/.gitconfig"),
            "[user]\n\tname = LR Test\n\temail = lr-test@example.com\n[init]\n\tdefaultBranch = main\n",
        )
        .unwrap();
        std::fs::write(dir.path().join("assets/config.json"), config_template()).unwrap();

        let (child, port) = spawn_server(dir.path(), env);
        Self {
            child,
            dir,
            base: format!("http://127.0.0.1:{port}"),
            http: reqwest::Client::new(),
        }
    }

    pub fn root(&self) -> &Path {
        self.dir.path()
    }

    pub fn url(&self, path: &str) -> String {
        format!("{}/api{path}", self.base)
    }

    pub fn ws_url(&self, path: &str) -> String {
        format!("{}/api{path}", self.base.replacen("http", "ws", 1))
    }

    /// The raw response, for asserting on status codes.
    pub async fn request(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<Value>,
    ) -> reqwest::Response {
        let mut req = self.http.request(method, self.url(path));
        if let Some(body) = body {
            req = req.json(&body);
        }
        req.send().await.expect("request")
    }

    /// The full `ApiResponse` envelope, whatever its `success`.
    pub async fn envelope(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<Value>,
    ) -> Value {
        let resp = self.request(method.clone(), path, body).await;
        let status = resp.status();
        let text = resp.text().await.unwrap();
        serde_json::from_str(&text)
            .unwrap_or_else(|_| panic!("{method} {path} -> {status}: not JSON: {text}"))
    }

    /// `data` of a successful `ApiResponse`; panics with the message otherwise.
    pub async fn call<T: DeserializeOwned>(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<Value>,
    ) -> T {
        let env = self.envelope(method.clone(), path, body).await;
        assert_eq!(env["success"], json!(true), "{method} {path} failed: {env}");
        serde_json::from_value(env["data"].clone()).expect("data shape")
    }

    pub async fn get<T: DeserializeOwned>(&self, path: &str) -> T {
        self.call(reqwest::Method::GET, path, None).await
    }

    pub async fn post<T: DeserializeOwned>(&self, path: &str, body: Value) -> T {
        self.call(reqwest::Method::POST, path, Some(body)).await
    }

    pub async fn put<T: DeserializeOwned>(&self, path: &str, body: Value) -> T {
        self.call(reqwest::Method::PUT, path, Some(body)).await
    }

    /// A fresh git repo with one commit on `main`, inside this server's temp
    /// directory. Files without a source-code extension are invisible to the
    /// QA mock agent, which otherwise deletes and edits random files; see
    /// `executors::executors::qa_mock`.
    pub fn git_repo(&self, name: &str, files: &[(&str, &str)]) -> PathBuf {
        let path = self.root().join("repos").join(name);
        std::fs::create_dir_all(&path).unwrap();
        self.git(&path, &["init", "-q", "-b", "main"]);
        for (file, content) in files {
            std::fs::write(path.join(file), content).unwrap();
        }
        self.git(&path, &["add", "-A"]);
        self.git(&path, &["commit", "-q", "--allow-empty", "-m", "initial"]);
        path
    }

    /// Run git as the server's user would (same `$HOME`).
    pub fn git(&self, cwd: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .args(args)
            .current_dir(cwd)
            .env("HOME", self.root().join("home"))
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .output()
            .expect("git");
        assert!(
            out.status.success(),
            "git {args:?} in {cwd:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    }

    pub fn log(&self) -> String {
        std::fs::read_to_string(self.root().join("server.log")).unwrap_or_default()
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        // SIGTERM: the server shuts down cleanly on it (see `shutdown_signal`
        // in main.rs) and exits normally, which is what writes its coverage
        // profile when the tests run under `cargo llvm-cov`.
        let _ = nix::sys::signal::kill(
            nix::unistd::Pid::from_raw(self.child.id() as i32),
            nix::sys::signal::Signal::SIGTERM,
        );
        stop_within(&mut self.child, SHUTDOWN_TIMEOUT);
        if std::thread::panicking() {
            let log = self.log();
            let tail: Vec<&str> = log.lines().rev().take(60).collect();
            eprintln!("---- server log (last 60 lines) ----");
            for line in tail.into_iter().rev() {
                eprintln!("{line}");
            }
        }
    }
}

const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(10);

/// Wait for a child that has been asked to exit; kill it if it doesn't within
/// `timeout`. A killed process never writes its coverage profile, so a server
/// killed here shows up as uncovered code.
fn stop_within(child: &mut Child, timeout: Duration) {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        match child.try_wait() {
            Ok(Some(_)) | Err(_) => return,
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
        }
    }
    eprintln!(
        "child {} did not exit within {timeout:?}; killing it",
        child.id()
    );
    let _ = child.kill();
    let _ = child.wait();
}

/// `/var/tmp` where it exists: on a real disk, unlike `/tmp` (tmpfs on many
/// Linux machines), where fsync is free and SQLite commit races never show.
fn sandbox_parent() -> PathBuf {
    let var_tmp = PathBuf::from("/var/tmp");
    if var_tmp.is_dir() {
        var_tmp
    } else {
        std::env::temp_dir()
    }
}

fn spawn_server(root: &Path, extra_env: &[(&str, &str)]) -> (Child, u16) {
    let log_path = root.join("server.log");
    let log = std::fs::File::create(&log_path).unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_server"));
    cmd.current_dir(root)
        .env("LR_ASSET_DIR", root.join("assets"))
        .env("LR_TEMP_DIR", root.join("tmp"))
        .env("LR_CACHE_DIR", root.join("cache"))
        .env("HOME", root.join("home"))
        .env("XDG_CONFIG_HOME", root.join("home/.config"))
        .env("XDG_DATA_HOME", root.join("home/.local/share"))
        .env("BACKEND_PORT", "0")
        .env("HOST", "127.0.0.1")
        .env("LR_QA_MOCK_LINE_DELAY_SECS", "0")
        .env("RUST_LOG", "debug")
        .env_remove("PORT")
        // Would point agent config (MCP servers) or `gh` at the real ones.
        .env_remove("CODEX_HOME")
        .env_remove("GH_CONFIG_DIR")
        .env_remove("GH_TOKEN")
        .env_remove("GITHUB_TOKEN")
        .env_remove("DBUS_SESSION_BUS_ADDRESS")
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .stdin(Stdio::null())
        .stdout(log.try_clone().unwrap())
        .stderr(log);
    // When this test itself runs under a LR agent, these identify *that*
    // agent's task; the server under test must not inherit them.
    for (key, _) in std::env::vars() {
        if key.starts_with("LR_")
            && !matches!(
                key.as_str(),
                "LR_ASSET_DIR" | "LR_TEMP_DIR" | "LR_CACHE_DIR" | "LR_QA_MOCK_LINE_DELAY_SECS"
            )
        {
            cmd.env_remove(key);
        }
    }
    cmd.envs(extra_env.iter().copied());
    let mut child = cmd.spawn().expect("spawn server");

    let started = Instant::now();
    loop {
        let mut text = String::new();
        std::fs::File::open(&log_path)
            .unwrap()
            .read_to_string(&mut text)
            .unwrap();
        if let Some(port) = parse_port(&text) {
            return (child, port);
        }
        if let Some(status) = child.try_wait().unwrap() {
            panic!("server exited with {status} before listening:\n{text}");
        }
        if started.elapsed() > READY_TIMEOUT {
            let _ = child.kill();
            panic!("server did not start within {READY_TIMEOUT:?}:\n{text}");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn parse_port(log: &str) -> Option<u16> {
    let marker = "Server running on http://127.0.0.1:";
    let start = log.find(marker)? + marker.len();
    let digits: String = log[start..]
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    digits.parse().ok()
}

/// The config every test server starts with: the server's own defaults (so
/// this never goes stale when fields are added), with onboarding done and
/// anything that reaches outside the sandbox — desktop notifications,
/// sounds — switched off. Produced once per test binary by
/// letting a throwaway server write its default config.
fn config_template() -> &'static str {
    static TEMPLATE: OnceLock<String> = OnceLock::new();
    TEMPLATE.get_or_init(|| {
        let dir = tempfile::tempdir().unwrap();
        for sub in ["assets", "tmp", "cache", "home"] {
            std::fs::create_dir_all(dir.path().join(sub)).unwrap();
        }
        let (mut child, _) = spawn_server(dir.path(), &[]);
        let _ = child.kill();
        let _ = child.wait();
        let raw = std::fs::read_to_string(dir.path().join("assets/config.json"))
            .expect("server writes config.json at startup");
        let mut config: Value = serde_json::from_str(&raw).unwrap();
        config["disclaimer_acknowledged"] = json!(true);
        config["onboarding_acknowledged"] = json!(true);
        config["notifications"]["sound_enabled"] = json!(false);
        config["notifications"]["push_enabled"] = json!(false);
        serde_json::to_string_pretty(&config).unwrap()
    })
}

/// Poll `check` until it returns `Some`, or panic after `timeout`.
pub async fn eventually<T, F, Fut>(what: &str, timeout: Duration, mut check: F) -> T
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Option<T>>,
{
    let started = Instant::now();
    loop {
        if let Some(v) = check().await {
            return v;
        }
        assert!(
            started.elapsed() < timeout,
            "timed out after {timeout:?} waiting for {what}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// A project with one repo, as the UI creates it.
pub struct Fixture {
    pub project_id: String,
    pub repo_id: String,
    pub repo_path: PathBuf,
}

impl TestServer {
    pub async fn project_with_repo(&self, name: &str, files: &[(&str, &str)]) -> Fixture {
        let repo_path = self.git_repo(name, files);
        let project: Value = self
            .post(
                "/projects",
                json!({
                    "name": name,
                    "repositories": [{
                        "display_name": name,
                        "git_repo_path": repo_path,
                    }],
                }),
            )
            .await;
        let project_id = project["id"].as_str().unwrap().to_string();
        let repos: Vec<Value> = self
            .get(&format!("/projects/{project_id}/repositories"))
            .await;
        Fixture {
            project_id,
            repo_id: repos[0]["id"].as_str().unwrap().to_string(),
            repo_path,
        }
    }

    pub async fn create_task(&self, project_id: &str, title: &str) -> Value {
        self.post(
            "/tasks",
            json!({
                "project_id": project_id,
                "title": title,
                "description": null,
                "status": null,
                "parent_workspace_id": null,
                "image_ids": null,
            }),
        )
        .await
    }
}

type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// The client side of a `/…/stream/ws` JSON-patch stream, folded into a
/// document the way the UI's `applyUpsertPatch` does (a `replace` of a missing
/// key becomes an `add`).
pub struct PatchStream {
    ws: Socket,
    pub doc: Value,
    ready: bool,
    pub finished: bool,
}

impl PatchStream {
    /// Connect to a stream that starts with a snapshot and `{"Ready":true}`,
    /// and wait for the snapshot.
    pub async fn connect(server: &TestServer, path: &str) -> Self {
        let mut stream = Self::open(server, path).await;
        stream.until("initial snapshot", |s| s.ready).await;
        stream
    }

    /// Connect without waiting for anything (log streams send no `Ready`;
    /// they end with `{"finished":true}`).
    pub async fn open(server: &TestServer, path: &str) -> Self {
        let (ws, _) = connect_async(server.ws_url(path))
            .await
            .expect("ws connect");
        Self {
            ws,
            doc: json!({}),
            ready: false,
            finished: false,
        }
    }

    /// Apply incoming messages until `done` holds, or panic after 10s.
    pub async fn until(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while !done(self) {
            let msg = tokio::time::timeout_at(deadline, self.ws.next())
                .await
                .unwrap_or_else(|_| panic!("timed out waiting for {what}; doc = {}", self.doc))
                .expect("stream ended")
                .expect("ws error");
            if let Message::Text(text) = msg {
                self.apply(&serde_json::from_str(&text).unwrap());
            }
        }
    }

    /// Keep applying messages until none arrive for `quiet`.
    pub async fn settle(&mut self, quiet: Duration) {
        while let Ok(Some(Ok(msg))) = tokio::time::timeout(quiet, self.ws.next()).await {
            if let Message::Text(text) = msg {
                self.apply(&serde_json::from_str(&text).unwrap());
            }
        }
    }

    fn apply(&mut self, msg: &Value) {
        if msg.get("Ready").is_some() {
            self.ready = true;
            return;
        }
        if msg.get("finished").is_some() {
            self.finished = true;
            return;
        }
        let Some(ops) = msg.get("JsonPatch").and_then(Value::as_array) else {
            return;
        };
        for op in ops {
            let path: Vec<String> = op["path"]
                .as_str()
                .unwrap()
                .split('/')
                .skip(1)
                .map(|s| s.replace("~1", "/").replace("~0", "~"))
                .collect();
            let (last, parents) = path.split_last().unwrap();
            let mut node = &mut self.doc;
            for key in parents {
                node = node
                    .as_object_mut()
                    .unwrap()
                    .entry(key.clone())
                    .or_insert_with(|| Value::Object(Map::new()));
            }
            let obj = node.as_object_mut().unwrap();
            match op["op"].as_str().unwrap() {
                "add" | "replace" => {
                    obj.insert(last.clone(), op["value"].clone());
                }
                "remove" => {
                    obj.remove(last);
                }
                other => panic!("unexpected op {other}"),
            }
        }
    }

    pub async fn close(mut self) {
        let _ = self.ws.close(None).await;
    }
}

/// The real `mcp_task_server` binary, as an agent runs it: JSON-RPC over
/// stdio, one message per line, pointed at a [`TestServer`].
pub struct McpClient {
    child: Child,
    /// `None` once closed, which is how the server is told to exit.
    stdin: Option<std::process::ChildStdin>,
    lines: std::sync::mpsc::Receiver<String>,
    next_id: u64,
}

const MCP_TIMEOUT: Duration = Duration::from_secs(15);

impl McpClient {
    /// Start the MCP server in `cwd` (inside an attempt's worktree it
    /// exposes that workspace's tools) and complete the initialize handshake.
    /// Returns the client and the server's `initialize` result.
    pub fn start(server: &TestServer, cwd: &Path) -> (Self, Value) {
        Self::start_with(server, cwd, &[])
    }

    /// Like [`Self::start`], with extra environment variables, e.g. the
    /// `LR_SESSION_ID` an agent CLI would pass on.
    pub fn start_with(server: &TestServer, cwd: &Path, env: &[(&str, &str)]) -> (Self, Value) {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_mcp_task_server"));
        cmd.current_dir(cwd)
            .env("VIBE_BACKEND_URL", &server.base)
            .env("HOME", server.root().join("home"))
            .env("RUST_LOG", "debug")
            .env_remove("MCP_HOST")
            .env_remove("MCP_PORT")
            .env_remove("BACKEND_PORT")
            .env_remove("PORT")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        for (key, _) in std::env::vars() {
            if key.starts_with("LR_") {
                cmd.env_remove(key);
            }
        }
        for (key, value) in env {
            cmd.env(key, value);
        }
        let mut child = cmd.spawn().expect("spawn mcp_task_server");
        let stdin = Some(child.stdin.take().unwrap());
        let stdout = child.stdout.take().unwrap();
        let (tx, lines) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            use std::io::BufRead;
            for line in std::io::BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        let mut client = Self {
            child,
            stdin,
            lines,
            next_id: 0,
        };
        let init = client.request(
            "initialize",
            json!({
                "protocolVersion": "2025-03-26",
                "capabilities": {},
                "clientInfo": { "name": "lr-api-test", "version": "0" },
            }),
        );
        let init = init.expect("initialize failed");
        client.send(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));
        (client, init)
    }

    fn send(&mut self, message: Value) {
        use std::io::Write;
        let stdin = self.stdin.as_mut().expect("mcp_task_server stdin closed");
        writeln!(stdin, "{message}").expect("write to mcp_task_server");
        stdin.flush().unwrap();
    }

    /// Send a request and wait for its response: `Ok(result)` or
    /// `Err(error)`.
    pub fn request(&mut self, method: &str, params: Value) -> Result<Value, Value> {
        self.next_id += 1;
        let id = self.next_id;
        self.send(json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
        let deadline = Instant::now() + MCP_TIMEOUT;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            let line = self
                .lines
                .recv_timeout(remaining)
                .unwrap_or_else(|_| panic!("no response to {method} within {MCP_TIMEOUT:?}"));
            let message: Value = serde_json::from_str(&line)
                .unwrap_or_else(|e| panic!("mcp_task_server wrote non-JSON {line:?}: {e}"));
            if message["id"] != json!(id) {
                continue; // a notification, or a reply to something else
            }
            return match message.get("error") {
                Some(error) => Err(error.clone()),
                None => Ok(message["result"].clone()),
            };
        }
    }

    pub fn tool_names(&mut self) -> Vec<String> {
        let tools = self.request("tools/list", json!({})).expect("tools/list");
        let mut names: Vec<String> = tools["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_string())
            .collect();
        names.sort();
        names
    }

    /// Call a tool that is expected to succeed and return its JSON output.
    pub fn call(&mut self, tool: &str, arguments: Value) -> Value {
        let result = self
            .request(
                "tools/call",
                json!({ "name": tool, "arguments": arguments }),
            )
            .unwrap_or_else(|e| panic!("{tool} failed: {e}"));
        assert_ne!(
            result["isError"],
            json!(true),
            "{tool} returned an error: {result}"
        );
        let text = result["content"][0]["text"]
            .as_str()
            .unwrap_or_else(|| panic!("{tool} returned no text content: {result}"));
        serde_json::from_str(text).unwrap_or_else(|_| Value::String(text.to_string()))
    }
}

impl Drop for McpClient {
    fn drop(&mut self) {
        // End of input ends the MCP session and the server exits normally
        // (writing its coverage profile, under `cargo llvm-cov`).
        drop(self.stdin.take());
        stop_within(&mut self.child, SHUTDOWN_TIMEOUT);
    }
}
