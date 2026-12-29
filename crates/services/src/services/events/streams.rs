use db::models::{
    execution_process::ExecutionProcess,
    project::Project,
    scratch::Scratch,
    task::{Task, TaskWithAttemptStatus},
    workspace::Workspace,
};
use futures::StreamExt;
use serde_json::json;
use tokio_stream::wrappers::{BroadcastStream, errors::BroadcastStreamRecvError};
use utils::log_msg::LogMsg;
use uuid::Uuid;

use super::{
    EventService,
    patches::{execution_process_patch, project_patch},
    types::{EventError, EventPatch, RecordTypes},
};

/// `{"op":"replace","path":<path>,"value":{<id>: <item>, ...}}`: the whole
/// collection, keyed by id, as the opening snapshot (and any resync) sends it.
fn replace_collection<T: serde::Serialize>(
    path: &str,
    items: impl IntoIterator<Item = (String, T)>,
) -> LogMsg {
    let map: serde_json::Map<String, serde_json::Value> = items
        .into_iter()
        .map(|(id, item)| (id, serde_json::to_value(item).unwrap()))
        .collect();
    let patch = json!([{ "op": "replace", "path": path, "value": map }]);
    LogMsg::JsonPatch(serde_json::from_value(patch).unwrap())
}

async fn tasks_snapshot(pool: &sqlx::SqlitePool, project_id: Uuid) -> Result<LogMsg, sqlx::Error> {
    let tasks = Task::find_by_project_id_with_attempt_status(pool, project_id).await?;
    Ok(replace_collection(
        "/tasks",
        tasks.into_iter().map(|t| (t.id.to_string(), t)),
    ))
}

async fn execution_processes_snapshot(
    pool: &sqlx::SqlitePool,
    session_id: Uuid,
    show_soft_deleted: bool,
) -> Result<LogMsg, sqlx::Error> {
    let processes =
        ExecutionProcess::find_by_session_id(pool, session_id, show_soft_deleted).await?;
    Ok(replace_collection(
        "/execution_processes",
        processes.into_iter().map(|p| (p.id.to_string(), p)),
    ))
}

async fn workspaces_snapshot(
    pool: &sqlx::SqlitePool,
    archived: Option<bool>,
    limit: Option<i64>,
) -> Result<LogMsg, sqlx::Error> {
    let workspaces = Workspace::find_all_with_status(pool, archived, limit).await?;
    Ok(replace_collection(
        "/workspaces",
        workspaces.into_iter().map(|w| (w.id.to_string(), w)),
    ))
}

/// The scratch item, or null. Errors (e.g. corrupted/malformed data) count as
/// "not found", so the websocket doesn't close and retry indefinitely.
async fn scratch_snapshot(
    pool: &sqlx::SqlitePool,
    scratch_id: Uuid,
    scratch_type: &db::models::scratch::ScratchType,
) -> LogMsg {
    let scratch = match Scratch::find_by_id(pool, scratch_id, scratch_type).await {
        Ok(scratch) => scratch,
        Err(e) => {
            tracing::warn!(
                scratch_id = %scratch_id,
                scratch_type = %scratch_type,
                error = %e,
                "Failed to load scratch, treating as empty"
            );
            None
        }
    };
    let patch = json!([{ "op": "replace", "path": "/scratch", "value": scratch }]);
    LogMsg::JsonPatch(serde_json::from_value(patch).unwrap())
}

/// What a stream sends after its subscriber fell so far behind that the
/// broadcast channel dropped messages: a fresh snapshot, since the client's
/// copy can no longer be patched up to date.
fn resync(
    stream: &'static str,
    skipped: u64,
    snapshot: Result<LogMsg, sqlx::Error>,
) -> Option<Result<LogMsg, std::io::Error>> {
    tracing::warn!(stream, skipped, "stream lagged; resyncing snapshot");
    match snapshot {
        Ok(msg) => Some(Ok(msg)),
        Err(err) => {
            tracing::error!(stream, error = %err, "failed to resync after lag");
            Some(Err(std::io::Error::other(format!(
                "failed to resync {stream} after lag: {err}"
            ))))
        }
    }
}

impl EventService {
    /// Stream raw task messages for a specific project with initial snapshot
    pub async fn stream_tasks_raw(
        &self,
        project_id: Uuid,
    ) -> Result<futures::stream::BoxStream<'static, Result<LogMsg, std::io::Error>>, EventError>
    {
        // Subscribe before reading the snapshot: a change committed in between
        // would otherwise be in neither, and the client would keep the stale
        // state until it reconnects. Seeing a change twice is harmless.
        let receiver = self.msg_store.get_receiver();
        let initial_msg = tasks_snapshot(&self.db.pool, project_id).await?;

        // Clone necessary data for the async filter
        let db_pool = self.db.pool.clone();

        // Get filtered event stream
        let filtered_stream = BroadcastStream::new(receiver).filter_map(move |msg_result| {
            let db_pool = db_pool.clone();
            async move {
                match msg_result {
                    Ok(LogMsg::JsonPatch(patch)) => {
                        // Filter events based on project_id
                        if let Some(patch_op) = patch.0.first() {
                            // Check if this is a direct task patch (new format)
                            if patch_op.path().as_str().starts_with("/tasks/") {
                                match patch_op {
                                    json_patch::PatchOperation::Add(op) => {
                                        // Parse task data directly from value
                                        if let Ok(task) =
                                            serde_json::from_value::<TaskWithAttemptStatus>(
                                                op.value.clone(),
                                            )
                                            && task.project_id == project_id
                                        {
                                            return Some(Ok(LogMsg::JsonPatch(patch)));
                                        }
                                    }
                                    json_patch::PatchOperation::Replace(op) => {
                                        // Parse task data directly from value
                                        if let Ok(task) =
                                            serde_json::from_value::<TaskWithAttemptStatus>(
                                                op.value.clone(),
                                            )
                                            && task.project_id == project_id
                                        {
                                            return Some(Ok(LogMsg::JsonPatch(patch)));
                                        }
                                    }
                                    json_patch::PatchOperation::Remove(_) => {
                                        // For remove operations, we need to check project membership differently
                                        // We could cache this information or let it pass through for now
                                        // Since we don't have the task data, we'll allow all removals
                                        // and let the client handle filtering
                                        return Some(Ok(LogMsg::JsonPatch(patch)));
                                    }
                                    _ => {}
                                }
                            } else if let Ok(event_patch_value) = serde_json::to_value(patch_op)
                                && let Ok(event_patch) =
                                    serde_json::from_value::<EventPatch>(event_patch_value)
                            {
                                // Handle old EventPatch format for non-task records
                                match &event_patch.value.record {
                                    RecordTypes::Task(task) => {
                                        if task.project_id == project_id {
                                            return Some(Ok(LogMsg::JsonPatch(patch)));
                                        }
                                    }
                                    RecordTypes::DeletedTask {
                                        project_id: Some(deleted_project_id),
                                        ..
                                    } => {
                                        if *deleted_project_id == project_id {
                                            return Some(Ok(LogMsg::JsonPatch(patch)));
                                        }
                                    }
                                    RecordTypes::Workspace(workspace) => {
                                        // Check if this workspace belongs to a task in our project
                                        if let Ok(Some(task)) =
                                            Task::find_by_id(&db_pool, workspace.task_id).await
                                            && task.project_id == project_id
                                        {
                                            return Some(Ok(LogMsg::JsonPatch(patch)));
                                        }
                                    }
                                    RecordTypes::DeletedWorkspace {
                                        task_id: Some(deleted_task_id),
                                        ..
                                    } => {
                                        // Check if deleted workspace belonged to a task in our project
                                        if let Ok(Some(task)) =
                                            Task::find_by_id(&db_pool, *deleted_task_id).await
                                            && task.project_id == project_id
                                        {
                                            return Some(Ok(LogMsg::JsonPatch(patch)));
                                        }
                                    }
                                    _ => {}
                                }
                            }
                        }
                        None
                    }
                    Ok(other) => Some(Ok(other)), // Pass through non-patch messages
                    Err(BroadcastStreamRecvError::Lagged(skipped)) => {
                        resync("tasks", skipped, tasks_snapshot(&db_pool, project_id).await)
                    }
                }
            }
        });

        // Start with initial snapshot, Ready signal, then live updates
        let initial_stream = futures::stream::iter(vec![Ok(initial_msg), Ok(LogMsg::Ready)]);
        let combined_stream = initial_stream.chain(filtered_stream).boxed();

        Ok(combined_stream)
    }

