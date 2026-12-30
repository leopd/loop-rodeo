use std::str::FromStr;

use db::models::{
    project::Project,
    repo::Repo,
    tag::Tag,
    task::{CreateTask, SetTaskStatusSummary, Task, TaskStatus, TaskWithAttemptStatus, UpdateTask},
    workspace::{Workspace, WorkspaceContext},
};
use executors::{executors::BaseCodingAgent, profile::ExecutorProfileId};
use regex::Regex;
use rmcp::{
    ErrorData, ServerHandler,
    handler::server::{tool::ToolRouter, wrapper::Parameters},
    model::{
        CallToolResult, ContentBlock, Implementation, ProtocolVersion, ServerCapabilities,
        ServerConfig,
    },
    schemars, tool, tool_handler, tool_router,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json;
use utils::diff::{Diff, DiffChangeKind, compute_line_change_counts, create_file_patch};
use uuid::Uuid;

use crate::routes::{
    containers::ContainerQuery,
    task_attempts::{
        ChangeTargetBranchRequest, ChangeTargetBranchResponse, CreateTaskAttemptBody,
        RenameBranchRequest, RenameBranchResponse, RepoDiff, WorkspaceDiffRequest,
        WorkspaceRepoInput,
    },
};

/// Tools that act on the workspace the agent is running in. They are only
/// registered when the MCP server can resolve that workspace at startup.
const WORKSPACE_TOOLS: &[&str] = &[
    "get_context",
    "get_branch_status",
    "list_branches",
    "set_target_branch",
    "rename_branch",
    "get_diff",
    "set_status_summary",
];

/// Looptag tools (`docs/design/looptags.md`). Registered only inside a
/// workspace, and only while looptags are turned on in Loop Rodeo's settings.
const LOOPTAG_TOOLS: &[&str] = &[
    "looptag_list",
    "looptag_attach",
    "looptag_detach",
    "looptag_move",
    "tell_agent",
    "stop_agent",
    "get_session_log",
];

/// Default cap on the total size of patches returned by `get_diff`.
const DEFAULT_DIFF_MAX_BYTES: usize = 100 * 1024;
const DEFAULT_LIST_BRANCHES_LIMIT: usize = 50;

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct CreateTaskRequest {
    #[schemars(description = "The ID of the project to create the task in. This is required!")]
    pub project_id: Uuid,
    #[schemars(description = "The title of the task")]
    pub title: String,
    #[schemars(description = "Optional description of the task")]
    pub description: Option<String>,
}

#[derive(Debug, Serialize, schemars::JsonSchema)]
pub struct CreateTaskResponse {
    pub task_id: String,
}

#[derive(Debug, Serialize, schemars::JsonSchema)]
pub struct ProjectSummary {
    #[schemars(description = "The unique identifier of the project")]
    pub id: String,
    #[schemars(description = "The name of the project")]
    pub name: String,
    #[schemars(description = "When the project was created")]
    pub created_at: String,
    #[schemars(description = "When the project was last updated")]
    pub updated_at: String,
}

impl ProjectSummary {
    fn from_project(project: Project) -> Self {
        Self {
            id: project.id.to_string(),
            name: project.name,
            created_at: project.created_at.to_rfc3339(),
            updated_at: project.updated_at.to_rfc3339(),
        }
    }
}

#[derive(Debug, Serialize, schemars::JsonSchema)]
pub struct McpRepoSummary {
    #[schemars(description = "The unique identifier of the repository")]
    pub id: String,
    #[schemars(description = "The name of the repository")]
    pub name: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ListReposRequest {
    #[schemars(description = "The ID of the project to list repositories from")]
    pub project_id: Uuid,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct GetRepoRequest {
    #[schemars(description = "The ID of the repository to retrieve")]
    pub repo_id: Uuid,
}

#[derive(Debug, Serialize, schemars::JsonSchema)]
pub struct RepoDetails {
    #[schemars(description = "The unique identifier of the repository")]
    pub id: String,
    #[schemars(description = "The name of the repository")]
    pub name: String,
    #[schemars(description = "The display name of the repository")]
    pub display_name: String,
    #[schemars(description = "The setup script that runs when initializing a workspace")]
    pub setup_script: Option<String>,
    #[schemars(description = "The cleanup script that runs when tearing down a workspace")]
    pub cleanup_script: Option<String>,
    #[schemars(description = "The dev server script that starts the development server")]
    pub dev_server_script: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct UpdateSetupScriptRequest {
    #[schemars(description = "The ID of the repository to update")]
    pub repo_id: Uuid,
    #[schemars(description = "The new setup script content (use empty string to clear)")]
    pub script: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct UpdateCleanupScriptRequest {
    #[schemars(description = "The ID of the repository to update")]
    pub repo_id: Uuid,
    #[schemars(description = "The new cleanup script content (use empty string to clear)")]
    pub script: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct UpdateDevServerScriptRequest {
    #[schemars(description = "The ID of the repository to update")]
    pub repo_id: Uuid,
    #[schemars(description = "The new dev server script content (use empty string to clear)")]
    pub script: String,
}

#[derive(Debug, Serialize, schemars::JsonSchema)]
pub struct UpdateRepoScriptResponse {
    #[schemars(description = "Whether the update was successful")]
    pub success: bool,
    #[schemars(description = "The repository ID that was updated")]
    pub repo_id: String,
    #[schemars(description = "The script field that was updated")]
    pub field: String,
}

#[derive(Debug, Serialize, schemars::JsonSchema)]
pub struct ListReposResponse {
    pub repos: Vec<McpRepoSummary>,
    pub count: usize,
    pub project_id: String,
}

#[derive(Debug, Serialize, schemars::JsonSchema)]
pub struct ListProjectsResponse {
    pub projects: Vec<ProjectSummary>,
    pub count: usize,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ListTasksRequest {
    #[schemars(description = "The ID of the project to list tasks from")]
    pub project_id: Uuid,
    #[schemars(
        description = "Optional status filter: 'todo', 'inprogress', 'inreview', 'done', 'cancelled'"
    )]
    pub status: Option<String>,
    #[schemars(description = "Maximum number of tasks to return (default: 50)")]
    pub limit: Option<i32>,
}

#[derive(Debug, Serialize, schemars::JsonSchema)]
pub struct TaskSummary {
    #[schemars(description = "The unique identifier of the task")]
    pub id: String,
    #[schemars(description = "The title of the task")]
    pub title: String,
    #[schemars(description = "Current status of the task")]
    pub status: String,
    #[schemars(description = "When the task was created")]
    pub created_at: String,
    #[schemars(description = "When the task was last updated")]
    pub updated_at: String,
    #[schemars(description = "Whether the task has an in-progress execution attempt")]
    pub has_in_progress_attempt: Option<bool>,
    #[schemars(description = "Whether the last execution attempt failed")]
    pub last_attempt_failed: Option<bool>,
    #[schemars(description = "The agent's latest note on where the task stands (markdown)")]
    pub status_summary: Option<String>,
}

impl TaskSummary {
    fn from_task_with_status(task: TaskWithAttemptStatus) -> Self {
        Self {
            id: task.id.to_string(),
            title: task.title.to_string(),
            status: task.status.to_string(),
            created_at: task.created_at.to_rfc3339(),
            updated_at: task.updated_at.to_rfc3339(),
            has_in_progress_attempt: Some(task.has_in_progress_attempt),
            last_attempt_failed: Some(task.last_attempt_failed),
            status_summary: task.task.status_summary,
        }
    }
}

#[derive(Debug, Serialize, schemars::JsonSchema)]
pub struct TaskDetails {
    #[schemars(description = "The unique identifier of the task")]
    pub id: String,
    #[schemars(description = "The title of the task")]
    pub title: String,
    #[schemars(description = "Optional description of the task")]
    pub description: Option<String>,
    #[schemars(description = "Current status of the task")]
    pub status: String,
    #[schemars(description = "When the task was created")]
    pub created_at: String,
    #[schemars(description = "When the task was last updated")]
    pub updated_at: String,
    #[schemars(description = "Whether the task has an in-progress execution attempt")]
    pub has_in_progress_attempt: Option<bool>,
    #[schemars(description = "Whether the last execution attempt failed")]
    pub last_attempt_failed: Option<bool>,
    #[schemars(description = "The agent's latest note on where the task stands (markdown)")]
    pub status_summary: Option<String>,
}

impl TaskDetails {
    fn from_task(task: Task) -> Self {
        Self {
            id: task.id.to_string(),
            title: task.title,
            description: task.description,
            status: task.status.to_string(),
            created_at: task.created_at.to_rfc3339(),
            updated_at: task.updated_at.to_rfc3339(),
            has_in_progress_attempt: None,
            last_attempt_failed: None,
            status_summary: task.status_summary,
        }
    }
}

#[derive(Debug, Serialize, schemars::JsonSchema)]
pub struct ListTasksResponse {
    pub tasks: Vec<TaskSummary>,
    pub count: usize,
    pub project_id: String,
    pub applied_filters: ListTasksFilters,
}

#[derive(Debug, Serialize, schemars::JsonSchema)]
pub struct ListTasksFilters {
    pub status: Option<String>,
    pub limit: i32,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct UpdateTaskRequest {
    #[schemars(description = "The ID of the task to update")]
    pub task_id: Uuid,
    #[schemars(description = "New title for the task")]
    pub title: Option<String>,
    #[schemars(
        description = "New description for the task. The description is the prompt an agent is started with, so it cannot be changed for the task you are working on; use `set_status_summary` to report progress instead."
    )]
    pub description: Option<String>,
    #[schemars(description = "New status: 'todo', 'inprogress', 'inreview', 'done', 'cancelled'")]
    pub status: Option<String>,
}

#[derive(Debug, Serialize, schemars::JsonSchema)]
pub struct UpdateTaskResponse {
    pub task: TaskDetails,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct DeleteTaskRequest {
    #[schemars(description = "The ID of the task to delete")]
    pub task_id: Uuid,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct McpWorkspaceRepoInput {
    #[schemars(description = "The repository ID")]
    pub repo_id: Uuid,
    #[schemars(description = "The base branch for this repository")]
    pub base_branch: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct StartWorkspaceSessionRequest {
    #[schemars(description = "The ID of the task to start")]
    pub task_id: Uuid,
    #[schemars(
        description = "The coding agent executor to run ('CLAUDE_CODE', 'AMP', 'GEMINI', 'CODEX', 'OPENCODE', 'CURSOR_AGENT', 'QWEN_CODE', 'COPILOT', 'DROID', 'ANTIGRAVITY')"
    )]
    pub executor: String,
    #[schemars(description = "Optional executor variant, if needed")]
    pub variant: Option<String>,
    #[schemars(description = "Base branch for each repository in the project")]
    pub repos: Vec<McpWorkspaceRepoInput>,
}

#[derive(Debug, Serialize, schemars::JsonSchema)]
pub struct StartWorkspaceSessionResponse {
    pub task_id: String,
    pub workspace_id: String,
}

#[derive(Debug, Serialize, schemars::JsonSchema)]
pub struct DeleteTaskResponse {
    pub deleted_task_id: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct GetTaskRequest {
    #[schemars(description = "The ID of the task to retrieve")]
    pub task_id: Uuid,
}

#[derive(Debug, Serialize, schemars::JsonSchema)]
pub struct GetTaskResponse {
    pub task: TaskDetails,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct GetBranchStatusRequest {
    #[schemars(
        description = "Repository name or ID. Omit to get the status of every repo in this workspace."
    )]
    pub repo: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ListBranchesRequest {
    #[schemars(
        description = "Repository name or ID. May be omitted when the workspace has a single repo."
    )]
    pub repo: Option<String>,
    #[schemars(
        description = "Only return branches whose name contains this text (case-insensitive)."
    )]
    pub query: Option<String>,
    #[schemars(description = "Maximum number of branches to return, newest first (default: 50).")]
    pub limit: Option<usize>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct SetTargetBranchRequest {
    #[schemars(
        description = "The new target branch, exactly as `list_branches` names it (e.g. `main` or `origin/main`)."
    )]
    pub branch: String,
    #[schemars(
        description = "Repository name or ID. May be omitted when the workspace has a single repo."
    )]
    pub repo: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct McpSetStatusSummaryRequest {
    #[schemars(
        description = "Markdown, up to 4000 characters. Lead with the state in a few words; the card shows only the first lines. Link PRs and other artifacts with [text](url). An empty string clears it."
    )]
    pub status_summary: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct McpRenameBranchRequest {
    #[schemars(description = "The new name for this workspace's branch.")]
    pub new_branch_name: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct GetDiffRequest {
    #[schemars(description = "Repository name or ID. Omit to diff every repo in this workspace.")]
    pub repo: Option<String>,
    #[schemars(
        description = "Only these files, as paths relative to the repo root. Use this to fetch patches that were omitted from an earlier call."
    )]
    pub paths: Option<Vec<String>>,
    #[schemars(description = "Return only the file list and line counts, without patches.")]
    pub stats_only: Option<bool>,
    #[schemars(
        description = "Cap on the total size of returned patches, in bytes (default: 102400)."
    )]
    pub max_bytes: Option<usize>,
}

