//! Lets an agent ask the user a question from outside its own protocol.
//!
//! Agents with a native question tool (currently Claude Code) are intercepted in
//! their executor. Agents without one - Cursor asks in prose and ends its turn -
//! reach the user through the `ask_user_question` MCP tool, which runs in a
//! separate process and calls this endpoint. The request blocks until the user
//! answers, so the agent's tool call blocks with it.

use axum::{Router, extract::State, response::Json as ResponseJson, routing::post};
use db::models::{execution_process::ExecutionProcess, workspace::Workspace};
use deployment::Deployment;
use serde::{Deserialize, Serialize};
use utils::{
    approvals::{ApprovalRequest, CreateApprovalRequest, QuestionSpec},
    response::ApiResponse,
};

use crate::{DeploymentImpl, error::ApiError};

/// Suffix of the MCP tool name used to find the conversation entry for the call.
/// Agents namespace MCP tools differently, so only the trailing segment is stable.
pub const QUESTION_TOOL_SUFFIX: &str = "ask_user_question";

#[derive(Debug, Deserialize, Serialize)]
pub struct AskQuestionRequest {
    /// Path identifying the workspace, as the MCP server sees it (its cwd).
    pub container_ref: String,
    pub questions: Vec<QuestionSpec>,
}

#[derive(Debug, Serialize)]
pub struct AskQuestionResponse {
    /// The user's answer, rendered for the agent to read. `None` when the
    /// question went unanswered.
    pub answer: Option<String>,
}

pub async fn ask_question(
    State(deployment): State<DeploymentImpl>,
    ResponseJson(request): ResponseJson<AskQuestionRequest>,
) -> Result<ResponseJson<ApiResponse<AskQuestionResponse>>, ApiError> {
    if request.questions.is_empty() {
        tracing::error!(
            container_ref = %request.container_ref,
            "ask_question rejected: questions list is empty"
        );
        return Ok(ResponseJson(ApiResponse::error(
            "at least one question is required",
        )));
    }

    let pool = &deployment.db().pool;

    // MCP runs with the agent's cwd, which for a single-repo workspace is the
    // repo subfolder (container_ref/agent_working_dir), not the workspace root
    // stored on `workspaces.container_ref`. Prefix resolve covers that case —
    // exact match alone turns into a silent 500 via ApiError::Database.
    let info = match Workspace::resolve_container_ref_by_prefix(pool, &request.container_ref).await
    {
        Ok(info) => info,
        Err(sqlx::Error::RowNotFound) => {
            tracing::error!(
                container_ref = %request.container_ref,
                "ask_question failed: no workspace matches container_ref"
            );
            let msg = format!(
                "no workspace found for container_ref '{}'",
                request.container_ref
            );
            return Ok(ResponseJson(ApiResponse::error(&msg)));
        }
        Err(e) => {
            tracing::error!(
                container_ref = %request.container_ref,
                error = %e,
                "ask_question failed: database error resolving container_ref"
            );
            return Err(ApiError::Database(e));
        }
    };

    // The question has to attach to the conversation of the process that is
    // actually waiting on it.
    let process =
        match ExecutionProcess::find_running_coding_agent_for_workspace(pool, info.workspace_id)
            .await
        {
            Ok(Some(process)) => process,
            Ok(None) => {
                tracing::error!(
                    container_ref = %request.container_ref,
                    workspace_id = %info.workspace_id,
                    "ask_question failed: no running coding agent for workspace"
                );
                return Ok(ResponseJson(ApiResponse::error(
                    "no running coding agent for this workspace",
                )));
            }
            Err(e) => {
                tracing::error!(
                    container_ref = %request.container_ref,
                    workspace_id = %info.workspace_id,
                    error = %e,
                    "ask_question failed: database error finding coding agent"
                );
                return Err(ApiError::Database(e));
            }
        };

    let approvals = deployment.approvals();

    let tool_input = serde_json::json!({ "questions": &request.questions });
    let approval_request = ApprovalRequest::from_create_question(
        CreateApprovalRequest {
            tool_name: QUESTION_TOOL_SUFFIX.to_string(),
            tool_input,
            // MCP tools are never told the client's id for the call, so there is
            // nothing to correlate on; the entry is matched by tool name instead.
            tool_call_id: String::new(),
        },
        process.id,
    );

    let (_, waiter) = match approvals
        .create_question_with_waiter(pool, approval_request, QUESTION_TOOL_SUFFIX)
        .await
    {
        Ok(pair) => pair,
        Err(e) => {
            // Expected when the conversation entry is missing or named differently
            // than we match on — still a hard failure for the agent, but not a 500.
            tracing::error!(
                container_ref = %request.container_ref,
                workspace_id = %info.workspace_id,
                execution_process_id = %process.id,
                error = %e,
                "ask_question failed: could not attach question to conversation"
            );
            let msg = e.to_string();
            return Ok(ResponseJson(ApiResponse::error(&msg)));
        }
    };

    let status = waiter.await;

    Ok(ResponseJson(ApiResponse::success(AskQuestionResponse {
        answer: status.answer_text().filter(|_| status.has_any_answer()),
    })))
}

pub fn router() -> Router<DeploymentImpl> {
    Router::new().route("/questions/ask", post(ask_question))
}