    /// Stream raw project messages with initial snapshot
    pub async fn stream_projects_raw(
        &self,
    ) -> Result<futures::stream::BoxStream<'static, Result<LogMsg, std::io::Error>>, EventError>
    {
        // Subscribe before reading the snapshot: a change committed in between
        // would otherwise be in neither, and the client would keep the stale
        // state until it reconnects. Seeing a change twice is harmless.
        let receiver = self.msg_store.get_receiver();
        fn build_projects_snapshot(projects: Vec<Project>) -> LogMsg {
            LogMsg::JsonPatch(project_patch::replace_all(&projects))
        }

        // Get initial snapshot of projects
        let projects = Project::find_all(&self.db.pool).await?;
        let initial_msg = build_projects_snapshot(projects);

        let db_pool = self.db.pool.clone();

        // Get filtered event stream (projects only)
        let filtered_stream = BroadcastStream::new(receiver).filter_map(move |msg_result| {
            let db_pool = db_pool.clone();
            async move {
                match msg_result {
                    Ok(LogMsg::JsonPatch(patch)) => {
                        if let Some(patch_op) = patch.0.first()
                            && patch_op.path().as_str().starts_with("/projects")
                        {
                            return Some(Ok(LogMsg::JsonPatch(patch)));
                        }
                        None
                    }
                    Ok(other) => Some(Ok(other)), // Pass through non-patch messages
                    Err(BroadcastStreamRecvError::Lagged(skipped)) => resync(
                        "projects",
                        skipped,
                        Project::find_all(&db_pool)
                            .await
                            .map(build_projects_snapshot),
                    ),
                }
            }
        });

        // Start with initial snapshot, Ready signal, then live updates
        let initial_stream = futures::stream::iter(vec![Ok(initial_msg), Ok(LogMsg::Ready)]);
        let combined_stream = initial_stream.chain(filtered_stream).boxed();

        Ok(combined_stream)
    }

    /// Stream execution processes for a specific session with initial snapshot (raw LogMsg format for WebSocket)
    pub async fn stream_execution_processes_for_session_raw(
        &self,
        session_id: Uuid,
        show_soft_deleted: bool,
    ) -> Result<futures::stream::BoxStream<'static, Result<LogMsg, std::io::Error>>, EventError>
    {
        // Subscribe before reading the snapshot: a change committed in between
        // would otherwise be in neither, and the client would keep the stale
        // state until it reconnects. Seeing a change twice is harmless.
        let receiver = self.msg_store.get_receiver();
        let initial_msg =
            execution_processes_snapshot(&self.db.pool, session_id, show_soft_deleted).await?;

        let db_pool = self.db.pool.clone();
        // Get filtered event stream
        let filtered_stream = BroadcastStream::new(receiver).filter_map(move |msg_result| {
            let db_pool = db_pool.clone();
            async move {
                match msg_result {
                    Ok(LogMsg::JsonPatch(patch)) => {
                        // Filter events based on session_id
                        if let Some(patch_op) = patch.0.first() {
                            // Check if this is a modern execution process patch
                            if patch_op
                                .path()
                                .as_str()
                                .starts_with("/execution_processes/")
                            {
                                match patch_op {
                                    json_patch::PatchOperation::Add(op) => {
                                        // Parse execution process data directly from value
                                        if let Ok(process) =
                                            serde_json::from_value::<ExecutionProcess>(
                                                op.value.clone(),
                                            )
                                            && process.session_id == session_id
                                        {
                                            if !show_soft_deleted && process.dropped {
                                                let remove_patch =
                                                    execution_process_patch::remove(process.id);
                                                return Some(Ok(LogMsg::JsonPatch(remove_patch)));
                                            }
                                            return Some(Ok(LogMsg::JsonPatch(patch)));
                                        }
                                    }
                                    json_patch::PatchOperation::Replace(op) => {
                                        // Parse execution process data directly from value
                                        if let Ok(process) =
                                            serde_json::from_value::<ExecutionProcess>(
                                                op.value.clone(),
                                            )
                                            && process.session_id == session_id
                                        {
                                            if !show_soft_deleted && process.dropped {
                                                let remove_patch =
                                                    execution_process_patch::remove(process.id);
                                                return Some(Ok(LogMsg::JsonPatch(remove_patch)));
                                            }
                                            return Some(Ok(LogMsg::JsonPatch(patch)));
                                        }
                                    }
                                    json_patch::PatchOperation::Remove(_) => {
                                        // For remove operations, we can't verify session_id
                                        // so we allow all removals and let the client handle filtering
                                        return Some(Ok(LogMsg::JsonPatch(patch)));
                                    }
                                    _ => {}
                                }
                            }
                            // Fallback to legacy EventPatch format for backward compatibility
                            else if let Ok(event_patch_value) = serde_json::to_value(patch_op)
                                && let Ok(event_patch) =
                                    serde_json::from_value::<EventPatch>(event_patch_value)
                            {
                                match &event_patch.value.record {
                                    RecordTypes::ExecutionProcess(process) => {
                                        if process.session_id == session_id {
                                            if !show_soft_deleted && process.dropped {
                                                let remove_patch =
                                                    execution_process_patch::remove(process.id);
                                                return Some(Ok(LogMsg::JsonPatch(remove_patch)));
                                            }
                                            return Some(Ok(LogMsg::JsonPatch(patch)));
                                        }
                                    }
                                    RecordTypes::DeletedExecutionProcess {
                                        session_id: Some(deleted_session_id),
                                        ..
                                    } if *deleted_session_id == session_id => {
                                        return Some(Ok(LogMsg::JsonPatch(patch)));
                                    }
                                    _ => {}
                                }
                            }
                        }
                        None
                    }
                    Ok(other) => Some(Ok(other)), // Pass through non-patch messages
                    Err(BroadcastStreamRecvError::Lagged(skipped)) => resync(
                        "execution_processes",
                        skipped,
                        execution_processes_snapshot(&db_pool, session_id, show_soft_deleted).await,
                    ),
                }
            }
        });

        // Start with initial snapshot, Ready signal, then live updates
        let initial_stream = futures::stream::iter(vec![Ok(initial_msg), Ok(LogMsg::Ready)]);
        let combined_stream = initial_stream.chain(filtered_stream).boxed();

        Ok(combined_stream)
    }