#[derive(Debug, Serialize)]
pub struct SetTargetBranchResponse {
    pub repo_name: String,
    pub previous_target_branch: String,
    pub target_branch: String,
    pub commits_ahead: usize,
    pub commits_behind: usize,
}

#[derive(Debug, Deserialize)]
struct BranchInfo {
    name: String,
    is_remote: bool,
    last_commit_date: String,
}

#[derive(Debug, Serialize)]
pub struct McpBranch {
    pub name: String,
    pub is_remote: bool,
    pub is_target: bool,
    pub last_commit_date: String,
}

#[derive(Debug, Serialize)]
pub struct ListBranchesResponse {
    pub repo_name: String,
    pub target_branch: String,
    pub branches: Vec<McpBranch>,
    pub total_matching: usize,
}

#[derive(Debug, Serialize)]
pub struct McpDiffFile {
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub old_path: Option<String>,
    pub change: &'static str,
    pub additions: usize,
    pub deletions: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub patch: Option<String>,
    /// Why `patch` is missing, when it was asked for but not returned.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub patch_omitted: Option<&'static str>,
}

#[derive(Debug, Serialize)]
pub struct McpRepoDiff {
    pub repo_name: String,
    pub target_branch: String,
    /// Merge-base with the target branch; `git diff <base_commit>` in the repo
    /// reproduces this diff.
    pub base_commit: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub files: Vec<McpDiffFile>,
}

#[derive(Debug, Serialize)]
pub struct GetDiffResponse {
    pub repos: Vec<McpRepoDiff>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

const PATCH_OMITTED_LARGE: &str = "file too large or binary for the diff view";
const PATCH_OMITTED_BUDGET: &str = "max_bytes reached; request this file with `paths`";

/// Picks a repo of the current workspace by name or ID. `None` is accepted
/// only when there is exactly one repo.
fn resolve_repo<'a>(ctx: &'a McpContext, repo: Option<&str>) -> Result<&'a McpRepoContext, String> {
    let names = || {
        ctx.workspace_repos
            .iter()
            .map(|r| r.repo_name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };
    match repo {
        None => match ctx.workspace_repos.as_slice() {
            [only] => Ok(only),
            [] => Err("This workspace has no repositories".to_string()),
            _ => Err(format!(
                "This workspace has several repositories; pass `repo` (one of: {})",
                names()
            )),
        },
        Some(wanted) => ctx
            .workspace_repos
            .iter()
            .find(|r| r.repo_name == wanted || r.repo_id.to_string() == wanted)
            .ok_or_else(|| {
                format!(
                    "No repository `{wanted}` in this workspace (available: {})",
                    names()
                )
            }),
    }
}

fn change_kind_label(kind: &DiffChangeKind) -> &'static str {
    match kind {
        DiffChangeKind::Added => "added",
        DiffChangeKind::Deleted => "deleted",
        DiffChangeKind::Modified => "modified",
        DiffChangeKind::Renamed => "renamed",
        DiffChangeKind::Copied => "copied",
        DiffChangeKind::PermissionChange => "permission_change",
    }
}

/// Turns one file of the UI's diff (whole old/new contents) into a unified
/// patch, spending from `budget`. Patches that would overrun it are omitted, but
/// later, smaller ones may still fit.
fn render_diff_file(diff: Diff, stats_only: bool, budget: &mut usize) -> McpDiffFile {
    let path = diff
        .new_path
        .clone()
        .or_else(|| diff.old_path.clone())
        .unwrap_or_default();
    let old_path = diff.old_path.clone().filter(|old| *old != path);
    let old = diff.old_content.as_deref().unwrap_or("");
    let new = diff.new_content.as_deref().unwrap_or("");
    let (additions, deletions) = match (diff.additions, diff.deletions) {
        (Some(a), Some(d)) => (a, d),
        _ => compute_line_change_counts(old, new),
    };

    let (patch, patch_omitted) = if stats_only {
        (None, None)
    } else if diff.content_omitted {
        (None, Some(PATCH_OMITTED_LARGE))
    } else {
        let patch = create_file_patch(old_path.as_deref().unwrap_or(&path), &path, old, new);
        if patch.len() > *budget {
            (None, Some(PATCH_OMITTED_BUDGET))
        } else {
            *budget -= patch.len();
            (Some(patch), None)
        }
    };

    McpDiffFile {
        path,
        old_path,
        change: change_kind_label(&diff.change),
        additions,
        deletions,
        patch,
        patch_omitted,
    }
}

