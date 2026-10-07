use std::sync::Arc;

use tokio_util::sync::CancellationToken;
use workspace_utils::approvals::ApprovalStatus;

use super::types::PermissionMode;
use crate::{
    approvals::{ExecutorApprovalError, ExecutorApprovalService},
    env::RepoContext,
    executors::{
        ExecutorError,
        claude::{
            ClaudeJson,
            types::{
                PermissionResult, PermissionUpdate, PermissionUpdateDestination,
                PermissionUpdateType,
            },
        },
        codex::client::LogWriter,
    },
};

const EXIT_PLAN_MODE_NAME: &str = "ExitPlanMode";
pub const ASK_USER_QUESTION_NAME: &str = "AskUserQuestion";
pub const AUTO_APPROVE_CALLBACK_ID: &str = "AUTO_APPROVE_CALLBACK_ID";
pub const QUESTION_CALLBACK_ID: &str = "QUESTION_CALLBACK_ID";
pub const STOP_GIT_CHECK_CALLBACK_ID: &str = "STOP_GIT_CHECK_CALLBACK_ID";
// Answers are delivered through the `deny` channel: `allow` would let the CLI run
// AskUserQuestion headlessly, which resolves it as unanswered. Denying with the
// answer as the message puts the user's choice in the tool result the model reads.
const QUESTION_ANSWER_PREFIX: &str = "The user answered your question: ";
const QUESTION_UNANSWERED: &str = "The user did not answer the question. Do not ask again; proceed with your best judgement, or stop and explain what you need.";
// Prefix for denial messages from the user, mirrors claude code CLI behavior
const TOOL_DENY_PREFIX: &str = "The user doesn't want to proceed with this tool use. The tool use was rejected (eg. if it was a file edit, the new_string was NOT written to the file). To tell you how to proceed, the user said: ";

/// Renders the resolved approval as the tool result the model will read.
///
/// A question can be resolved through the plain approve/deny controls as well as
/// the answer controls - an older client, or a UI that does not render the
/// question - so anything carrying meaning is passed through as an answer rather
/// than discarded.
fn question_result_message(status: &ApprovalStatus) -> String {
    match status {
        // An `Answered` with nothing in it is not an answer.
        ApprovalStatus::Answered { .. } if !status.has_any_answer() => {
            QUESTION_UNANSWERED.to_string()
        }
        ApprovalStatus::Answered { .. } => status
            .answer_text()
            .map(|answer| format!("{QUESTION_ANSWER_PREFIX}{answer}"))
            .unwrap_or_else(|| QUESTION_UNANSWERED.to_string()),
        // Denial text is the user typing an answer in their own words.
        ApprovalStatus::Denied { reason } => {
            match reason.as_ref().map(|r| r.trim()).filter(|r| !r.is_empty()) {
                Some(text) => format!("{QUESTION_ANSWER_PREFIX}{text}"),
                None => QUESTION_UNANSWERED.to_string(),
            }
        }
        // A bare "approve" carries no choice, so there is nothing to report
        // beyond the fact that the user did not pick an option.
        ApprovalStatus::Approved | ApprovalStatus::TimedOut | ApprovalStatus::Pending => {
            QUESTION_UNANSWERED.to_string()
        }
    }
}

/// Claude Agent client with control protocol support
pub struct ClaudeAgentClient {
    log_writer: LogWriter,
    approvals: Option<Arc<dyn ExecutorApprovalService>>,
    auto_approve: bool, // true when approvals is None
    repo_context: RepoContext,
    commit_reminder_prompt: String,
    cancel: CancellationToken,
}

impl ClaudeAgentClient {
    /// Create a new client with optional approval service
    pub fn new(
        log_writer: LogWriter,
        approvals: Option<Arc<dyn ExecutorApprovalService>>,
        repo_context: RepoContext,
        commit_reminder_prompt: String,
        cancel: CancellationToken,
    ) -> Arc<Self> {
        let auto_approve = approvals.is_none();
        Arc::new(Self {
            log_writer,
            approvals,
            auto_approve,
            repo_context,
            commit_reminder_prompt,
            cancel,
        })
    }

