use std::sync::Arc;

use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{ChildStdin, ChildStdout},
    sync::Mutex,
};
use tokio_util::sync::CancellationToken;

use super::types::{CLIMessage, ControlRequestType, ControlResponseMessage, ControlResponseType};
use crate::{
    approvals::ExecutorApprovalError,
    executors::{
        ExecutorError,
        claude::{
            client::ClaudeAgentClient,
            types::{Message, PermissionMode, SDKControlRequest, SDKControlRequestType},
        },
    },
};

/// What to do when Claude reports the end of a turn.
#[derive(Debug, PartialEq, Eq)]
enum TurnEnd {
    /// Not a real turn: nothing to do.
    Ignore,
    /// Keep stdin open: the agent has background work that can wake it for
    /// another turn, and that turn may need answers to control requests.
    KeepListening,
    /// Close stdin, so Claude exits once it has nothing left to do.
    CloseStdin,
}

/// Decide what a `result` message means for the session.
///
/// Claude Code emits one `result` per turn, and a turn does not have to be the
/// last one: while a background task is pending, the CLI stays alive and runs
/// a new turn when the task finishes. The run is only over when the process
/// exits, which in stream-json mode happens once stdin is closed and nothing is
/// pending. So the reader never stops at a `result`; it only decides whether
/// to close stdin.
fn on_result(result: &serde_json::Value, background_tasks: usize, cancelled: bool) -> TurnEnd {
    // A resumed session with a background shell left over from the previous
    // process can open with an empty "turn" reporting the stale task, before
    // the prompt has been looked at. Closing stdin there would cut the real
    // turn off.
    let from_task_notification =
        result.pointer("/origin/kind").and_then(|k| k.as_str()) == Some("task-notification");
    let num_turns = result.get("num_turns").and_then(|n| n.as_u64());
    if from_task_notification && num_turns == Some(0) {
        return TurnEnd::Ignore;
    }

    if cancelled || background_tasks == 0 {
        TurnEnd::CloseStdin
    } else {
        TurnEnd::KeepListening
    }
}

/// The number of background tasks reported by a `background_tasks_changed`
/// system message, if `message` is one.
fn background_task_count(message: &serde_json::Value) -> Option<usize> {
    if message.get("type")?.as_str()? != "system"
        || message.get("subtype")?.as_str()? != "background_tasks_changed"
    {
        return None;
    }
    Some(message.get("tasks")?.as_array()?.len())
}

/// Handles bidirectional control protocol communication
#[derive(Clone)]
pub struct ProtocolPeer {
    /// `None` once closed, which tells Claude no more input is coming.
    stdin: Arc<Mutex<Option<ChildStdin>>>,
}

impl ProtocolPeer {
    pub fn spawn(
        stdin: ChildStdin,
        stdout: ChildStdout,
        client: Arc<ClaudeAgentClient>,
        cancel: CancellationToken,
    ) -> Self {
        let peer = Self {
            stdin: Arc::new(Mutex::new(Some(stdin))),
        };

        let reader_peer = peer.clone();
        tokio::spawn(async move {
            if let Err(e) = reader_peer.read_loop(stdout, client, cancel).await {
                tracing::error!("Protocol reader loop error: {}", e);
            }
        });

        peer
    }

    async fn read_loop(
        &self,
        stdout: ChildStdout,
        client: Arc<ClaudeAgentClient>,
        cancel: CancellationToken,
    ) -> Result<(), ExecutorError> {
        let mut reader = BufReader::new(stdout);
        let mut buffer = String::new();
        let mut interrupt_sent = false;
        let mut background_tasks = 0;

        loop {
            buffer.clear();
            tokio::select! {
                biased;
                _ = cancel.cancelled(), if !interrupt_sent => {
                    interrupt_sent = true;
                    tracing::info!("Cancellation received in read_loop, sending interrupt to Claude");
                    if let Err(e) = self.interrupt().await {
                        tracing::warn!("Failed to send interrupt to Claude: {e}");
                    }
                    // Continue the loop to read Claude's response (it should send a result)
                }
                line_result = reader.read_line(&mut buffer) => {
                    match line_result {
                        Ok(0) => break, // EOF
                        Ok(_) => {
                            let line = buffer.trim();
                            if line.is_empty() {
                                continue;
                            }
                            client.log_message(line).await?;

                            // Parse and handle control messages
                            match serde_json::from_str::<CLIMessage>(line) {
                                Ok(CLIMessage::ControlRequest {
                                    request_id,
                                    request,
                                }) => {
                                    self.handle_control_request(&client, request_id, request)
                                        .await;
                                }
                                Ok(CLIMessage::Result(result)) => {
                                    match on_result(&result, background_tasks, cancel.is_cancelled()) {
                                        TurnEnd::CloseStdin => self.close_stdin().await,
                                        TurnEnd::KeepListening => tracing::debug!(
                                            "Claude turn ended with {background_tasks} background task(s) pending; waiting for more"
                                        ),
                                        TurnEnd::Ignore => {}
                                    }
                                }
                                Ok(CLIMessage::Other(message)) => {
                                    if let Some(count) = background_task_count(&message) {
                                        background_tasks = count;
                                    }
                                }
                                _ => {}
                            }
                        }
                        Err(e) => {
                            tracing::error!("Error reading stdout: {}", e);
                            break;
                        }
                    }
                }
            }
        }
        Ok(())
    }