fn render_diff(repos: Vec<RepoDiff>, stats_only: bool, max_bytes: usize) -> GetDiffResponse {
    let mut budget = max_bytes;
    let repos: Vec<McpRepoDiff> = repos
        .into_iter()
        .map(|r| McpRepoDiff {
            repo_name: r.repo_name,
            target_branch: r.target_branch,
            base_commit: r.base_commit,
            error: r.error,
            files: r
                .files
                .into_iter()
                .map(|d| render_diff_file(d, stats_only, &mut budget))
                .collect(),
        })
        .collect();
    let over_budget = repos
        .iter()
        .flat_map(|r| &r.files)
        .filter(|f| f.patch_omitted == Some(PATCH_OMITTED_BUDGET))
        .count();
    let note = (over_budget > 0).then(|| {
        format!(
            "{over_budget} patch(es) omitted to stay under max_bytes ({max_bytes}). Fetch them with `paths`, raise `max_bytes`, or run `git diff <base_commit>`."
        )
    });
    GetDiffResponse { repos, note }
}

#[derive(Debug, Clone)]
pub struct TaskServer {
    client: reqwest::Client,
    base_url: String,
    tool_router: ToolRouter<TaskServer>,
    context: Option<McpContext>,
    /// Whether the looptag tools are registered.
    looptags: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, schemars::JsonSchema)]
pub struct McpRepoContext {
    #[schemars(description = "The unique identifier of the repository")]
    pub repo_id: Uuid,
    #[schemars(description = "The name of the repository")]
    pub repo_name: String,
    #[schemars(description = "The target branch for this repository in this workspace")]
    pub target_branch: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, schemars::JsonSchema)]
pub struct McpContext {
    pub project_id: Uuid,
    pub task_id: Uuid,
    pub task_title: String,
    pub workspace_id: Uuid,
    pub workspace_branch: String,
    #[schemars(
        description = "Repository info and target branches for each repo in this workspace"
    )]
    pub workspace_repos: Vec<McpRepoContext>,
}

/// Whether `task_id` is the task this agent was started for. Without a
/// workspace context there is no such task.
fn is_own_task(ctx: Option<&McpContext>, task_id: Uuid) -> bool {
    ctx.is_some_and(|ctx| ctx.task_id == task_id)
}

/// Prefer the API's `message` field when present; otherwise return the raw body
/// so a non-2xx is never reduced to a status code alone.
fn api_error_detail(body: &str) -> String {
    serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|v| {
            v.get("message")
                .and_then(|m| m.as_str())
                .map(|s| s.to_string())
        })
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| body.to_string())
}

impl TaskServer {
    pub fn new(base_url: &str) -> Self {
        Self {
            client: reqwest::Client::new(),
            base_url: base_url.to_string(),
            tool_router: Self::tool_router(),
            context: None,
            looptags: false,
        }
    }

    pub async fn init(mut self) -> Self {
        let context = self
            .fetch_context(std::time::Duration::from_millis(500))
            .await;

        let looptags = context.is_some() && self.looptags_enabled().await;
        if !looptags {
            for name in LOOPTAG_TOOLS {
                self.tool_router.map.remove(*name);
            }
        }
        self.looptags = looptags;

        if context.is_none() {
            for name in WORKSPACE_TOOLS {
                self.tool_router.map.remove(*name);
            }
            tracing::debug!(
                "Loop Rodeo context not available, workspace tools will not be registered"
            );
        } else {
            tracing::info!("Loop Rodeo context loaded, workspace tools available");
        }

        self.context = context;
        self
    }

    /// Re-fetches the workspace context. The target branches and workspace branch
    /// can change after startup (from the UI or from this agent's own tool calls),
    /// so workspace tools use this rather than the copy cached by `init`.
    // The error is the tool result handed back to the agent; its size (rmcp 3's
    // CallToolResult is ~200 bytes) is irrelevant next to the HTTP call.
    #[allow(clippy::result_large_err)]
    async fn current_context(&self) -> Result<McpContext, CallToolResult> {
        self.fetch_context(std::time::Duration::from_secs(5))
            .await
            .ok_or_else(|| {
                Self::err(
                    "Could not load the current workspace context from Loop Rodeo",
                    None,
                )
                .unwrap()
            })
    }

    /// This process's working directory, as the backend matches it against
    /// workspaces.
    fn container_ref() -> Option<String> {
        let current_dir = std::env::current_dir().ok()?;
        let canonical_path = current_dir.canonicalize().unwrap_or(current_dir);
        let normalized_path = utils::path::normalize_macos_private_alias(&canonical_path);
        Some(normalized_path.to_string_lossy().to_string())
    }

    async fn looptags_enabled(&self) -> bool {
        let Some(container_ref) = Self::container_ref() else {
            return false;
        };
        let url = self.url("/api/looptags/mcp");
        let response = tokio::time::timeout(
            std::time::Duration::from_millis(500),
            self.client
                .get(&url)
                .query(&[("container_ref", container_ref)])
                .send(),
        )
        .await;
        let Ok(Ok(response)) = response else {
            return false;
        };
        #[derive(Deserialize)]
        struct Status {
            enabled: bool,
        }
        response
            .json::<ApiResponseEnvelope<Status>>()
            .await
            .ok()
            .and_then(|r| r.data)
            .is_some_and(|s| s.enabled)
    }

    /// Forward a looptag tool call to the backend, saying who is calling: the
    /// workspace (by working directory), the session if the agent CLI passed
    /// `LR_SESSION_ID` on, and this process's pid, from which the backend can
    /// find the agent process that started it.
    async fn looptag_call(&self, tool: &str, args: serde_json::Value) -> CallToolResult {
        let Some(container_ref) = Self::container_ref() else {
            return Self::err("Could not determine the working directory", None).unwrap();
        };
        let session_id = std::env::var("LR_SESSION_ID")
            .ok()
            .and_then(|s| s.parse::<Uuid>().ok());
        let body = serde_json::json!({
            "container_ref": container_ref,
            "session_id": session_id,
            "pid": std::process::id(),
            "tool": tool,
            "args": args,
        });
        let url = self.url("/api/looptags/tool");
        match self
            .send_json::<serde_json::Value>(self.client.post(&url).json(&body))
            .await
        {
            Ok(v) => Self::success(&v).unwrap(),
            Err(e) => e,
        }
    }

    async fn fetch_context(&self, timeout: std::time::Duration) -> Option<McpContext> {
        let url = self.url("/api/containers/attempt-context");
        let query = ContainerQuery {
            container_ref: Self::container_ref()?,
        };

        let response = tokio::time::timeout(timeout, self.client.get(&url).query(&query).send())
            .await
            .ok()?
            .ok()?;

        if !response.status().is_success() {
            return None;
        }

        let api_response: ApiResponseEnvelope<WorkspaceContext> = response.json().await.ok()?;

        if !api_response.success {
            return None;
        }

        let ctx = api_response.data?;

        // Map RepoWithTargetBranch to McpRepoContext
        let workspace_repos: Vec<McpRepoContext> = ctx
            .workspace_repos
            .into_iter()
            .map(|rwb| McpRepoContext {
                repo_id: rwb.repo.id,
                repo_name: rwb.repo.name,
                target_branch: rwb.target_branch,
            })
            .collect();

        Some(McpContext {
            project_id: ctx.project.id,
            task_id: ctx.task.id,
            task_title: ctx.task.title,
            workspace_id: ctx.workspace.id,
            workspace_branch: ctx.workspace.branch,
            workspace_repos,
        })
    }
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct McpLooptagAttachRequest {
    #[schemars(
        description = "The looptag's name, e.g. `review`, or a qualified name such as `project:review`."
    )]
    pub name: String,
    #[schemars(description = "0-based position in the card's list. Default: the end.")]
    pub position: Option<usize>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct McpLooptagDetachRequest {
    #[schemars(
        description = "The name the looptag is attached under. A looptag agent may omit it to detach its own looptag."
    )]
    pub name: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct McpLooptagMoveRequest {
    #[schemars(description = "The name the looptag is attached under.")]
    pub name: String,
    #[schemars(description = "The new 0-based position in the card's list.")]
    pub position: usize,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct McpTellAgentRequest {
    #[schemars(
        description = "The message for the main agent: findings, with evidence, most important first."
    )]
    pub message: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct McpStopAgentRequest {
    #[schemars(description = "Why, for the card's record.")]
    pub reason: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct McpGetSessionLogRequest {
    #[schemars(description = "How many recent turns to return. Default 20.")]
    pub tail: Option<i64>,
    #[schemars(
        description = "Another session of this attempt to read instead of the main agent's."
    )]
    pub session_id: Option<Uuid>,
}