    /// Stream a single scratch item with initial snapshot (raw LogMsg format for WebSocket)
    pub async fn stream_scratch_raw(
        &self,
        scratch_id: Uuid,
        scratch_type: &db::models::scratch::ScratchType,
    ) -> Result<futures::stream::BoxStream<'static, Result<LogMsg, std::io::Error>>, EventError>
    {
        // Subscribe before reading the snapshot: a change committed in between
        // would otherwise be in neither, and the client would keep the stale
        // state until it reconnects. Seeing a change twice is harmless.
        let receiver = self.msg_store.get_receiver();
        let initial_msg = scratch_snapshot(&self.db.pool, scratch_id, scratch_type).await;

        let type_str = scratch_type.to_string();

        // Filter to only this scratch's events by matching id and payload.type in the patch value
        let db_pool = self.db.pool.clone();
        let scratch_type = *scratch_type;
        let filtered_stream = BroadcastStream::new(receiver).filter_map(move |msg_result| {
            let id_str = scratch_id.to_string();
            let type_str = type_str.clone();
            let db_pool = db_pool.clone();
            async move {
                match msg_result {
                    Ok(LogMsg::JsonPatch(patch)) => {
                        if let Some(op) = patch.0.first()
                            && op.path() == "/scratch"
                        {
                            // Extract id and payload.type from the patch value
                            let value = match op {
                                json_patch::PatchOperation::Add(a) => Some(&a.value),
                                json_patch::PatchOperation::Replace(r) => Some(&r.value),
                                json_patch::PatchOperation::Remove(_) => None,
                                _ => None,
                            };

                            let matches = value.is_some_and(|v| {
                                let id_matches =
                                    v.get("id").and_then(|v| v.as_str()) == Some(&id_str);
                                let type_matches = v
                                    .get("payload")
                                    .and_then(|p| p.get("type"))
                                    .and_then(|t| t.as_str())
                                    == Some(&type_str);
                                id_matches && type_matches
                            });

                            if matches {
                                return Some(Ok(LogMsg::JsonPatch(patch)));
                            }
                        }
                        None
                    }
                    Ok(other) => Some(Ok(other)),
                    Err(BroadcastStreamRecvError::Lagged(skipped)) => resync(
                        "scratch",
                        skipped,
                        Ok(scratch_snapshot(&db_pool, scratch_id, &scratch_type).await),
                    ),
                }
            }
        });

        let initial_stream = futures::stream::iter(vec![Ok(initial_msg), Ok(LogMsg::Ready)]);
        let combined_stream = initial_stream.chain(filtered_stream).boxed();
        Ok(combined_stream)
    }

    pub async fn stream_workspaces_raw(
        &self,
        archived: Option<bool>,
        limit: Option<i64>,
    ) -> Result<futures::stream::BoxStream<'static, Result<LogMsg, std::io::Error>>, EventError>
    {
        // Subscribe before reading the snapshot: a change committed in between
        // would otherwise be in neither, and the client would keep the stale
        // state until it reconnects. Seeing a change twice is harmless.
        let receiver = self.msg_store.get_receiver();
        let initial_msg = workspaces_snapshot(&self.db.pool, archived, limit).await?;

        let db_pool = self.db.pool.clone();
        let filtered_stream = BroadcastStream::new(receiver).filter_map(move |msg_result| {
            let db_pool = db_pool.clone();
            async move {
                match msg_result {
                    Ok(LogMsg::JsonPatch(patch)) => {
                        if let Some(op) = patch.0.first()
                            && op.path().as_str().starts_with("/workspaces")
                        {
                            // If archived filter is set, handle state transitions
                            if let Some(archived_filter) = archived {
                                // Extract workspace data from Add/Replace operations
                                let value = match op {
                                    json_patch::PatchOperation::Add(a) => Some(&a.value),
                                    json_patch::PatchOperation::Replace(r) => Some(&r.value),
                                    json_patch::PatchOperation::Remove(_) => {
                                        // Allow remove operations through - client will handle
                                        return Some(Ok(LogMsg::JsonPatch(patch)));
                                    }
                                    _ => None,
                                };

                                if let Some(v) = value
                                    && let Some(ws_archived) =
                                        v.get("archived").and_then(|a| a.as_bool())
                                {
                                    if ws_archived == archived_filter {
                                        // Workspace matches this filter
                                        // Convert Replace to Add since workspace may be new to this filtered stream
                                        if let json_patch::PatchOperation::Replace(r) = op {
                                            let add_patch = json_patch::Patch(vec![
                                                json_patch::PatchOperation::Add(
                                                    json_patch::AddOperation {
                                                        path: r.path.clone(),
                                                        value: r.value.clone(),
                                                    },
                                                ),
                                            ]);
                                            return Some(Ok(LogMsg::JsonPatch(add_patch)));
                                        }
                                        return Some(Ok(LogMsg::JsonPatch(patch)));
                                    } else {
                                        // Workspace no longer matches this filter - send remove
                                        let remove_patch = json_patch::Patch(vec![
                                            json_patch::PatchOperation::Remove(
                                                json_patch::RemoveOperation {
                                                    path: op
                                                        .path()
                                                        .to_string()
                                                        .try_into()
                                                        .expect("Workspace path should be valid"),
                                                },
                                            ),
                                        ]);
                                        return Some(Ok(LogMsg::JsonPatch(remove_patch)));
                                    }
                                }
                            }
                            return Some(Ok(LogMsg::JsonPatch(patch)));
                        }
                        None
                    }
                    Ok(other) => Some(Ok(other)),
                    Err(BroadcastStreamRecvError::Lagged(skipped)) => resync(
                        "workspaces",
                        skipped,
                        workspaces_snapshot(&db_pool, archived, limit).await,
                    ),
                }
            }
        });

        let initial_stream = futures::stream::iter(vec![Ok(initial_msg), Ok(LogMsg::Ready)]);
        Ok(initial_stream.chain(filtered_stream).boxed())
    }
}