    async fn handle_control_request(
        &self,
        client: &Arc<ClaudeAgentClient>,
        request_id: String,
        request: ControlRequestType,
    ) {
        match request {
            ControlRequestType::CanUseTool {
                tool_name,
                input,
                permission_suggestions,
                blocked_paths: _,
                tool_use_id,
            } => {
                match client
                    .on_can_use_tool(tool_name, input, permission_suggestions, tool_use_id)
                    .await
                {
                    Ok(result) => {
                        if let Err(e) = self
                            .send_hook_response(request_id, serde_json::to_value(result).unwrap())
                            .await
                        {
                            tracing::error!("Failed to send permission result: {e}");
                        }
                    }
                    Err(ExecutorError::ExecutorApprovalError(ExecutorApprovalError::Cancelled)) => {
                    }
                    Err(e) => {
                        tracing::error!("Error in on_can_use_tool: {e}");
                        if let Err(e2) = self.send_error(request_id, e.to_string()).await {
                            tracing::error!("Failed to send error response: {e2}");
                        }
                    }
                }
            }
            ControlRequestType::HookCallback {
                callback_id,
                input,
                tool_use_id,
            } => {
                match client
                    .on_hook_callback(callback_id, input, tool_use_id)
                    .await
                {
                    Ok(hook_output) => {
                        if let Err(e) = self.send_hook_response(request_id, hook_output).await {
                            tracing::error!("Failed to send hook callback result: {e}");
                        }
                    }
                    Err(e) => {
                        tracing::error!("Error in on_hook_callback: {e}");
                        if let Err(e2) = self.send_error(request_id, e.to_string()).await {
                            tracing::error!("Failed to send error response: {e2}");
                        }
                    }
                }
            }
        }
    }

    pub async fn send_hook_response(
        &self,
        request_id: String,
        hook_output: serde_json::Value,
    ) -> Result<(), ExecutorError> {
        self.send_json(&ControlResponseMessage::new(ControlResponseType::Success {
            request_id,
            response: Some(hook_output),
        }))
        .await
    }

    /// Send error response to CLI
    async fn send_error(&self, request_id: String, error: String) -> Result<(), ExecutorError> {
        self.send_json(&ControlResponseMessage::new(ControlResponseType::Error {
            request_id,
            error: Some(error),
        }))
        .await
    }

    /// Tell Claude no more input is coming. Idempotent.
    async fn close_stdin(&self) {
        self.stdin.lock().await.take();
    }

    async fn send_json<T: serde::Serialize>(&self, message: &T) -> Result<(), ExecutorError> {
        let json = serde_json::to_string(message)?;
        let mut guard = self.stdin.lock().await;
        let stdin = guard.as_mut().ok_or_else(|| {
            ExecutorError::Io(std::io::Error::new(
                std::io::ErrorKind::BrokenPipe,
                "Claude's stdin is already closed",
            ))
        })?;
        stdin.write_all(json.as_bytes()).await?;
        stdin.write_all(b"\n").await?;
        stdin.flush().await?;
        Ok(())
    }

    pub async fn send_user_message(&self, content: String) -> Result<(), ExecutorError> {
        let message = Message::new_user(content);
        self.send_json(&message).await
    }

    pub async fn initialize(&self, hooks: Option<serde_json::Value>) -> Result<(), ExecutorError> {
        self.send_json(&SDKControlRequest::new(SDKControlRequestType::Initialize {
            hooks,
        }))
        .await
    }
    pub async fn interrupt(&self) -> Result<(), ExecutorError> {
        self.send_json(&SDKControlRequest::new(SDKControlRequestType::Interrupt {}))
            .await
    }

    pub async fn set_permission_mode(&self, mode: PermissionMode) -> Result<(), ExecutorError> {
        self.send_json(&SDKControlRequest::new(
            SDKControlRequestType::SetPermissionMode { mode },
        ))
        .await
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_finished_turn_with_nothing_pending_closes_stdin() {
        let result = json!({"type": "result", "subtype": "success", "num_turns": 3});
        assert_eq!(on_result(&result, 0, false), TurnEnd::CloseStdin);
    }

    /// Regression: the reader used to stop at the first `result`, while
    /// Claude stayed alive running further turns for its background tasks —
    /// the task sat "In Progress" and that output never reached VK.
    #[test]
    fn a_finished_turn_with_background_work_keeps_listening() {
        let result = json!({"type": "result", "subtype": "success", "num_turns": 3});
        assert_eq!(on_result(&result, 1, false), TurnEnd::KeepListening);
    }

    #[test]
    fn a_stop_closes_stdin_even_with_background_work() {
        let result = json!({"type": "result", "subtype": "error_during_execution"});
        assert_eq!(on_result(&result, 2, true), TurnEnd::CloseStdin);
    }

    /// Captured from Claude Code 2.1.219, resuming a session whose previous
    /// process left a background shell behind.
    #[test]
    fn the_empty_turn_reporting_a_stale_task_is_ignored() {
        let result = json!({
            "type": "result", "subtype": "success", "num_turns": 0, "result": "",
            "origin": {"kind": "task-notification"}
        });
        assert_eq!(on_result(&result, 0, false), TurnEnd::Ignore);

        // A real turn started by a task notification is a real turn.
        let woken = json!({
            "type": "result", "subtype": "success", "num_turns": 2,
            "origin": {"kind": "task-notification"}
        });
        assert_eq!(on_result(&woken, 0, false), TurnEnd::CloseStdin);
    }

    #[test]
    fn counts_background_tasks() {
        let changed = json!({
            "type": "system", "subtype": "background_tasks_changed",
            "tasks": [{"task_id": "a"}, {"task_id": "b"}]
        });
        assert_eq!(background_task_count(&changed), Some(2));
        let cleared = json!({"type": "system", "subtype": "background_tasks_changed", "tasks": []});
        assert_eq!(background_task_count(&cleared), Some(0));
        let other = json!({"type": "system", "subtype": "task_started", "task_id": "a"});
        assert_eq!(background_task_count(&other), None);
    }
}
