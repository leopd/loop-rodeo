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
        return Ok(ResponseJson(ApiResponse::error(
            "at least one question is required",
        )));
    }

    let pool = &deployment.db().pool;

    let info = Workspace::resolve_container_ref(pool, &request.container_ref)
        .await
        .map_err(ApiError::Database)?;

    // The question has to attach to the conversation of the process that is
    // actually waiting on it.
    let Some(process) =
        ExecutionProcess::find_running_coding_agent_for_workspace(pool, info.workspace_id)
            .await
            .map_err(ApiError::Database)?
    else {
        return Ok(ResponseJson(ApiResponse::error(
            "no running coding agent for this workspace",
        )));
    };

    let approvals = deployment.approvals();

    let tool_input = serde_json::json!({ "questions": &request.questions });
    let approval_request = ApprovalRequest::from_create(
        CreateApprovalRequest {
            tool_name: QUESTION_TOOL_SUFFIX.to_string(),
            tool_input,
            // MCP tools are never told the client's id for the call, so there is
            // nothing to correlate on; the entry is matched by tool name instead.
            tool_call_id: String::new(),
        },
        process.id,
    );

    let (_, waiter) = approvals
        .create_question_with_waiter(approval_request, QUESTION_TOOL_SUFFIX)
        .await
        .map_err(|e| ApiError::Conflict(e.to_string()))?;

    let status = waiter.await;

    Ok(ResponseJson(ApiResponse::success(AskQuestionResponse {
        answer: status.answer_text().filter(|_| status.has_any_answer()),
    })))
}

pub fn router() -> Router<DeploymentImpl> {
    Router::new().route("/questions/ask", post(ask_question))
}