#[cfg(test)]
mod tests {
    use std::{sync::Arc, time::Duration};

    use db::{
        DBService,
        models::{
            execution_process::{
                CreateExecutionProcess, ExecutionProcessRunReason, ExecutionProcessStatus,
            },
            project::CreateProject,
            scratch::{CreateScratch, ScratchPayload, ScratchType, WorkspaceNotesData},
            session::{CreateSession, Session},
            task::CreateTask,
            workspace::{CreateWorkspace, WorkspaceWithStatus},
        },
        test_support::migrated_pool,
    };
    use executors::actions::{
        ExecutorAction, ExecutorActionType,
        script::{ScriptContext, ScriptRequest, ScriptRequestLanguage},
    };
    use futures::stream::BoxStream;
    use json_patch::Patch;
    use serde_json::Value;
    use sqlx::SqlitePool;
    use tokio::sync::RwLock;
    use utils::msg_store::MsgStore;

    use super::*;
    use crate::services::events::patches::{scratch_patch, task_patch, workspace_patch};

    type Stream = BoxStream<'static, Result<LogMsg, std::io::Error>>;

    fn service(pool: SqlitePool) -> EventService {
        EventService::new(
            DBService { pool },
            Arc::new(MsgStore::new()),
            Arc::new(RwLock::new(0)),
        )
    }

    async fn next(stream: &mut Stream) -> LogMsg {
        tokio::time::timeout(Duration::from_secs(5), stream.next())
            .await
            .expect("stream produced nothing within 5s")
            .expect("stream ended")
            .expect("stream yielded an error")
    }

    /// Pushes `msgs` followed by a sentinel, and returns everything the stream
    /// lets through up to the sentinel. Order is preserved by the broadcast
    /// channel, so anything missing here was filtered out.
    async fn forwarded(svc: &EventService, stream: &mut Stream, msgs: Vec<LogMsg>) -> Vec<LogMsg> {
        for msg in msgs {
            svc.msg_store().push(msg);
        }
        svc.msg_store().push(LogMsg::Stdout("sentinel".to_string()));
        let mut out = vec![];
        loop {
            match next(stream).await {
                LogMsg::Stdout(s) if s == "sentinel" => return out,
                msg => out.push(msg),
            }
        }
    }

    fn patch_json(msg: &LogMsg) -> Value {
        match msg {
            LogMsg::JsonPatch(p) => serde_json::to_value(p).unwrap(),
            other => panic!("expected a JSON patch, got {other:?}"),
        }
    }

    fn patches_json(msgs: &[LogMsg]) -> Vec<Value> {
        msgs.iter().map(patch_json).collect()
    }

    fn patch(json: Value) -> LogMsg {
        LogMsg::JsonPatch(serde_json::from_value::<Patch>(json).unwrap())
    }

    /// Reads the snapshot and the Ready marker that every stream opens with,
    /// returning the snapshot's single op.
    async fn snapshot(stream: &mut Stream) -> Value {
        let snap = patch_json(&next(stream).await);
        assert!(matches!(next(stream).await, LogMsg::Ready));
        let ops = snap.as_array().unwrap();
        assert_eq!(ops.len(), 1, "{snap}");
        assert_eq!(ops[0]["op"], "replace", "{snap}");
        ops[0].clone()
    }

    fn keys(value: &Value) -> Vec<String> {
        let mut keys: Vec<String> = value.as_object().unwrap().keys().cloned().collect();
        keys.sort();
        keys
    }

    fn sorted(mut ids: Vec<String>) -> Vec<String> {
        ids.sort();
        ids
    }

    // --- seeding ---------------------------------------------------------

    async fn project(pool: &SqlitePool) -> Uuid {
        let id = Uuid::new_v4();
        Project::create(
            pool,
            &CreateProject {
                name: format!("p-{id}"),
                repositories: vec![],
            },
            id,
        )
        .await
        .unwrap();
        id
    }

    async fn task(pool: &SqlitePool, project_id: Uuid) -> Uuid {
        let id = Uuid::new_v4();
        Task::create(
            pool,
            &CreateTask::from_title_description(project_id, "t".to_string(), None),
            id,
        )
        .await
        .unwrap();
        id
    }

    async fn workspace(pool: &SqlitePool, task_id: Uuid) -> Uuid {
        let id = Uuid::new_v4();
        Workspace::create(
            pool,
            &CreateWorkspace {
                branch: "lr/x".to_string(),
                agent_working_dir: None,
            },
            id,
            task_id,
        )
        .await
        .unwrap();
        id
    }

    async fn session(pool: &SqlitePool, workspace_id: Uuid) -> Uuid {
        let id = Uuid::new_v4();
        Session::create(pool, &CreateSession { executor: None }, id, workspace_id)
            .await
            .unwrap();
        id
    }

    /// A session in a fresh project/task/workspace.
    async fn fresh_session(pool: &SqlitePool) -> Uuid {
        let p = project(pool).await;
        let t = task(pool, p).await;
        let w = workspace(pool, t).await;
        session(pool, w).await
    }

    async fn process(pool: &SqlitePool, session_id: Uuid) -> ExecutionProcess {
        ExecutionProcess::create(
            pool,
            &CreateExecutionProcess {
                session_id,
                executor_action: ExecutorAction::new(
                    ExecutorActionType::ScriptRequest(ScriptRequest {
                        script: "true".to_string(),
                        language: ScriptRequestLanguage::Bash,
                        context: ScriptContext::SetupScript,
                        working_dir: None,
                    }),
                    None,
                ),
                run_reason: ExecutionProcessRunReason::SetupScript,
            },
            Uuid::new_v4(),
            &[],
        )
        .await
        .unwrap()
    }

    async fn task_with_status(
        pool: &SqlitePool,
        project_id: Uuid,
        id: Uuid,
    ) -> TaskWithAttemptStatus {
        Task::find_by_project_id_with_attempt_status(pool, project_id)
            .await
            .unwrap()
            .into_iter()
            .find(|t| t.id == id)
            .unwrap()
    }