/// One selectable answer. Mirrors `utils::approvals::QuestionOption` on the wire;
/// kept separate so the MCP schema can carry agent-facing documentation without
/// coupling the shared type to rmcp's `schemars` version.
#[derive(Debug, Serialize, Deserialize, schemars::JsonSchema)]
pub struct McpQuestionOption {
    #[schemars(description = "Short label shown as the button, e.g. \"Postgres\".")]
    pub label: String,
    #[schemars(
        description = "One sentence on what picking this means, including the trade-off. This is how the user tells the options apart, so do not omit it."
    )]
    pub description: Option<String>,
}

/// One question. Mirrors `utils::approvals::QuestionSpec` on the wire.
#[derive(Debug, Serialize, Deserialize, schemars::JsonSchema)]
pub struct McpQuestion {
    #[schemars(
        description = "A two or three word label for the decision, e.g. \"Auth method\". Used as the card title."
    )]
    pub header: String,
    #[schemars(description = "The question itself, as a complete sentence.")]
    pub question: String,
    #[schemars(description = "Two to four options to choose between.")]
    pub options: Vec<McpQuestionOption>,
    #[serde(default)]
    #[schemars(description = "True if several options may be chosen together.")]
    pub multi_select: bool,
}

#[derive(Debug, Serialize, Deserialize, schemars::JsonSchema)]
pub struct AskUserQuestionRequest {
    #[schemars(
        description = "The questions to put to the user. Usually one; ask several at once only when the decisions are genuinely independent."
    )]
    pub questions: Vec<McpQuestion>,
}

#[derive(Debug, Deserialize)]
struct AskQuestionResponse {
    answer: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ApiResponseEnvelope<T> {
    success: bool,
    data: Option<T>,
    message: Option<String>,
    /// Structured error some endpoints return instead of `message`.
    #[serde(default)]
    error_data: Option<serde_json::Value>,
}

impl TaskServer {
    fn success<T: Serialize>(data: &T) -> Result<CallToolResult, ErrorData> {
        Ok(CallToolResult::success(vec![ContentBlock::text(
            serde_json::to_string_pretty(data)
                .unwrap_or_else(|_| "Failed to serialize response".to_string()),
        )]))
    }

    fn err_value(v: serde_json::Value) -> Result<CallToolResult, ErrorData> {
        Ok(CallToolResult::error(vec![ContentBlock::text(
            serde_json::to_string_pretty(&v)
                .unwrap_or_else(|_| "Failed to serialize error".to_string()),
        )]))
    }

    fn err<S: Into<String>>(msg: S, details: Option<S>) -> Result<CallToolResult, ErrorData> {
        let mut v = serde_json::json!({"success": false, "error": msg.into()});
        if let Some(d) = details {
            v["details"] = serde_json::json!(d.into());
        };
        Self::err_value(v)
    }

    #[allow(clippy::result_large_err)]
    async fn send_json<T: DeserializeOwned>(
        &self,
        rb: reqwest::RequestBuilder,
    ) -> Result<T, CallToolResult> {
        let resp = rb.send().await.map_err(|e| {
            Self::err("Failed to connect to Loop Rodeo API", Some(&e.to_string())).unwrap()
        })?;

        if !resp.status().is_success() {
            let status = resp.status();
            let body = resp.text().await.unwrap_or_default();
            let detail = api_error_detail(&body);
            tracing::error!(%status, %detail, "Loop Rodeo API returned non-success status");
            return Err(Self::err(
                format!("Loop Rodeo API returned error status: {status}"),
                Some(detail),
            )
            .unwrap());
        }

        let api_response = resp.json::<ApiResponseEnvelope<T>>().await.map_err(|e| {
            Self::err(
                "Failed to parse Loop Rodeo API response",
                Some(&e.to_string()),
            )
            .unwrap()
        })?;

        if !api_response.success {
            let msg = api_response
                .message
                .or_else(|| api_response.error_data.map(|d| d.to_string()))
                .unwrap_or_else(|| "Unknown error".to_string());
            tracing::error!(error = %msg, "Loop Rodeo API returned success=false");
            return Err(Self::err("Loop Rodeo API returned error", Some(&msg)).unwrap());
        }

        api_response
            .data
            .ok_or_else(|| Self::err("Loop Rodeo API response missing data field", None).unwrap())
    }

    #[allow(clippy::result_large_err)]
    async fn send_empty_json(&self, rb: reqwest::RequestBuilder) -> Result<(), CallToolResult> {
        let resp = rb.send().await.map_err(|e| {
            Self::err("Failed to connect to Loop Rodeo API", Some(&e.to_string())).unwrap()
        })?;

        if !resp.status().is_success() {
            let status = resp.status();
            let body = resp.text().await.unwrap_or_default();
            let detail = api_error_detail(&body);
            tracing::error!(%status, %detail, "Loop Rodeo API returned non-success status");
            return Err(Self::err(
                format!("Loop Rodeo API returned error status: {status}"),
                Some(detail),
            )
            .unwrap());
        }

        #[derive(Deserialize)]
        struct EmptyApiResponse {
            success: bool,
            message: Option<String>,
        }

        let api_response = resp.json::<EmptyApiResponse>().await.map_err(|e| {
            Self::err(
                "Failed to parse Loop Rodeo API response",
                Some(&e.to_string()),
            )
            .unwrap()
        })?;

        if !api_response.success {
            let msg = api_response.message.as_deref().unwrap_or("Unknown error");
            tracing::error!(error = %msg, "Loop Rodeo API returned success=false");
            return Err(Self::err("Loop Rodeo API returned error", Some(msg)).unwrap());
        }

        Ok(())
    }

    fn url(&self, path: &str) -> String {
        format!(
            "{}/{}",
            self.base_url.trim_end_matches('/'),
            path.trim_start_matches('/')
        )
    }