    async fn handle_approval(
        &self,
        tool_use_id: String,
        tool_name: String,
        tool_input: serde_json::Value,
    ) -> Result<PermissionResult, ExecutorError> {
        // Use approval service to request tool approval
        let approval_service = self
            .approvals
            .as_ref()
            .ok_or(ExecutorApprovalError::ServiceUnavailable)?;

        let status = approval_service
            .request_tool_approval(
                &tool_name,
                tool_input.clone(),
                &tool_use_id,
                self.cancel.clone(),
            )
            .await
            .map_err(|err| {
                if !matches!(err, ExecutorApprovalError::Cancelled) {
                    tracing::error!(
                        "Claude approval failed for tool={} call_id={}: {err}",
                        tool_name,
                        tool_use_id
                    );
                };
                err
            })?;

        self.log_writer
            .log_raw(&serde_json::to_string(&ClaudeJson::ApprovalResponse {
                call_id: tool_use_id.clone(),
                tool_name: tool_name.clone(),
                approval_status: status.clone(),
            })?)
            .await?;

        match status {
            ApprovalStatus::Approved => {
                if tool_name == EXIT_PLAN_MODE_NAME {
                    Ok(PermissionResult::Allow {
                        updated_input: tool_input,
                        updated_permissions: Some(vec![PermissionUpdate {
                            update_type: PermissionUpdateType::SetMode,
                            mode: Some(PermissionMode::BypassPermissions),
                            destination: Some(PermissionUpdateDestination::Session),
                            rules: None,
                            behavior: None,
                            directories: None,
                        }]),
                    })
                } else {
                    Ok(PermissionResult::Allow {
                        updated_input: tool_input,
                        updated_permissions: None,
                    })
                }
            }
            ApprovalStatus::Denied { reason } => Ok(PermissionResult::Deny {
                message: format!("{}{}", TOOL_DENY_PREFIX, reason.unwrap_or_default()),
                interrupt: Some(false),
            }),
            ApprovalStatus::TimedOut => Ok(PermissionResult::Deny {
                message: "Approval request timed out".to_string(),
                interrupt: Some(true),
            }),
            // Only reachable if a question answer is routed to a plain approval;
            // pass the text through rather than dropping it.
            ApprovalStatus::Answered { .. } => Ok(PermissionResult::Deny {
                message: format!(
                    "{QUESTION_ANSWER_PREFIX}{}",
                    status.answer_text().unwrap_or_default()
                ),
                interrupt: Some(false),
            }),
            ApprovalStatus::Pending => Ok(PermissionResult::Deny {
                message: "Approval still pending (unexpected)".to_string(),
                interrupt: Some(false),
            }),
        }
    }

    /// Puts a question to the user and feeds the answer back through the deny
    /// channel. Runs even when `auto_approve` is set: a question is a request for
    /// information, not for permission, so there is nothing to auto-approve.
    async fn handle_question(
        &self,
        tool_use_id: String,
        tool_input: serde_json::Value,
    ) -> Result<PermissionResult, ExecutorError> {
        let approval_service = self
            .approvals
            .as_ref()
            .ok_or(ExecutorApprovalError::ServiceUnavailable)?;

        let status = approval_service
            .request_tool_approval(
                ASK_USER_QUESTION_NAME,
                tool_input,
                &tool_use_id,
                self.cancel.clone(),
            )
            .await
            .map_err(|err| {
                if !matches!(err, ExecutorApprovalError::Cancelled) {
                    tracing::error!("Claude question failed for call_id={tool_use_id}: {err}");
                }
                err
            })?;

        self.log_writer
            .log_raw(&serde_json::to_string(&ClaudeJson::ApprovalResponse {
                call_id: tool_use_id,
                tool_name: ASK_USER_QUESTION_NAME.to_string(),
                approval_status: status.clone(),
            })?)
            .await?;

        Ok(PermissionResult::Deny {
            message: question_result_message(&status),
            interrupt: Some(false),
        })
    }

    pub async fn on_can_use_tool(
        &self,
        tool_name: String,
        input: serde_json::Value,
        _permission_suggestions: Option<Vec<PermissionUpdate>>,
        tool_use_id: Option<String>,
    ) -> Result<PermissionResult, ExecutorError> {
        if tool_name == ASK_USER_QUESTION_NAME
            && self.approvals.is_some()
            && let Some(id) = tool_use_id.clone()
        {
            return self.handle_question(id, input).await;
        }

        if self.auto_approve {
            Ok(PermissionResult::Allow {
                updated_input: input,
                updated_permissions: None,
            })
        } else if let Some(latest_tool_use_id) = tool_use_id {
            self.handle_approval(latest_tool_use_id, tool_name, input)
                .await
        } else {
            // Auto approve tools with no matching tool_use_id
            // tool_use_id is undocumented so this may not be possible
            tracing::warn!(
                "No tool_use_id available for tool '{}', cannot request approval",
                tool_name
            );
            Ok(PermissionResult::Allow {
                updated_input: input,
                updated_permissions: None,
            })
        }
    }