    async fn workspace_with_status(pool: &SqlitePool, id: Uuid) -> WorkspaceWithStatus {
        Workspace::find_by_id_with_status(pool, id)
            .await
            .unwrap()
            .unwrap()
    }

    // --- tasks -------------------------------------------------------------

    #[tokio::test]
    async fn tasks_stream_opens_with_this_projects_tasks_then_ready() {
        let pool = migrated_pool().await;
        let mine = project(&pool).await;
        let theirs = project(&pool).await;
        let t1 = task(&pool, mine).await;
        let t2 = task(&pool, mine).await;
        task(&pool, theirs).await;

        let svc = service(pool);
        let mut stream = svc.stream_tasks_raw(mine).await.unwrap();
        let snap = snapshot(&mut stream).await;
        assert_eq!(snap["path"], "/tasks");
        assert_eq!(
            keys(&snap["value"]),
            sorted(vec![t1.to_string(), t2.to_string()])
        );
        assert_eq!(
            snap["value"][t1.to_string()]["project_id"],
            mine.to_string()
        );
    }

    #[tokio::test]
    async fn tasks_stream_forwards_only_this_projects_task_patches() {
        let pool = migrated_pool().await;
        let mine = project(&pool).await;
        let theirs = project(&pool).await;
        let my_task = task_with_status(&pool, mine, task(&pool, mine).await).await;
        let their_task = task_with_status(&pool, theirs, task(&pool, theirs).await).await;

        let svc = service(pool);
        let mut stream = svc.stream_tasks_raw(mine).await.unwrap();
        snapshot(&mut stream).await;

        let got = forwarded(
            &svc,
            &mut stream,
            vec![
                LogMsg::JsonPatch(task_patch::add(&their_task)),
                LogMsg::JsonPatch(task_patch::add(&my_task)),
                LogMsg::JsonPatch(task_patch::replace(&their_task)),
                LogMsg::JsonPatch(task_patch::replace(&my_task)),
                // Removals carry no project, so they all go through.
                LogMsg::JsonPatch(task_patch::remove(their_task.id)),
                // Other collections are not this stream's business.
                LogMsg::JsonPatch(execution_process_patch::remove(Uuid::new_v4())),
                // Non-patch messages pass through untouched.
                LogMsg::Finished,
            ],
        )
        .await;

        assert_eq!(got.len(), 4, "{got:?}");
        assert_eq!(
            patch_json(&got[0]),
            serde_json::to_value(task_patch::add(&my_task)).unwrap()
        );
        assert_eq!(
            patch_json(&got[1]),
            serde_json::to_value(task_patch::replace(&my_task)).unwrap()
        );
        assert_eq!(
            patch_json(&got[2]),
            serde_json::to_value(task_patch::remove(their_task.id)).unwrap()
        );
        assert!(matches!(got[3], LogMsg::Finished));
    }

    #[tokio::test]
    async fn tasks_stream_routes_legacy_entries_by_project() {
        let pool = migrated_pool().await;
        let mine = project(&pool).await;
        let theirs = project(&pool).await;
        let my_task = task(&pool, mine).await;
        let their_task = task(&pool, theirs).await;
        let my_ws = Workspace::find_by_id(&pool, workspace(&pool, my_task).await)
            .await
            .unwrap()
            .unwrap();
        let their_ws = Workspace::find_by_id(&pool, workspace(&pool, their_task).await)
            .await
            .unwrap()
            .unwrap();

        let legacy = |record: Value| {
            patch(json!([{
                "op": "add",
                "path": "/entries/1",
                "value": { "db_op": "update", "record": record }
            }]))
        };
        let deleted_task = |project_id: Uuid| {
            legacy(json!({
                "type": "DELETED_TASK",
                "data": { "rowid": 1, "project_id": project_id, "task_id": Uuid::new_v4() }
            }))
        };
        let ws_record = |ws: &Workspace| legacy(json!({ "type": "WORKSPACE", "data": ws }));
        let deleted_ws = |task_id: Uuid| {
            legacy(json!({
                "type": "DELETED_WORKSPACE",
                "data": { "rowid": 1, "task_id": task_id }
            }))
        };

        let svc = service(pool);
        let mut stream = svc.stream_tasks_raw(mine).await.unwrap();
        snapshot(&mut stream).await;
        let got = forwarded(
            &svc,
            &mut stream,
            vec![
                deleted_task(theirs),
                deleted_task(mine),
                ws_record(&their_ws),
                ws_record(&my_ws),
                deleted_ws(their_task),
                deleted_ws(my_task),
            ],
        )
        .await;

        let records: Vec<Value> = patches_json(&got)
            .into_iter()
            .map(|p| p[0]["value"]["record"].clone())
            .collect();
        assert_eq!(records.len(), 3, "{records:?}");
        assert_eq!(records[0]["data"]["project_id"], mine.to_string());
        assert_eq!(records[1]["data"]["id"], my_ws.id.to_string());
        assert_eq!(records[2]["data"]["task_id"], my_task.to_string());
    }

    /// The stream must subscribe before it reads the snapshot: a change that
    /// lands while the snapshot query is waiting would otherwise be in
    /// neither. Hold the pool's only connection so the snapshot query blocks,
    /// push a change meanwhile, then let the query run.
    #[tokio::test]
    async fn tasks_stream_does_not_lose_a_change_made_while_the_snapshot_is_read() {
        let pool = migrated_pool().await;
        let mine = project(&pool).await;
        let late = task_with_status(&pool, mine, task(&pool, mine).await).await;

        let svc = service(pool.clone());
        let conn = pool.acquire().await.unwrap();
        let opening = tokio::spawn({
            let svc = svc.clone();
            async move { svc.stream_tasks_raw(mine).await.unwrap() }
        });
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(!opening.is_finished(), "snapshot query should be blocked");

        svc.msg_store().push_patch(task_patch::replace(&late));
        drop(conn);

        let mut stream = opening.await.unwrap();
        snapshot(&mut stream).await;
        let got = forwarded(&svc, &mut stream, vec![]).await;
        assert_eq!(
            patches_json(&got),
            vec![serde_json::to_value(task_patch::replace(&late)).unwrap()]
        );
    }

    /// The one message a stream sends after its receiver lagged: a fresh
    /// snapshot replacing the whole collection at `path`.
    fn single_resync(got: &[LogMsg], path: &str) -> Value {
        assert_eq!(got.len(), 1, "expected exactly one resync: {got:?}");
        let resync = patch_json(&got[0]);
        assert_eq!(resync[0]["op"], "replace");
        assert_eq!(resync[0]["path"], path);
        resync[0]["value"].clone()
    }