    /// Expands @tagname references in text by replacing them with tag content.
    /// Returns the original text if expansion fails (e.g., network error).
    /// Unknown tags are left as-is (not expanded, not an error).
    async fn expand_tags(&self, text: &str) -> String {
        // Pattern matches @tagname where tagname is non-whitespace, non-@ characters
        let tag_pattern = match Regex::new(r"@([^\s@]+)") {
            Ok(re) => re,
            Err(_) => return text.to_string(),
        };

        // Find all unique tag names referenced in the text
        let tag_names: Vec<String> = tag_pattern
            .captures_iter(text)
            .filter_map(|cap| cap.get(1).map(|m| m.as_str().to_string()))
            .collect::<std::collections::HashSet<_>>()
            .into_iter()
            .collect();

        if tag_names.is_empty() {
            return text.to_string();
        }

        // Fetch all tags from the API
        let url = self.url("/api/tags");
        let tags: Vec<Tag> = match self.client.get(&url).send().await {
            Ok(resp) if resp.status().is_success() => {
                match resp.json::<ApiResponseEnvelope<Vec<Tag>>>().await {
                    Ok(envelope) if envelope.success => envelope.data.unwrap_or_default(),
                    _ => return text.to_string(),
                }
            }
            _ => return text.to_string(),
        };

        // Build a map of tag_name -> content for quick lookup
        let tag_map: std::collections::HashMap<&str, &str> = tags
            .iter()
            .map(|t| (t.tag_name.as_str(), t.content.as_str()))
            .collect();

        // Replace each @tagname with its content (if found)
        let result = tag_pattern.replace_all(text, |caps: &regex::Captures| {
            let tag_name = caps.get(1).map(|m| m.as_str()).unwrap_or("");
            match tag_map.get(tag_name) {
                Some(content) => (*content).to_string(),
                None => caps.get(0).map(|m| m.as_str()).unwrap_or("").to_string(),
            }
        });

        result.into_owned()
    }
}

#[tool_router]
impl TaskServer {
    #[tool(
        description = "Return project, task, and workspace metadata for the current workspace session context, including the workspace branch and each repo's target branch."
    )]
    async fn get_context(&self) -> Result<CallToolResult, ErrorData> {
        match self.current_context().await {
            Ok(context) => TaskServer::success(&context),
            Err(e) => Ok(e),
        }
    }

    #[tool(
        description = "Ask the human user a multiple-choice question and wait for their answer. \
A human IS present and will answer, so use this whenever you need a decision only they can make \
rather than guessing or stopping. The call blocks until they respond, and returns their answer. \
Prefer this over writing a question in your reply and ending your turn, which nobody will see."
    )]
    async fn ask_user_question(
        &self,
        Parameters(AskUserQuestionRequest { questions }): Parameters<AskUserQuestionRequest>,
    ) -> Result<CallToolResult, ErrorData> {
        if questions.is_empty() {
            return TaskServer::err("`questions` must contain at least one question", None);
        }

        // The backend resolves which workspace - and so which conversation - this
        // is, from the directory the agent is running in.
        let Ok(current_dir) = std::env::current_dir() else {
            return TaskServer::err("could not determine the working directory", None);
        };
        let canonical = current_dir.canonicalize().unwrap_or(current_dir);
        let container_ref = utils::path::normalize_macos_private_alias(&canonical)
            .to_string_lossy()
            .to_string();

        let url = self.url("/api/questions/ask");
        // No per-request timeout: questions may sit unanswered for a long time.
        // (Cursor-agent's own MCP tools/call still hard-caps around 60s — that
        // limit is outside this server.)
        let response: AskQuestionResponse = match self
            .send_json(self.client.post(&url).json(&serde_json::json!({
                "container_ref": container_ref,
                "questions": questions,
            })))
            .await
        {
            Ok(r) => r,
            Err(e) => return Ok(e),
        };

        match response.answer {
            Some(answer) => TaskServer::success(&serde_json::json!({ "answer": answer })),
            None => TaskServer::err(
                "The user did not answer. Proceed with your best judgement, or stop and explain what you need.",
                None,
            ),
        }
    }

    #[tool(
        description = "Create a new task/ticket in a project. Always pass the `project_id` of the project you want to create the task in - it is required!"
    )]
    async fn create_task(
        &self,
        Parameters(CreateTaskRequest {
            project_id,
            title,
            description,
        }): Parameters<CreateTaskRequest>,
    ) -> Result<CallToolResult, ErrorData> {
        // Expand @tagname references in description
        let expanded_description = match description {
            Some(desc) => Some(self.expand_tags(&desc).await),
            None => None,
        };

        let url = self.url("/api/tasks");

        let task: Task = match self
            .send_json(
                self.client
                    .post(&url)
                    .json(&CreateTask::from_title_description(
                        project_id,
                        title,
                        expanded_description,
                    )),
            )
            .await
        {
            Ok(t) => t,
            Err(e) => return Ok(e),
        };

        TaskServer::success(&CreateTaskResponse {
            task_id: task.id.to_string(),
        })
    }

    #[tool(description = "List all the available projects")]
    async fn list_projects(&self) -> Result<CallToolResult, ErrorData> {
        let url = self.url("/api/projects");
        let projects: Vec<Project> = match self.send_json(self.client.get(&url)).await {
            Ok(ps) => ps,
            Err(e) => return Ok(e),
        };

        let project_summaries: Vec<ProjectSummary> = projects
            .into_iter()
            .map(ProjectSummary::from_project)
            .collect();

        let response = ListProjectsResponse {
            count: project_summaries.len(),
            projects: project_summaries,
        };

        TaskServer::success(&response)
    }

    #[tool(description = "List all repositories for a project. `project_id` is required!")]
    async fn list_repos(
        &self,
        Parameters(ListReposRequest { project_id }): Parameters<ListReposRequest>,
    ) -> Result<CallToolResult, ErrorData> {
        let url = self.url(&format!("/api/projects/{}/repositories", project_id));
        let repos: Vec<Repo> = match self.send_json(self.client.get(&url)).await {
            Ok(rs) => rs,
            Err(e) => return Ok(e),
        };

        let repo_summaries: Vec<McpRepoSummary> = repos
            .into_iter()
            .map(|r| McpRepoSummary {
                id: r.id.to_string(),
                name: r.name,
            })
            .collect();

        let response = ListReposResponse {
            count: repo_summaries.len(),
            repos: repo_summaries,
            project_id: project_id.to_string(),
        };

        TaskServer::success(&response)
    }

    #[tool(
        description = "Get detailed information about a repository including its scripts. Use `list_repos` to find available repo IDs."
    )]
    async fn get_repo(
        &self,
        Parameters(GetRepoRequest { repo_id }): Parameters<GetRepoRequest>,
    ) -> Result<CallToolResult, ErrorData> {
        let url = self.url(&format!("/api/repos/{}", repo_id));
        let repo: Repo = match self.send_json(self.client.get(&url)).await {
            Ok(r) => r,
            Err(e) => return Ok(e),
        };
        TaskServer::success(&RepoDetails {
            id: repo.id.to_string(),
            name: repo.name,
            display_name: repo.display_name,
            setup_script: repo.setup_script,
            cleanup_script: repo.cleanup_script,
            dev_server_script: repo.dev_server_script,
        })
    }

    #[tool(
        description = "Update a repository's setup script. The setup script runs when initializing a workspace."
    )]
    async fn update_setup_script(
        &self,
        Parameters(UpdateSetupScriptRequest { repo_id, script }): Parameters<
            UpdateSetupScriptRequest,
        >,
    ) -> Result<CallToolResult, ErrorData> {
        let url = self.url(&format!("/api/repos/{}", repo_id));
        let script_value = if script.is_empty() {
            None
        } else {
            Some(script)
        };
        let payload = serde_json::json!({
            "setup_script": script_value
        });
        let _repo: Repo = match self.send_json(self.client.put(&url).json(&payload)).await {
            Ok(r) => r,
            Err(e) => return Ok(e),
        };
        TaskServer::success(&UpdateRepoScriptResponse {
            success: true,
            repo_id: repo_id.to_string(),
            field: "setup_script".to_string(),
        })
    }

    #[tool(
        description = "Update a repository's cleanup script. The cleanup script runs when tearing down a workspace."
    )]
    async fn update_cleanup_script(
        &self,
        Parameters(UpdateCleanupScriptRequest { repo_id, script }): Parameters<
            UpdateCleanupScriptRequest,
        >,
    ) -> Result<CallToolResult, ErrorData> {
        let url = self.url(&format!("/api/repos/{}", repo_id));
        let script_value = if script.is_empty() {
            None
        } else {
            Some(script)
        };
        let payload = serde_json::json!({
            "cleanup_script": script_value
        });
        let _repo: Repo = match self.send_json(self.client.put(&url).json(&payload)).await {
            Ok(r) => r,
            Err(e) => return Ok(e),
        };
        TaskServer::success(&UpdateRepoScriptResponse {
            success: true,
            repo_id: repo_id.to_string(),
            field: "cleanup_script".to_string(),
        })
    }

    #[tool(
        description = "Update a repository's dev server script. The dev server script starts the development server for the repository."
    )]
    async fn update_dev_server_script(
        &self,
        Parameters(UpdateDevServerScriptRequest { repo_id, script }): Parameters<
            UpdateDevServerScriptRequest,
        >,
    ) -> Result<CallToolResult, ErrorData> {
        let url = self.url(&format!("/api/repos/{}", repo_id));
        let script_value = if script.is_empty() {
            None
        } else {
            Some(script)
        };
        let payload = serde_json::json!({
            "dev_server_script": script_value
        });
        let _repo: Repo = match self.send_json(self.client.put(&url).json(&payload)).await {
            Ok(r) => r,
            Err(e) => return Ok(e),
        };
        TaskServer::success(&UpdateRepoScriptResponse {
            success: true,
            repo_id: repo_id.to_string(),
            field: "dev_server_script".to_string(),
        })
    }

    #[tool(
        description = "List all the task/tickets in a project with optional filtering and execution status. `project_id` is required!"
    )]
    async fn list_tasks(
        &self,
        Parameters(ListTasksRequest {
            project_id,
            status,
            limit,
        }): Parameters<ListTasksRequest>,
    ) -> Result<CallToolResult, ErrorData> {
        let status_filter = if let Some(ref status_str) = status {
            match TaskStatus::from_str(status_str) {
                Ok(s) => Some(s),
                Err(_) => {
                    return Self::err(
                        "Invalid status filter. Valid values: 'todo', 'inprogress', 'inreview', 'done', 'cancelled'".to_string(),
                        Some(status_str.to_string()),
                    );
                }
            }
        } else {
            None
        };

        let url = self.url(&format!("/api/tasks?project_id={}", project_id));
        let all_tasks: Vec<TaskWithAttemptStatus> =
            match self.send_json(self.client.get(&url)).await {
                Ok(t) => t,
                Err(e) => return Ok(e),
            };

        let task_limit = limit.unwrap_or(50).max(0) as usize;
        let filtered = all_tasks.into_iter().filter(|t| {
            if let Some(ref want) = status_filter {
                &t.status == want
            } else {
                true
            }
        });
        let limited: Vec<TaskWithAttemptStatus> = filtered.take(task_limit).collect();

        let task_summaries: Vec<TaskSummary> = limited
            .into_iter()
            .map(TaskSummary::from_task_with_status)
            .collect();

        let response = ListTasksResponse {
            count: task_summaries.len(),
            tasks: task_summaries,
            project_id: project_id.to_string(),
            applied_filters: ListTasksFilters {
                status: status.clone(),
                limit: task_limit as i32,
            },
        };

        TaskServer::success(&response)
    }

    #[tool(
        description = "Start working on a task by creating and launching a new workspace session."
    )]
    async fn start_workspace_session(
        &self,
        Parameters(StartWorkspaceSessionRequest {
            task_id,
            executor,
            variant,
            repos,
        }): Parameters<StartWorkspaceSessionRequest>,
    ) -> Result<CallToolResult, ErrorData> {
        if repos.is_empty() {
            return Self::err(
                "At least one repository must be specified.".to_string(),
                None::<String>,
            );
        }

        let executor_trimmed = executor.trim();
        if executor_trimmed.is_empty() {
            return Self::err("Executor must not be empty.".to_string(), None::<String>);
        }

        let normalized_executor = executor_trimmed.replace('-', "_").to_ascii_uppercase();
        let base_executor = match BaseCodingAgent::from_str(&normalized_executor) {
            Ok(exec) => exec,
            Err(_) => {
                return Self::err(
                    format!("Unknown executor '{executor_trimmed}'."),
                    None::<String>,
                );
            }
        };

        let variant = variant.and_then(|v| {
            let trimmed = v.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        });

        let executor_profile_id = ExecutorProfileId {
            executor: base_executor,
            variant,
        };

        let workspace_repos: Vec<WorkspaceRepoInput> = repos
            .into_iter()
            .map(|r| WorkspaceRepoInput {
                repo_id: r.repo_id,
                target_branch: r.base_branch,
            })
            .collect();

        let payload = CreateTaskAttemptBody {
            task_id,
            executor_profile_id,
            repos: workspace_repos,
        };

        let url = self.url("/api/task-attempts");
        let workspace: Workspace = match self.send_json(self.client.post(&url).json(&payload)).await
        {
            Ok(workspace) => workspace,
            Err(e) => return Ok(e),
        };

        let response = StartWorkspaceSessionResponse {
            task_id: workspace.task_id.to_string(),
            workspace_id: workspace.id.to_string(),
        };

        TaskServer::success(&response)
    }

    #[tool(
        description = "Update an existing task/ticket's title, description, or status. `task_id` is required. `title`, `description`, and `status` are optional. To report progress on your own task, use `set_status_summary`, not this."
    )]
    async fn update_task(
        &self,
        Parameters(UpdateTaskRequest {
            task_id,
            title,
            description,
            status,
        }): Parameters<UpdateTaskRequest>,
    ) -> Result<CallToolResult, ErrorData> {
        if description.is_some() && is_own_task(self.context.as_ref(), task_id) {
            return Self::err(
                "Refusing to change the description of the task you are working on: it is the prompt you were started with, and the next attempt would be started from your edit. Use `set_status_summary` to report progress on the card.",
                None,
            );
        }

        let status = if let Some(ref status_str) = status {
            match TaskStatus::from_str(status_str) {
                Ok(s) => Some(s),
                Err(_) => {
                    return Self::err(
                        "Invalid status filter. Valid values: 'todo', 'inprogress', 'inreview', 'done', 'cancelled'".to_string(),
                        Some(status_str.to_string()),
                    );
                }
            }
        } else {
            None
        };

        // Expand @tagname references in description
        let expanded_description = match description {
            Some(desc) => Some(self.expand_tags(&desc).await),
            None => None,
        };

        let payload = UpdateTask {
            title,
            description: expanded_description,
            status,
            parent_workspace_id: None,
            image_ids: None,
        };
        let url = self.url(&format!("/api/tasks/{}", task_id));
        let updated_task: Task = match self.send_json(self.client.put(&url).json(&payload)).await {
            Ok(t) => t,
            Err(e) => return Ok(e),
        };

        let details = TaskDetails::from_task(updated_task);
        let response = UpdateTaskResponse { task: details };
        TaskServer::success(&response)
    }

    #[tool(description = "Delete a task/ticket. `task_id` is required.")]
    async fn delete_task(
        &self,
        Parameters(DeleteTaskRequest { task_id }): Parameters<DeleteTaskRequest>,
    ) -> Result<CallToolResult, ErrorData> {
        let url = self.url(&format!("/api/tasks/{}", task_id));
        if let Err(e) = self.send_empty_json(self.client.delete(&url)).await {
            return Ok(e);
        }

        let response = DeleteTaskResponse {
            deleted_task_id: Some(task_id.to_string()),
        };

        TaskServer::success(&response)
    }

    #[tool(
        description = "Get detailed information (like task description) about a specific task/ticket. You can use `list_tasks` to find the `task_ids` of all tasks in a project. `task_id` is required."
    )]
    async fn get_task(
        &self,
        Parameters(GetTaskRequest { task_id }): Parameters<GetTaskRequest>,
    ) -> Result<CallToolResult, ErrorData> {
        let url = self.url(&format!("/api/tasks/{}", task_id));
        let task: Task = match self.send_json(self.client.get(&url)).await {
            Ok(t) => t,
            Err(e) => return Ok(e),
        };

        let details = TaskDetails::from_task(task);
        let response = GetTaskResponse { task: details };

        TaskServer::success(&response)
    }

    #[tool(
        description = "Get Loop Rodeo's git status for this workspace, per repo: commits ahead of/behind the target branch, uncommitted and untracked file counts, rebase/conflict state, and merges or pull requests Loop Rodeo knows about. This is the status the user sees in the Loop Rodeo UI."
    )]
    async fn get_branch_status(
        &self,
        Parameters(GetBranchStatusRequest { repo }): Parameters<GetBranchStatusRequest>,
    ) -> Result<CallToolResult, ErrorData> {
        let ctx = match self.current_context().await {
            Ok(c) => c,
            Err(e) => return Ok(e),
        };
        let only_repo = match repo.as_deref() {
            Some(r) => match resolve_repo(&ctx, Some(r)) {
                Ok(r) => Some(r.repo_id),
                Err(msg) => return Self::err(msg, None),
            },
            None => None,
        };

        let url = self.url(&format!(
            "/api/task-attempts/{}/branch-status",
            ctx.workspace_id
        ));
        let statuses: Vec<serde_json::Value> = match self.send_json(self.client.get(&url)).await {
            Ok(s) => s,
            Err(e) => return Ok(e),
        };
        let statuses: Vec<serde_json::Value> = statuses
            .into_iter()
            .filter(|s| match only_repo {
                Some(id) => s.get("repo_id").and_then(|v| v.as_str()) == Some(&id.to_string()),
                None => true,
            })
            .collect();

        TaskServer::success(&statuses)
    }

    #[tool(
        description = "List the branches of a repo in this workspace that can be used as its target branch, newest first. The current target is marked `is_target`."
    )]
    async fn list_branches(
        &self,
        Parameters(ListBranchesRequest { repo, query, limit }): Parameters<ListBranchesRequest>,
    ) -> Result<CallToolResult, ErrorData> {
        let ctx = match self.current_context().await {
            Ok(c) => c,
            Err(e) => return Ok(e),
        };
        let repo = match resolve_repo(&ctx, repo.as_deref()) {
            Ok(r) => r,
            Err(msg) => return Self::err(msg, None),
        };

        let url = self.url(&format!("/api/repos/{}/branches", repo.repo_id));
        let mut branches: Vec<BranchInfo> = match self.send_json(self.client.get(&url)).await {
            Ok(b) => b,
            Err(e) => return Ok(e),
        };
        if let Some(q) = query.as_deref().map(str::to_lowercase) {
            branches.retain(|b| b.name.to_lowercase().contains(&q));
        }
        // RFC 3339 timestamps in UTC sort chronologically as strings
        branches.sort_by(|a, b| b.last_commit_date.cmp(&a.last_commit_date));
        let total_matching = branches.len();
        let branches = branches
            .into_iter()
            .take(limit.unwrap_or(DEFAULT_LIST_BRANCHES_LIMIT))
            .map(|b| McpBranch {
                is_target: b.name == repo.target_branch,
                name: b.name,
                is_remote: b.is_remote,
                last_commit_date: b.last_commit_date,
            })
            .collect();

        TaskServer::success(&ListBranchesResponse {
            repo_name: repo.repo_name.clone(),
            target_branch: repo.target_branch.clone(),
            branches,
            total_matching,
        })
    }

    #[tool(
        description = "Change the target branch Loop Rodeo uses for this workspace: the branch the user's diff view compares against, and that merges and PRs go into. Does not touch the worktree or rebase anything. The Loop Rodeo UI follows the change within a few seconds."
    )]
    async fn set_target_branch(
        &self,
        Parameters(SetTargetBranchRequest { branch, repo }): Parameters<SetTargetBranchRequest>,
    ) -> Result<CallToolResult, ErrorData> {
        let ctx = match self.current_context().await {
            Ok(c) => c,
            Err(e) => return Ok(e),
        };
        let repo = match resolve_repo(&ctx, repo.as_deref()) {
            Ok(r) => r,
            Err(msg) => return Self::err(msg, None),
        };

        let url = self.url(&format!(
            "/api/task-attempts/{}/change-target-branch",
            ctx.workspace_id
        ));
        let payload = ChangeTargetBranchRequest {
            repo_id: repo.repo_id,
            new_target_branch: branch,
        };
        let response: ChangeTargetBranchResponse =
            match self.send_json(self.client.post(&url).json(&payload)).await {
                Ok(r) => r,
                Err(e) => return Ok(e),
            };

        let (commits_ahead, commits_behind) = response.status;
        TaskServer::success(&SetTargetBranchResponse {
            repo_name: repo.repo_name.clone(),
            previous_target_branch: repo.target_branch.clone(),
            target_branch: response.new_target_branch,
            commits_ahead,
            commits_behind,
        })
    }

    #[tool(
        description = "Set the status note on this task's kanban card, replacing the previous one. The card otherwise shows the original prompt, which says nothing about how the work is going, so keep this current: set it once you understand the task, when the state changes materially (blocked, PR opened, waiting on review), and before you finish. Write for someone scanning the board: what state the work is in and what, if anything, it needs from them, not a log of steps. Markdown is rendered; link pull requests and other artifacts, e.g. `PR open: [#123](https://github.com/org/repo/pull/123), CI green, awaiting review`."
    )]
    async fn set_status_summary(
        &self,
        Parameters(McpSetStatusSummaryRequest { status_summary }): Parameters<
            McpSetStatusSummaryRequest,
        >,
    ) -> Result<CallToolResult, ErrorData> {
        let ctx = match self.current_context().await {
            Ok(c) => c,
            Err(e) => return Ok(e),
        };

        let url = self.url(&format!("/api/tasks/{}/status-summary", ctx.task_id));
        let payload = SetTaskStatusSummary { status_summary };
        let task: Task = match self.send_json(self.client.put(&url).json(&payload)).await {
            Ok(t) => t,
            Err(e) => return Ok(e),
        };

        TaskServer::success(&serde_json::json!({ "status_summary": task.status_summary }))
    }

    #[tool(
        description = "Rename this workspace's git branch, in every repo of the workspace, and record the new name in Loop Rodeo. Use this instead of `git branch -m`, which Loop Rodeo would not know about. Refused while a pull request is open for the branch."
    )]
    async fn rename_branch(
        &self,
        Parameters(McpRenameBranchRequest { new_branch_name }): Parameters<McpRenameBranchRequest>,
    ) -> Result<CallToolResult, ErrorData> {
        let ctx = match self.current_context().await {
            Ok(c) => c,
            Err(e) => return Ok(e),
        };

        let url = self.url(&format!(
            "/api/task-attempts/{}/rename-branch",
            ctx.workspace_id
        ));
        let payload = RenameBranchRequest { new_branch_name };
        let response: RenameBranchResponse =
            match self.send_json(self.client.post(&url).json(&payload)).await {
                Ok(r) => r,
                Err(e) => return Ok(e),
            };

        TaskServer::success(&serde_json::json!({
            "previous_branch": ctx.workspace_branch,
            "branch": response.branch,
        }))
    }

    #[tool(
        description = "Show the code diff exactly as the user sees it in Loop Rodeo's diff view: per repo, the worktree (including uncommitted and untracked changes) against the merge-base with the target branch. Returns each changed file with its line counts and a unified patch. Patches are capped by `max_bytes`; omitted ones can be fetched with `paths`."
    )]
    async fn get_diff(
        &self,
        Parameters(GetDiffRequest {
            repo,
            paths,
            stats_only,
            max_bytes,
        }): Parameters<GetDiffRequest>,
    ) -> Result<CallToolResult, ErrorData> {
        let ctx = match self.current_context().await {
            Ok(c) => c,
            Err(e) => return Ok(e),
        };
        let repo_id = match repo.as_deref() {
            Some(r) => match resolve_repo(&ctx, Some(r)) {
                Ok(r) => Some(r.repo_id),
                Err(msg) => return Self::err(msg, None),
            },
            None => None,
        };
        let stats_only = stats_only.unwrap_or(false);

        let url = self.url(&format!("/api/task-attempts/{}/diff", ctx.workspace_id));
        let payload = WorkspaceDiffRequest {
            repo_id,
            paths,
            stats_only,
        };
        let repos: Vec<RepoDiff> = match self.send_json(self.client.post(&url).json(&payload)).await
        {
            Ok(r) => r,
            Err(e) => return Ok(e),
        };

        TaskServer::success(&render_diff(
            repos,
            stats_only,
            max_bytes.unwrap_or(DEFAULT_DIFF_MAX_BYTES),
        ))
    }

    #[tool(
        description = "List the looptags attached to this card, in card order (the order they act in), and every looptag that could be attached, with where each is defined. Looptags are named pieces of orchestration attached to a card: they add standing instructions to turns, and start looptag agents when the main agent's turn ends or on a timer."
    )]
    async fn looptag_list(&self) -> Result<CallToolResult, ErrorData> {
        Ok(self
            .looptag_call("looptag_list", serde_json::json!({}))
            .await)
    }

    #[tool(
        description = "Attach a looptag to this card. `name` is a looptag's name, or a qualified name such as `project:review` or `user:review` to pick a definition another one shadows. It goes at the end of the card's list unless you give a 0-based `position`. Returns the looptag's turn-start instructions, if it has any: follow them from now on."
    )]
    async fn looptag_attach(
        &self,
        Parameters(req): Parameters<McpLooptagAttachRequest>,
    ) -> Result<CallToolResult, ErrorData> {
        Ok(self
            .looptag_call(
                "looptag_attach",
                serde_json::json!({"name": req.name, "position": req.position}),
            )
            .await)
    }

    #[tool(
        description = "Detach a looptag from this card, by the name it is attached under. A looptag agent may omit `name` to detach the looptag that started it."
    )]
    async fn looptag_detach(
        &self,
        Parameters(req): Parameters<McpLooptagDetachRequest>,
    ) -> Result<CallToolResult, ErrorData> {
        Ok(self
            .looptag_call("looptag_detach", serde_json::json!({"name": req.name}))
            .await)
    }

    #[tool(
        description = "Move an attached looptag to a 0-based `position` in this card's list. The list order is the order looptags act in when several respond to the same event."
    )]
    async fn looptag_move(
        &self,
        Parameters(req): Parameters<McpLooptagMoveRequest>,
    ) -> Result<CallToolResult, ErrorData> {
        Ok(self
            .looptag_call(
                "looptag_move",
                serde_json::json!({"name": req.name, "position": req.position}),
            )
            .await)
    }

    #[tool(
        description = "Send this card's main agent a message. Only for looptag agents. The call returns at once; the message is delivered when your run ends and the main agent is idle, together with other looptags' messages, labelled as coming from your looptag. Put everything in one message."
    )]
    async fn tell_agent(
        &self,
        Parameters(req): Parameters<McpTellAgentRequest>,
    ) -> Result<CallToolResult, ErrorData> {
        Ok(self
            .looptag_call("tell_agent", serde_json::json!({"message": req.message}))
            .await)
    }

    #[tool(
        description = "Stop this card's main agent in the middle of its turn. Only for looptag agents. Messages you send with `tell_agent` are still delivered, and start its next turn. Use this only when letting it continue would waste its work."
    )]
    async fn stop_agent(
        &self,
        Parameters(req): Parameters<McpStopAgentRequest>,
    ) -> Result<CallToolResult, ErrorData> {
        Ok(self
            .looptag_call("stop_agent", serde_json::json!({"reason": req.reason}))
            .await)
    }

    #[tool(
        description = "Read this card's main agent's conversation (or another session's, by `session_id`): for each recent turn, the message it was given and its final reply. Tool calls in between are not included. `tail` is how many turns, default 20."
    )]
    async fn get_session_log(
        &self,
        Parameters(req): Parameters<McpGetSessionLogRequest>,
    ) -> Result<CallToolResult, ErrorData> {
        Ok(self
            .looptag_call(
                "get_session_log",
                serde_json::json!({"tail": req.tail, "session_id": req.session_id}),
            )
            .await)
    }
}

