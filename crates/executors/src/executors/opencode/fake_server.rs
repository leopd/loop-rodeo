//! An in-process stand-in for `opencode serve`, for tests of the SDK client.
//!
//! Replies are scripted per `"METHOD /path"`; every request is recorded so a
//! test can assert on what the client sent. The `/event` stream is scripted the
//! same way: each connection takes the next list of SSE frames, sends them and
//! then either closes or stays open (as the real server does between events).

use std::{
    collections::{HashMap, VecDeque},
    convert::Infallible,
    sync::{Arc, Mutex},
    time::Duration,
};

use async_trait::async_trait;
use axum::{
    Router,
    body::{Body, Bytes},
    extract::State,
    http::{HeaderMap, Method, StatusCode, Uri, header},
    response::Response,
};
use futures::StreamExt;
use serde_json::Value;
use tokio::io::AsyncReadExt;
use tokio_util::sync::CancellationToken;
use workspace_utils::approvals::{ApprovalStatus, QuestionSpec};

use super::{sdk::LogWriter, types::OpencodeExecutorEvent};
use crate::approvals::{ExecutorApprovalError, ExecutorApprovalService};

#[derive(Clone, Debug)]
pub enum Reply {
    Json(u16, Value),
    Text(u16, String),
    /// SSE frames (already formatted, without the trailing blank line); the
    /// connection stays open afterwards.
    Sse(Vec<String>),
    /// SSE frames, then the server closes the stream.
    SseThenClose(Vec<String>),
    /// Stays silent until `route` has been requested `count` times, then
    /// sends `frames` and stays open. Lets a test release `session.idle` only
    /// once the prompt it belongs to has been sent.
    SseAfter {
        route: String,
        count: usize,
        frames: Vec<String>,
    },
}

/// One SSE frame carrying `event` as its data.
pub fn sse(event: &Value) -> String {
    format!("data: {event}")
}

#[derive(Clone, Debug)]
pub struct Recorded {
    pub method: String,
    pub path: String,
    pub query: HashMap<String, String>,
    pub headers: HeaderMap,
    pub body: Value,
}

#[derive(Default)]
struct Inner {
    replies: Mutex<HashMap<String, VecDeque<Reply>>>,
    requests: Mutex<Vec<Recorded>>,
}

pub struct FakeOpencode {
    pub base_url: String,
    inner: Arc<Inner>,
}

impl FakeOpencode {
    pub async fn start() -> Self {
        let inner = Arc::new(Inner::default());
        let app = Router::new().fallback(handle).with_state(inner.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        Self {
            base_url: format!("http://{addr}"),
            inner,
        }
    }

    /// Queue `reply` for `route` (`"POST /session"`). Queued replies are used in
    /// order; the last one repeats.
    pub fn on(&self, route: &str, reply: Reply) -> &Self {
        self.inner
            .replies
            .lock()
            .unwrap()
            .entry(route.to_string())
            .or_default()
            .push_back(reply);
        self
    }

    pub fn requests(&self) -> Vec<Recorded> {
        self.inner.requests.lock().unwrap().clone()
    }

    pub fn requests_to(&self, route: &str) -> Vec<Recorded> {
        self.requests()
            .into_iter()
            .filter(|r| format!("{} {}", r.method, r.path) == route)
            .collect()
    }

    /// Wait (up to 5s) until `route` has been requested `count` times.
    pub async fn wait_for(&self, route: &str, count: usize) -> Vec<Recorded> {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let got = self.requests_to(route);
            if got.len() >= count {
                return got;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for {count} x {route}; saw {:?}",
                self.requests()
                    .iter()
                    .map(|r| format!("{} {}", r.method, r.path))
                    .collect::<Vec<_>>()
            );
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    /// Standard replies for a healthy server with one session.
    pub fn healthy(&self, session_id: &str) -> &Self {
        self.on(
            "GET /global/health",
            Reply::Json(
                200,
                serde_json::json!({ "healthy": true, "version": "1.18.15" }),
            ),
        )
        .on(
            "POST /session",
            Reply::Json(200, serde_json::json!({ "id": session_id })),
        )
    }
}

async fn handle(
    State(inner): State<Arc<Inner>>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let query = uri
        .query()
        .map(|q| {
            url_pairs(q)
                .into_iter()
                .collect::<HashMap<String, String>>()
        })
        .unwrap_or_default();
    let body_json = if body.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&body)
            .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&body).to_string()))
    };
    let route = format!("{} {}", method, uri.path());
    inner.requests.lock().unwrap().push(Recorded {
        method: method.to_string(),
        path: uri.path().to_string(),
        query,
        headers,
        body: body_json,
    });

    let reply = {
        let mut replies = inner.replies.lock().unwrap();
        replies.get_mut(&route).and_then(|queue| {
            if queue.len() > 1 {
                queue.pop_front()
            } else {
                queue.front().cloned()
            }
        })
    };

    match reply {
        None => Response::builder()
            .status(StatusCode::NOT_FOUND)
            .body(Body::from(format!("no fake reply for {route}")))
            .unwrap(),
        Some(Reply::Json(status, value)) => Response::builder()
            .status(status)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(value.to_string()))
            .unwrap(),
        Some(Reply::Text(status, text)) => Response::builder()
            .status(status)
            .body(Body::from(text))
            .unwrap(),
        Some(Reply::Sse(frames)) => sse_response(frames, false),
        Some(Reply::SseThenClose(frames)) => sse_response(frames, true),
        Some(Reply::SseAfter {
            route,
            count,
            frames,
        }) => {
            let gate = async move {
                loop {
                    let seen = inner
                        .requests
                        .lock()
                        .unwrap()
                        .iter()
                        .filter(|r| format!("{} {}", r.method, r.path) == route)
                        .count();
                    if seen >= count {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
                futures::stream::empty::<Result<Bytes, Infallible>>()
            };
            let mut response = sse_response(frames, false);
            let body = std::mem::replace(response.body_mut(), Body::empty());
            *response.body_mut() = Body::from_stream(
                futures::stream::once(gate).flatten().chain(
                    body.into_data_stream()
                        .map(|r| Ok::<_, Infallible>(r.unwrap_or_default())),
                ),
            );
            response
        }
    }
}