    /// A client that falls more than the channel capacity behind would
    /// otherwise keep stale tasks until it reconnects.
    #[tokio::test]
    async fn tasks_stream_resyncs_after_lagging() {
        let pool = migrated_pool().await;
        let mine = project(&pool).await;
        let before = task(&pool, mine).await;
        let svc = service(pool.clone());
        let mut stream = svc.stream_tasks_raw(mine).await.unwrap();
        snapshot(&mut stream).await;

        // Created after the snapshot; its event is among those lost to lag.
        let added = task(&pool, mine).await;
        task(&pool, project(&pool).await).await; // another project's
        overflow_channel(&svc);

        let got = forwarded(&svc, &mut stream, vec![]).await;
        assert_eq!(
            keys(&single_resync(&got, "/tasks")),
            sorted(vec![before.to_string(), added.to_string()])
        );
    }

    #[tokio::test]
    async fn execution_process_stream_resyncs_after_lagging() {
        let pool = migrated_pool().await;
        let session = fresh_session(&pool).await;
        let svc = service(pool.clone());
        let mut stream = svc
            .stream_execution_processes_for_session_raw(session, false)
            .await
            .unwrap();
        snapshot(&mut stream).await;

        let added = process(&pool, session).await;
        overflow_channel(&svc);

        let got = forwarded(&svc, &mut stream, vec![]).await;
        assert_eq!(
            keys(&single_resync(&got, "/execution_processes")),
            vec![added.id.to_string()]
        );
    }

    #[tokio::test]
    async fn workspaces_stream_resyncs_after_lagging() {
        let pool = migrated_pool().await;
        let t = task(&pool, project(&pool).await).await;
        let svc = service(pool.clone());
        let mut stream = svc.stream_workspaces_raw(None, None).await.unwrap();
        snapshot(&mut stream).await;

        let added = workspace(&pool, t).await;
        overflow_channel(&svc);

        let got = forwarded(&svc, &mut stream, vec![]).await;
        assert_eq!(
            keys(&single_resync(&got, "/workspaces")),
            vec![added.to_string()]
        );
    }

    #[tokio::test]
    async fn scratch_stream_resyncs_after_lagging() {
        let pool = migrated_pool().await;
        let id = Uuid::new_v4();
        let svc = service(pool.clone());
        let mut stream = svc
            .stream_scratch_raw(id, &ScratchType::DraftTask)
            .await
            .unwrap();
        assert_eq!(snapshot(&mut stream).await["value"], Value::Null);

        Scratch::create(
            &pool,
            id,
            &CreateScratch {
                payload: ScratchPayload::DraftTask("written while lagging".to_string()),
            },
        )
        .await
        .unwrap();
        overflow_channel(&svc);

        let got = forwarded(&svc, &mut stream, vec![]).await;
        let value = single_resync(&got, "/scratch");
        assert_eq!(value["payload"]["data"], "written while lagging");
    }

    /// Pushes more messages than the broadcast channel holds (MsgStore asks
    /// for 10_000; tokio rounds that up to 16_384), all of which every stream
    /// filters out, so an unread receiver lags.
    fn overflow_channel(svc: &EventService) {
        let noise = Patch(vec![json_patch::PatchOperation::Remove(
            json_patch::RemoveOperation {
                path: "/unrelated/x".try_into().unwrap(),
            },
        )]);
        for _ in 0..20_000 {
            svc.msg_store().push_patch(noise.clone());
        }
    }

    // --- projects ----------------------------------------------------------

    #[tokio::test]
    async fn projects_stream_snapshots_all_projects_and_forwards_only_project_patches() {
        let pool = migrated_pool().await;
        let a = project(&pool).await;
        let b = project(&pool).await;
        let svc = service(pool.clone());

        let mut stream = svc.stream_projects_raw().await.unwrap();
        let snap = snapshot(&mut stream).await;
        assert_eq!(snap["path"], "/projects");
        assert_eq!(
            keys(&snap["value"]),
            sorted(vec![a.to_string(), b.to_string()])
        );

        let got = forwarded(
            &svc,
            &mut stream,
            vec![
                LogMsg::JsonPatch(project_patch::remove(a)),
                LogMsg::JsonPatch(task_patch::remove(Uuid::new_v4())),
                LogMsg::JsonPatch(project_patch::replace_all(&[])),
            ],
        )
        .await;
        let got = patches_json(&got);
        assert_eq!(got.len(), 2, "{got:?}");
        assert_eq!(got[0][0]["path"], format!("/projects/{a}"));
        assert_eq!(got[1][0]["path"], "/projects");
    }

    #[tokio::test]
    async fn projects_stream_resyncs_from_the_database_after_lagging() {
        let pool = migrated_pool().await;
        let a = project(&pool).await;
        let svc = service(pool.clone());
        let mut stream = svc.stream_projects_raw().await.unwrap();
        snapshot(&mut stream).await;

        // Created after the snapshot; its event is among those lost to lag.
        let b = project(&pool).await;
        svc.msg_store()
            .push_patch(project_patch::remove(Uuid::new_v4()));
        overflow_channel(&svc);

        let got = forwarded(&svc, &mut stream, vec![]).await;
        assert_eq!(
            keys(&single_resync(&got, "/projects")),
            sorted(vec![a.to_string(), b.to_string()])
        );
    }

    // --- execution processes --------------------------------------------

    #[tokio::test]
    async fn execution_process_snapshot_hides_dropped_unless_asked() {
        let pool = migrated_pool().await;
        let s = fresh_session(&pool).await;
        let kept = process(&pool, s).await;
        let dropped = process(&pool, s).await;
        sqlx::query("UPDATE execution_processes SET dropped = TRUE WHERE id = ?")
            .bind(dropped.id)
            .execute(&pool)
            .await
            .unwrap();
        process(&pool, fresh_session(&pool).await).await; // other session

        let svc = service(pool);
        let mut visible = svc
            .stream_execution_processes_for_session_raw(s, false)
            .await
            .unwrap();
        let snap = snapshot(&mut visible).await;
        assert_eq!(snap["path"], "/execution_processes");
        assert_eq!(keys(&snap["value"]), vec![kept.id.to_string()]);

        let mut all = svc
            .stream_execution_processes_for_session_raw(s, true)
            .await
            .unwrap();
        let snap = snapshot(&mut all).await;
        assert_eq!(
            keys(&snap["value"]),
            sorted(vec![kept.id.to_string(), dropped.id.to_string()])
        );
    }