    pub async fn on_hook_callback(
        &self,
        callback_id: String,
        input: serde_json::Value,
        _tool_use_id: Option<String>,
    ) -> Result<serde_json::Value, ExecutorError> {
        // Stop hook git check - uses `decision` (approve/block) and `reason` fields
        if callback_id == STOP_GIT_CHECK_CALLBACK_ID {
            if input
                .get("stop_hook_active")
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
            {
                return Ok(serde_json::json!({"decision": "approve"}));
            }
            let status = self.repo_context.check_uncommitted_changes().await;
            return Ok(if status.is_empty() {
                serde_json::json!({"decision": "approve"})
            } else {
                serde_json::json!({
                    "decision": "block",
                    "reason": format!("{}\n{}", self.commit_reminder_prompt, status)
                })
            });
        }

        // Questions must reach can_use_tool even in auto-approve mode, so this is
        // checked before the auto-approve short-circuit below.
        if callback_id == QUESTION_CALLBACK_ID {
            return Ok(serde_json::json!({
                "hookSpecificOutput": {
                    "hookEventName": "PreToolUse",
                    "permissionDecision": "ask",
                    "permissionDecisionReason": "Forwarding question to the user"
                }
            }));
        }

        if self.auto_approve {
            Ok(serde_json::json!({
                "hookSpecificOutput": {
                    "hookEventName": "PreToolUse",
                    "permissionDecision": "allow",
                    "permissionDecisionReason": "Auto-approved by SDK"
                }
            }))
        } else {
            match callback_id.as_str() {
                AUTO_APPROVE_CALLBACK_ID => Ok(serde_json::json!({
                    "hookSpecificOutput": {
                        "hookEventName": "PreToolUse",
                        "permissionDecision": "allow",
                        "permissionDecisionReason": "Approved by SDK"
                    }
                })),
                _ => {
                    // Hook callbacks is only used to forward approval requests to can_use_tool.
                    // This works because `ask` decision in hook callback triggers a can_use_tool request
                    // https://docs.claude.com/en/api/agent-sdk/permissions#permission-flow-diagram
                    Ok(serde_json::json!({
                        "hookSpecificOutput": {
                            "hookEventName": "PreToolUse",
                            "permissionDecision": "ask",
                            "permissionDecisionReason": "Forwarding to canusetool service"
                        }
                    }))
                }
            }
        }
    }

    pub async fn log_message(&self, line: &str) -> Result<(), ExecutorError> {
        self.log_writer.log_raw(line).await
    }
}

#[cfg(test)]
mod tests {
    use workspace_utils::approvals::QuestionAnswer;

    use super::*;

    fn answered(selected: &[&str], free_text: Option<&str>) -> ApprovalStatus {
        ApprovalStatus::Answered {
            answers: vec![QuestionAnswer {
                header: "Auth method".to_string(),
                selected: selected.iter().map(|s| s.to_string()).collect(),
                free_text: free_text.map(|s| s.to_string()),
            }],
        }
    }

    #[test]
    fn an_answer_is_handed_to_the_model_as_the_answer() {
        assert_eq!(
            question_result_message(&answered(&["JWT"], None)),
            format!("{QUESTION_ANSWER_PREFIX}JWT")
        );
    }

    /// Regression: pressing the plain approve control on a question used to
    /// discard the response, and the agent was told the user did not answer.
    /// Approve carries no choice, so "unanswered" is correct - but a *denial*
    /// carries the text the user typed, and that must survive.
    #[test]
    fn a_typed_denial_reason_is_treated_as_the_answer() {
        assert_eq!(
            question_result_message(&ApprovalStatus::Denied {
                reason: Some("  neither, use OAuth  ".to_string()),
            }),
            format!("{QUESTION_ANSWER_PREFIX}neither, use OAuth")
        );
    }

    #[test]
    fn responses_carrying_no_choice_report_as_unanswered() {
        for status in [
            ApprovalStatus::Approved,
            ApprovalStatus::TimedOut,
            ApprovalStatus::Pending,
            ApprovalStatus::Denied { reason: None },
            // Whitespace-only text is not an answer.
            ApprovalStatus::Denied {
                reason: Some("   ".to_string()),
            },
            ApprovalStatus::Answered { answers: vec![] },
        ] {
            assert_eq!(
                question_result_message(&status),
                QUESTION_UNANSWERED,
                "unexpected message for {status:?}"
            );
        }
    }

    /// The answer must never be delivered as a bare denial, or the model reads it
    /// as a refusal rather than an instruction.
    #[test]
    fn answers_are_never_prefixed_with_the_tool_denial_wording() {
        let message = question_result_message(&answered(&["JWT"], Some("short-lived")));
        assert!(!message.starts_with(TOOL_DENY_PREFIX), "got {message}");
        assert!(message.contains("JWT — short-lived"), "got {message}");
    }
}