fn sse_response(frames: Vec<String>, close: bool) -> Response {
    let chunks = futures::stream::iter(
        frames
            .into_iter()
            .map(|f| Ok::<_, Infallible>(Bytes::from(format!("{f}\n\n")))),
    );
    let body = if close {
        Body::from_stream(chunks)
    } else {
        Body::from_stream(chunks.chain(futures::stream::pending()))
    };
    Response::builder()
        .status(200)
        .header(header::CONTENT_TYPE, "text/event-stream")
        .body(body)
        .unwrap()
}

fn url_pairs(query: &str) -> Vec<(String, String)> {
    reqwest::Url::parse(&format!("http://fake/?{query}"))
        .map(|url| url.query_pairs().into_owned().collect())
        .unwrap_or_default()
}

/// A `LogWriter` whose output a test can read back as parsed events.
pub struct CapturedLog {
    pub writer: LogWriter,
    reader: tokio::io::DuplexStream,
    buf: String,
}

impl CapturedLog {
    pub fn new() -> Self {
        let (writer, reader) = tokio::io::duplex(1 << 20);
        Self {
            writer: LogWriter::new(writer),
            reader,
            buf: String::new(),
        }
    }

    /// Everything logged so far (non-blocking).
    pub async fn lines(&mut self) -> Vec<Value> {
        let mut chunk = vec![0u8; 1 << 16];
        // Bounded, so a writer that never stops can't keep us here.
        for _ in 0..64 {
            let Ok(Ok(n)) =
                tokio::time::timeout(Duration::from_millis(20), self.reader.read(&mut chunk)).await
            else {
                break;
            };
            if n == 0 {
                break;
            }
            self.buf.push_str(&String::from_utf8_lossy(&chunk[..n]));
        }
        // Only whole lines; a read can stop part-way through one.
        let complete = self.buf.rfind('\n').map_or("", |end| &self.buf[..end]);
        complete
            .lines()
            .map(|l| serde_json::from_str(l).expect("log lines are JSON"))
            .collect()
    }

    /// Wait (up to 5s) for a logged event matching `pred`.
    pub async fn wait_for(&mut self, pred: impl Fn(&Value) -> bool) -> Value {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(found) = self.lines().await.into_iter().find(|v| pred(v)) {
                return found;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for log event; saw {}",
                self.buf
            );
        }
    }
}

/// The `type` tag of each logged executor event.
pub fn kinds(lines: &[Value]) -> Vec<String> {
    lines
        .iter()
        .map(|l| l["type"].as_str().unwrap_or_default().to_string())
        .collect()
}

/// Decode a logged line back into the executor event.
pub fn event(line: &Value) -> OpencodeExecutorEvent {
    serde_json::from_value(line.clone()).expect("executor event")
}

type Answer = Box<dyn Fn() -> Result<ApprovalStatus, ExecutorApprovalError> + Send + Sync>;

/// Approval service that answers every request the same way and records it.
pub struct ScriptedApprovals {
    tool: Answer,
    question: Answer,
    pub tool_calls: Mutex<Vec<(String, Value, String)>>,
    pub question_calls: Mutex<Vec<(Vec<QuestionSpec>, String)>>,
}

impl ScriptedApprovals {
    pub fn new(
        tool: impl Fn() -> Result<ApprovalStatus, ExecutorApprovalError> + Send + Sync + 'static,
        question: impl Fn() -> Result<ApprovalStatus, ExecutorApprovalError> + Send + Sync + 'static,
    ) -> Arc<Self> {
        Arc::new(Self {
            tool: Box::new(tool),
            question: Box::new(question),
            tool_calls: Mutex::default(),
            question_calls: Mutex::default(),
        })
    }
}

#[async_trait]
impl ExecutorApprovalService for ScriptedApprovals {
    async fn request_tool_approval(
        &self,
        tool_name: &str,
        tool_input: Value,
        tool_call_id: &str,
        _cancel: CancellationToken,
    ) -> Result<ApprovalStatus, ExecutorApprovalError> {
        self.tool_calls.lock().unwrap().push((
            tool_name.to_string(),
            tool_input,
            tool_call_id.to_string(),
        ));
        (self.tool)()
    }

    async fn request_user_question(
        &self,
        _tool_name: &str,
        questions: Vec<QuestionSpec>,
        tool_call_id: &str,
        _cancel: CancellationToken,
    ) -> Result<ApprovalStatus, ExecutorApprovalError> {
        self.question_calls
            .lock()
            .unwrap()
            .push((questions, tool_call_id.to_string()));
        (self.question)()
    }
}