    #[tokio::test]
    async fn execution_process_stream_filters_by_session_and_turns_drops_into_removes() {
        let pool = migrated_pool().await;
        let s = fresh_session(&pool).await;
        let other = fresh_session(&pool).await;
        let mine = process(&pool, s).await;
        let theirs = process(&pool, other).await;
        let mut mine_dropped = mine.clone();
        mine_dropped.dropped = true;
        let mut mine_done = mine.clone();
        mine_done.status = ExecutionProcessStatus::Completed;

        let svc = service(pool);
        let msgs = || {
            vec![
                LogMsg::JsonPatch(execution_process_patch::add(&theirs)),
                LogMsg::JsonPatch(execution_process_patch::add(&mine)),
                LogMsg::JsonPatch(execution_process_patch::replace(&mine_done)),
                LogMsg::JsonPatch(execution_process_patch::replace(&mine_dropped)),
                LogMsg::JsonPatch(execution_process_patch::remove(theirs.id)),
                LogMsg::JsonPatch(task_patch::remove(Uuid::new_v4())),
            ]
        };
        let ep = |p| serde_json::to_value(p).unwrap();

        let mut visible = svc
            .stream_execution_processes_for_session_raw(s, false)
            .await
            .unwrap();
        snapshot(&mut visible).await;
        let got = forwarded(&svc, &mut visible, msgs()).await;
        assert_eq!(
            patches_json(&got),
            vec![
                ep(execution_process_patch::add(&mine)),
                ep(execution_process_patch::replace(&mine_done)),
                // Dropped while the client hides dropped processes: remove it.
                ep(execution_process_patch::remove(mine.id)),
                ep(execution_process_patch::remove(theirs.id)),
            ]
        );

        let mut all = svc
            .stream_execution_processes_for_session_raw(s, true)
            .await
            .unwrap();
        snapshot(&mut all).await;
        let got = forwarded(&svc, &mut all, msgs()).await;
        assert_eq!(
            patches_json(&got),
            vec![
                ep(execution_process_patch::add(&mine)),
                ep(execution_process_patch::replace(&mine_done)),
                ep(execution_process_patch::replace(&mine_dropped)),
                ep(execution_process_patch::remove(theirs.id)),
            ]
        );
    }

    #[tokio::test]
    async fn execution_process_stream_routes_legacy_entries_by_session() {
        let pool = migrated_pool().await;
        let s = fresh_session(&pool).await;
        let other = fresh_session(&pool).await;
        let mut mine = process(&pool, s).await;
        let theirs = process(&pool, other).await;

        let legacy = |record: Value| {
            patch(json!([{
                "op": "add",
                "path": "/entries/1",
                "value": { "db_op": "update", "record": record }
            }]))
        };
        let svc = service(pool);
        let mut stream = svc
            .stream_execution_processes_for_session_raw(s, false)
            .await
            .unwrap();
        snapshot(&mut stream).await;

        let deleted = |session_id: Uuid| {
            legacy(json!({
                "type": "DELETED_EXECUTION_PROCESS",
                "data": { "rowid": 1, "session_id": session_id, "process_id": null }
            }))
        };
        let got = forwarded(
            &svc,
            &mut stream,
            vec![
                legacy(json!({ "type": "EXECUTION_PROCESS", "data": theirs })),
                legacy(json!({ "type": "EXECUTION_PROCESS", "data": mine })),
                deleted(other),
                deleted(s),
            ],
        )
        .await;
        let got = patches_json(&got);
        assert_eq!(got.len(), 2, "{got:?}");
        assert_eq!(
            got[0][0]["value"]["record"]["data"]["id"],
            mine.id.to_string()
        );
        assert_eq!(
            got[1][0]["value"]["record"]["data"]["session_id"],
            s.to_string()
        );

        // A dropped legacy record becomes a modern remove.
        mine.dropped = true;
        let got = forwarded(
            &svc,
            &mut stream,
            vec![legacy(json!({ "type": "EXECUTION_PROCESS", "data": mine }))],
        )
        .await;
        assert_eq!(
            patches_json(&got),
            vec![serde_json::to_value(execution_process_patch::remove(mine.id)).unwrap()]
        );
    }

    // --- scratch -----------------------------------------------------------

    #[tokio::test]
    async fn scratch_stream_snapshot_is_the_item_or_null() {
        let pool = migrated_pool().await;
        let id = Uuid::new_v4();
        Scratch::create(
            &pool,
            id,
            &CreateScratch {
                payload: ScratchPayload::DraftTask("hello".to_string()),
            },
        )
        .await
        .unwrap();
        let svc = service(pool);

        let mut stream = svc
            .stream_scratch_raw(id, &ScratchType::DraftTask)
            .await
            .unwrap();
        let snap = snapshot(&mut stream).await;
        assert_eq!(snap["path"], "/scratch");
        assert_eq!(snap["value"]["id"], id.to_string());
        assert_eq!(snap["value"]["payload"]["data"], "hello");

        // Same id, other type: a different scratch, which does not exist.
        let mut missing = svc
            .stream_scratch_raw(id, &ScratchType::WorkspaceNotes)
            .await
            .unwrap();
        assert_eq!(snapshot(&mut missing).await["value"], Value::Null);
    }

    #[tokio::test]
    async fn scratch_stream_forwards_only_matching_id_and_type() {
        let pool = migrated_pool().await;
        let id = Uuid::new_v4();
        let svc = service(pool);
        let mut stream = svc
            .stream_scratch_raw(id, &ScratchType::DraftTask)
            .await
            .unwrap();
        snapshot(&mut stream).await;

        let scratch = |id: Uuid, payload: ScratchPayload| Scratch {
            id,
            payload,
            created_at: chrono::Utc::now(),
            updated_at: chrono::Utc::now(),
        };
        let mine = scratch(id, ScratchPayload::DraftTask("x".to_string()));
        let other_id = scratch(Uuid::new_v4(), ScratchPayload::DraftTask("x".to_string()));
        let other_type = scratch(
            id,
            ScratchPayload::WorkspaceNotes(WorkspaceNotesData {
                content: "n".to_string(),
            }),
        );

        let got = forwarded(
            &svc,
            &mut stream,
            vec![
                LogMsg::JsonPatch(scratch_patch::add(&other_id)),
                LogMsg::JsonPatch(scratch_patch::add(&other_type)),
                LogMsg::JsonPatch(scratch_patch::add(&mine)),
                LogMsg::JsonPatch(scratch_patch::replace(&mine)),
                LogMsg::JsonPatch(scratch_patch::remove(id, "WORKSPACE_NOTES")),
                LogMsg::JsonPatch(scratch_patch::remove(id, "DRAFT_TASK")),
            ],
        )
        .await;
        let ep = |p| serde_json::to_value(p).unwrap();
        assert_eq!(
            patches_json(&got),
            vec![
                ep(scratch_patch::add(&mine)),
                ep(scratch_patch::replace(&mine)),
                ep(scratch_patch::remove(id, "DRAFT_TASK")),
            ]
        );
    }