// rmcp 3 defaults to a fresh `Self::tool_router()` per request; use this
// instance's router, which `init` trims when there is no workspace context.
#[tool_handler(router = self.tool_router)]
impl ServerHandler for TaskServer {
    fn get_info(&self) -> ServerConfig {
        let mut instruction = "A task and project management server. If you need to create or update tickets or tasks then use these tools. Most of them absolutely require that you pass the `project_id` of the project that you are currently working on. You can get project ids by using `list projects`. Call `list_tasks` to fetch the `task_ids` of all the tasks in a project. TOOLS: 'list_projects', 'list_tasks', 'create_task', 'start_workspace_session', 'get_task', 'update_task', 'delete_task', 'list_repos', 'get_repo', 'update_setup_script', 'update_cleanup_script', 'update_dev_server_script'. Make sure to pass `project_id`, `task_id`, or `repo_id` where required. You can use list tools to get the available ids.".to_string();
        if self.context.is_some() {
            let context_instruction = "You are running inside a Loop Rodeo workspace. Use 'get_context' to fetch project/task/workspace metadata for it. Git tools for this workspace (no IDs needed): 'get_branch_status', 'get_diff' (the diff exactly as the user sees it), 'list_branches', 'set_target_branch', 'rename_branch'. Keep this task's kanban card current with 'set_status_summary' (markdown; link any PR you open).";
            instruction = format!("{} {}", context_instruction, instruction);
        }
        if self.looptags {
            instruction = format!(
                "{instruction} Looptags on this card (orchestration attached to the card): 'looptag_list', 'looptag_attach', 'looptag_detach', 'looptag_move'; looptag agents talk to the main agent with 'tell_agent' and 'stop_agent', and read its conversation with 'get_session_log'."
            );
        }

        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_protocol_version(ProtocolVersion::V_2025_03_26)
            .with_server_info(Implementation::new("vibe-kanban", "1.0.0"))
            .with_instructions(instruction)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo_ctx(name: &str) -> McpRepoContext {
        McpRepoContext {
            repo_id: Uuid::new_v4(),
            repo_name: name.to_string(),
            target_branch: "main".to_string(),
        }
    }

    fn ctx(repos: Vec<McpRepoContext>) -> McpContext {
        McpContext {
            project_id: Uuid::new_v4(),
            task_id: Uuid::new_v4(),
            task_title: "t".to_string(),
            workspace_id: Uuid::new_v4(),
            workspace_branch: "lr/t".to_string(),
            workspace_repos: repos,
        }
    }

    #[test]
    fn own_task_is_the_one_in_the_workspace_context() {
        let ctx = ctx(vec![]);
        assert!(is_own_task(Some(&ctx), ctx.task_id));
        assert!(!is_own_task(Some(&ctx), Uuid::new_v4()));
        assert!(!is_own_task(None, ctx.task_id));
    }

    fn modified(path: &str, old: &str, new: &str) -> Diff {
        Diff {
            change: DiffChangeKind::Modified,
            old_path: Some(path.to_string()),
            new_path: Some(path.to_string()),
            old_content: Some(old.to_string()),
            new_content: Some(new.to_string()),
            content_omitted: false,
            additions: None,
            deletions: None,
            repo_id: None,
        }
    }

    fn repo_diff(files: Vec<Diff>) -> RepoDiff {
        RepoDiff {
            repo_id: Uuid::new_v4(),
            repo_name: "app".to_string(),
            target_branch: "main".to_string(),
            base_commit: Some("abc".to_string()),
            error: None,
            files,
        }
    }

    #[test]
    fn resolve_repo_defaults_to_the_only_repo() {
        let c = ctx(vec![repo_ctx("app")]);
        assert_eq!(resolve_repo(&c, None).unwrap().repo_name, "app");
    }

    #[test]
    fn resolve_repo_requires_a_choice_when_ambiguous() {
        let c = ctx(vec![repo_ctx("app"), repo_ctx("lib")]);
        let err = resolve_repo(&c, None).unwrap_err();
        assert!(err.contains("app, lib"), "{err}");
    }

    #[test]
    fn resolve_repo_matches_name_or_id() {
        let c = ctx(vec![repo_ctx("app"), repo_ctx("lib")]);
        let lib_id = c.workspace_repos[1].repo_id.to_string();
        assert_eq!(resolve_repo(&c, Some("lib")).unwrap().repo_name, "lib");
        assert_eq!(resolve_repo(&c, Some(&lib_id)).unwrap().repo_name, "lib");
        assert!(resolve_repo(&c, Some("nope")).is_err());
    }

    #[test]
    fn render_diff_produces_patches_and_counts() {
        let out = render_diff(
            vec![repo_diff(vec![modified(
                "a.txt",
                "one\ntwo\n",
                "one\nthree\n",
            )])],
            false,
            DEFAULT_DIFF_MAX_BYTES,
        );
        let f = &out.repos[0].files[0];
        assert_eq!((f.additions, f.deletions), (1, 1));
        let patch = f.patch.as_deref().unwrap();
        assert!(
            patch.contains("-two\n") && patch.contains("+three\n"),
            "{patch}"
        );
        assert!(f.patch_omitted.is_none());
        assert!(out.note.is_none());
    }

    #[test]
    fn render_diff_skips_patches_over_budget_but_keeps_later_small_ones() {
        let big = "x\n".repeat(500);
        let out = render_diff(
            vec![repo_diff(vec![
                modified("big.txt", "", &big),
                modified("small.txt", "a\n", "b\n"),
            ])],
            false,
            200,
        );
        let files = &out.repos[0].files;
        assert_eq!(files[0].patch_omitted, Some(PATCH_OMITTED_BUDGET));
        assert_eq!(files[0].additions, 500);
        assert!(files[1].patch.is_some());
        assert!(out.note.unwrap().starts_with("1 patch"));
    }

    #[test]
    fn render_diff_reports_content_the_ui_omitted() {
        let mut d = modified("huge.bin", "", "");
        d.content_omitted = true;
        d.old_content = None;
        d.new_content = None;
        d.additions = Some(7);
        d.deletions = Some(0);
        let out = render_diff(vec![repo_diff(vec![d])], false, DEFAULT_DIFF_MAX_BYTES);
        let f = &out.repos[0].files[0];
        assert_eq!(f.patch_omitted, Some(PATCH_OMITTED_LARGE));
        assert_eq!(f.additions, 7);
    }

    #[test]
    fn render_diff_stats_only_has_no_patches() {
        let out = render_diff(
            vec![repo_diff(vec![modified("a.txt", "a\n", "b\n")])],
            true,
            DEFAULT_DIFF_MAX_BYTES,
        );
        let f = &out.repos[0].files[0];
        assert!(f.patch.is_none() && f.patch_omitted.is_none());
    }

    #[test]
    fn render_diff_reports_renames() {
        let mut d = modified("new.rs", "a\n", "a\n");
        d.change = DiffChangeKind::Renamed;
        d.old_path = Some("old.rs".to_string());
        let out = render_diff(vec![repo_diff(vec![d])], false, DEFAULT_DIFF_MAX_BYTES);
        let f = &out.repos[0].files[0];
        assert_eq!(
            (f.path.as_str(), f.old_path.as_deref()),
            ("new.rs", Some("old.rs"))
        );
        assert_eq!(f.change, "renamed");
    }
}