    // --- workspaces --------------------------------------------------------

    #[tokio::test]
    async fn workspaces_stream_snapshot_respects_archived_filter() {
        let pool = migrated_pool().await;
        let t = task(&pool, project(&pool).await).await;
        let active = workspace(&pool, t).await;
        let archived = workspace(&pool, t).await;
        Workspace::set_archived(&pool, archived, true)
            .await
            .unwrap();
        let svc = service(pool);

        let snap_for = |filter| {
            let svc = svc.clone();
            async move {
                let mut s = svc.stream_workspaces_raw(filter, None).await.unwrap();
                let snap = snapshot(&mut s).await;
                assert_eq!(snap["path"], "/workspaces");
                keys(&snap["value"])
            }
        };
        assert_eq!(snap_for(Some(false)).await, vec![active.to_string()]);
        assert_eq!(snap_for(Some(true)).await, vec![archived.to_string()]);
        assert_eq!(
            snap_for(None).await,
            sorted(vec![active.to_string(), archived.to_string()])
        );
    }

    #[tokio::test]
    async fn workspaces_stream_moves_workspaces_in_and_out_of_an_archived_view() {
        let pool = migrated_pool().await;
        let t = task(&pool, project(&pool).await).await;
        let ws = workspace_with_status(&pool, workspace(&pool, t).await).await;
        let mut ws_archived = ws.clone();
        ws_archived.workspace.archived = true;
        let ep = |p| serde_json::to_value(p).unwrap();
        let msgs = || {
            vec![
                LogMsg::JsonPatch(workspace_patch::add(&ws)),
                LogMsg::JsonPatch(workspace_patch::replace(&ws)),
                LogMsg::JsonPatch(workspace_patch::replace(&ws_archived)),
                LogMsg::JsonPatch(workspace_patch::remove(ws.id)),
                LogMsg::JsonPatch(task_patch::remove(Uuid::new_v4())),
            ]
        };
        let svc = service(pool);

        // Active view: a replace may be the first time it sees the workspace
        // (just unarchived), so it becomes an add; archiving it is a remove.
        let mut active = svc.stream_workspaces_raw(Some(false), None).await.unwrap();
        snapshot(&mut active).await;
        let got = forwarded(&svc, &mut active, msgs()).await;
        assert_eq!(
            patches_json(&got),
            vec![
                ep(workspace_patch::add(&ws)),
                ep(workspace_patch::add(&ws)),
                ep(workspace_patch::remove(ws.id)),
                ep(workspace_patch::remove(ws.id)),
            ]
        );

        // Archived view: the mirror image.
        let mut archived = svc.stream_workspaces_raw(Some(true), None).await.unwrap();
        snapshot(&mut archived).await;
        let got = forwarded(&svc, &mut archived, msgs()).await;
        assert_eq!(
            patches_json(&got),
            vec![
                ep(workspace_patch::remove(ws.id)),
                ep(workspace_patch::remove(ws.id)),
                ep(workspace_patch::add(&ws_archived)),
                ep(workspace_patch::remove(ws.id)),
            ]
        );

        // Unfiltered: every workspace patch as is.
        let mut all = svc.stream_workspaces_raw(None, None).await.unwrap();
        snapshot(&mut all).await;
        let got = forwarded(&svc, &mut all, msgs()).await;
        assert_eq!(
            patches_json(&got),
            vec![
                ep(workspace_patch::add(&ws)),
                ep(workspace_patch::replace(&ws)),
                ep(workspace_patch::replace(&ws_archived)),
                ep(workspace_patch::remove(ws.id)),
            ]
        );
    }

    // --- the real pipeline -------------------------------------------------

    /// Wires the real update hook to the real streams: writes through a pool
    /// with `create_hook` installed must reach the subscribed clients, and
    /// only the ones they concern. Uses a temp file because the hook reads
    /// rows back on a second pool, which must see the same database.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn database_writes_reach_the_streams_through_the_hook() {
        use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};

        let dir = tempfile::tempdir().unwrap();
        let options = SqliteConnectOptions::new()
            .filename(dir.path().join("db.sqlite"))
            .create_if_missing(true);
        let plain = SqlitePoolOptions::new()
            .connect_with(options.clone())
            .await
            .unwrap();
        sqlx::migrate!("../db/migrations")
            .run(&plain)
            .await
            .unwrap();

        let msg_store = Arc::new(MsgStore::new());
        let entry_count = Arc::new(RwLock::new(0));
        let hook = Arc::new(EventService::create_hook(
            msg_store.clone(),
            entry_count.clone(),
            DBService {
                pool: plain.clone(),
            },
        ));
        let hooked = SqlitePoolOptions::new()
            .after_connect(move |conn, _| {
                let hook = hook.clone();
                Box::pin(async move { hook(conn).await })
            })
            .connect_with(options)
            .await
            .unwrap();
        let svc = EventService::new(
            DBService {
                pool: hooked.clone(),
            },
            msg_store,
            entry_count,
        );

        let mine = project(&hooked).await;
        let theirs = project(&hooked).await;
        let mut tasks = svc.stream_tasks_raw(mine).await.unwrap();
        snapshot(&mut tasks).await;

        task(&hooked, theirs).await;
        let my_task = task(&hooked, mine).await;
        let first = patch_json(&next(&mut tasks).await);
        assert_eq!(first[0]["op"], "add", "{first}");
        assert_eq!(first[0]["path"], format!("/tasks/{my_task}"), "{first}");

        // An execution process finishing reaches its session's stream as a
        // replace carrying the committed status.
        let ws = workspace(&hooked, my_task).await;
        let s = session(&hooked, ws).await;
        let mut processes = svc
            .stream_execution_processes_for_session_raw(s, false)
            .await
            .unwrap();
        snapshot(&mut processes).await;
        let p = process(&hooked, s).await;
        let added = patch_json(&next(&mut processes).await);
        assert_eq!(added[0]["op"], "add", "{added}");
        assert_eq!(added[0]["value"]["status"], "running", "{added}");

        ExecutionProcess::update_completion(
            &hooked,
            p.id,
            ExecutionProcessStatus::Completed,
            Some(0),
        )
        .await
        .unwrap();
        let replaced = patch_json(&next(&mut processes).await);
        assert_eq!(replaced[0]["op"], "replace", "{replaced}");
        assert_eq!(
            replaced[0]["path"],
            format!("/execution_processes/{}", p.id)
        );
        assert_eq!(replaced[0]["value"]["status"], "completed", "{replaced}");
    }
}
