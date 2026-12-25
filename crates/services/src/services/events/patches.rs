use db::models::{
    execution_process::ExecutionProcess, project::Project, scratch::Scratch,
    task::TaskWithAttemptStatus, workspace::WorkspaceWithStatus,
};
use json_patch::{AddOperation, Patch, PatchOperation, RemoveOperation, ReplaceOperation};
use uuid::Uuid;

// Shared helper to escape JSON Pointer segments
fn escape_pointer_segment(s: &str) -> String {
    s.replace('~', "~0").replace('/', "~1")
}

/// Helper functions for creating task-specific patches
pub mod task_patch {
    use super::*;

    fn task_path(task_id: Uuid) -> String {
        format!("/tasks/{}", escape_pointer_segment(&task_id.to_string()))
    }

    /// Create patch for adding a new task
    pub fn add(task: &TaskWithAttemptStatus) -> Patch {
        Patch(vec![PatchOperation::Add(AddOperation {
            path: task_path(task.id)
                .try_into()
                .expect("Task path should be valid"),
            value: serde_json::to_value(task).expect("Task serialization should not fail"),
        })])
    }

    /// Create patch for updating an existing task
    pub fn replace(task: &TaskWithAttemptStatus) -> Patch {
        Patch(vec![PatchOperation::Replace(ReplaceOperation {
            path: task_path(task.id)
                .try_into()
                .expect("Task path should be valid"),
            value: serde_json::to_value(task).expect("Task serialization should not fail"),
        })])
    }

    /// Create patch for removing a task
    pub fn remove(task_id: Uuid) -> Patch {
        Patch(vec![PatchOperation::Remove(RemoveOperation {
            path: task_path(task_id)
                .try_into()
                .expect("Task path should be valid"),
        })])
    }
}

/// Helper functions for creating project-specific patches
pub mod project_patch {
    use super::*;

    fn project_path(project_id: Uuid) -> String {
        format!(
            "/projects/{}",
            escape_pointer_segment(&project_id.to_string())
        )
    }

    /// Create patch for adding a new project
    pub fn add(project: &Project) -> Patch {
        Patch(vec![PatchOperation::Add(AddOperation {
            path: project_path(project.id)
                .try_into()
                .expect("Project path should be valid"),
            value: serde_json::to_value(project).expect("Project serialization should not fail"),
        })])
    }

    /// Create patch for updating an existing project
    pub fn replace(project: &Project) -> Patch {
        Patch(vec![PatchOperation::Replace(ReplaceOperation {
            path: project_path(project.id)
                .try_into()
                .expect("Project path should be valid"),
            value: serde_json::to_value(project).expect("Project serialization should not fail"),
        })])
    }

    /// Create patch for removing a project
    pub fn remove(project_id: Uuid) -> Patch {
        Patch(vec![PatchOperation::Remove(RemoveOperation {
            path: project_path(project_id)
                .try_into()
                .expect("Project path should be valid"),
        })])
    }

    /// Create patch replacing the whole project collection in one step
    pub fn replace_all(projects: &[Project]) -> Patch {
        let projects_map: serde_json::Map<String, serde_json::Value> = projects
            .iter()
            .map(|project| {
                (
                    project.id.to_string(),
                    serde_json::to_value(project).expect("Project serialization should not fail"),
                )
            })
            .collect();

        Patch(vec![PatchOperation::Replace(ReplaceOperation {
            path: "/projects"
                .try_into()
                .expect("Projects path should be valid"),
            value: serde_json::Value::Object(projects_map),
        })])
    }
}

/// Helper functions for creating execution process-specific patches
pub mod execution_process_patch {
    use super::*;

    fn execution_process_path(process_id: Uuid) -> String {
        format!(
            "/execution_processes/{}",
            escape_pointer_segment(&process_id.to_string())
        )
    }

    /// Create patch for adding a new execution process
    pub fn add(process: &ExecutionProcess) -> Patch {
        Patch(vec![PatchOperation::Add(AddOperation {
            path: execution_process_path(process.id)
                .try_into()
                .expect("Execution process path should be valid"),
            value: serde_json::to_value(process)
                .expect("Execution process serialization should not fail"),
        })])
    }

    /// Create patch for updating an existing execution process
    pub fn replace(process: &ExecutionProcess) -> Patch {
        Patch(vec![PatchOperation::Replace(ReplaceOperation {
            path: execution_process_path(process.id)
                .try_into()
                .expect("Execution process path should be valid"),
            value: serde_json::to_value(process)
                .expect("Execution process serialization should not fail"),
        })])
    }

    /// Create patch for removing an execution process
    pub fn remove(process_id: Uuid) -> Patch {
        Patch(vec![PatchOperation::Remove(RemoveOperation {
            path: execution_process_path(process_id)
                .try_into()
                .expect("Execution process path should be valid"),
        })])
    }
}

/// Helper functions for creating workspace-specific patches
pub mod workspace_patch {
    use super::*;

    fn workspace_path(workspace_id: Uuid) -> String {
        format!(
            "/workspaces/{}",
            escape_pointer_segment(&workspace_id.to_string())
        )
    }

    pub fn add(workspace: &WorkspaceWithStatus) -> Patch {
        Patch(vec![PatchOperation::Add(AddOperation {
            path: workspace_path(workspace.id)
                .try_into()
                .expect("Workspace path should be valid"),
            value: serde_json::to_value(workspace)
                .expect("Workspace serialization should not fail"),
        })])
    }

    pub fn replace(workspace: &WorkspaceWithStatus) -> Patch {
        Patch(vec![PatchOperation::Replace(ReplaceOperation {
            path: workspace_path(workspace.id)
                .try_into()
                .expect("Workspace path should be valid"),
            value: serde_json::to_value(workspace)
                .expect("Workspace serialization should not fail"),
        })])
    }

    pub fn remove(workspace_id: Uuid) -> Patch {
        Patch(vec![PatchOperation::Remove(RemoveOperation {
            path: workspace_path(workspace_id)
                .try_into()
                .expect("Workspace path should be valid"),
        })])
    }
}

/// Helper functions for creating scratch-specific patches.
/// All patches use path "/scratch" - filtering is done by matching id and payload type in the value.
pub mod scratch_patch {
    use super::*;

    const SCRATCH_PATH: &str = "/scratch";

    /// Create patch for adding a new scratch
    pub fn add(scratch: &Scratch) -> Patch {
        Patch(vec![PatchOperation::Add(AddOperation {
            path: SCRATCH_PATH
                .try_into()
                .expect("Scratch path should be valid"),
            value: serde_json::to_value(scratch).expect("Scratch serialization should not fail"),
        })])
    }

    /// Create patch for updating an existing scratch
    pub fn replace(scratch: &Scratch) -> Patch {
        Patch(vec![PatchOperation::Replace(ReplaceOperation {
            path: SCRATCH_PATH
                .try_into()
                .expect("Scratch path should be valid"),
            value: serde_json::to_value(scratch).expect("Scratch serialization should not fail"),
        })])
    }

    /// Create patch for removing a scratch.
    /// Uses Replace with deleted marker so clients can filter by id and payload type.
    pub fn remove(scratch_id: Uuid, scratch_type_str: &str) -> Patch {
        Patch(vec![PatchOperation::Replace(ReplaceOperation {
            path: SCRATCH_PATH
                .try_into()
                .expect("Scratch path should be valid"),
            value: serde_json::json!({
                "id": scratch_id,
                "payload": { "type": scratch_type_str },
                "deleted": true
            }),
        })])
    }
}

#[cfg(test)]
mod tests {
    use chrono::Utc;

    use super::*;

    fn project(name: &str, sort_order: i64) -> Project {
        Project {
            id: Uuid::new_v4(),
            name: name.to_string(),
            default_agent_working_dir: None,
            agent_prompt: None,
            remote_project_id: None,
            created_at: Utc::now(),
            updated_at: Utc::now(),
            sort_order,
        }
    }

    #[test]
    fn project_replace_all_swaps_the_whole_collection_in_one_operation() {
        let a = project("a", 0);
        let b = project("b", 1);

        let patch = project_patch::replace_all(&[a.clone(), b.clone()]);

        let json = serde_json::to_value(&patch).unwrap();
        assert_eq!(
            json,
            serde_json::json!([{
                "op": "replace",
                "path": "/projects",
                "value": {
                    a.id.to_string(): serde_json::to_value(&a).unwrap(),
                    b.id.to_string(): serde_json::to_value(&b).unwrap(),
                },
            }])
        );
    }

    #[test]
    fn project_replace_all_of_nothing_clears_the_collection() {
        let json = serde_json::to_value(project_patch::replace_all(&[])).unwrap();

        assert_eq!(json[0]["path"], "/projects");
        assert_eq!(json[0]["value"], serde_json::json!({}));
    }

    // --- shared fixtures --------------------------------------------------

    fn task(project_id: Uuid) -> TaskWithAttemptStatus {
        TaskWithAttemptStatus {
            task: db::models::task::Task {
                id: Uuid::new_v4(),
                project_id,
                title: "t".to_string(),
                description: None,
                status: Default::default(),
                parent_workspace_id: None,
                position: 0.0,
                status_summary: None,
                created_at: Utc::now(),
                updated_at: Utc::now(),
            },
            has_in_progress_attempt: false,
            last_attempt_failed: false,
            has_scheduled_follow_up: false,
            executor: String::new(),
            last_activity_at: None,
        }
    }

    fn workspace(archived: bool) -> WorkspaceWithStatus {
        WorkspaceWithStatus {
            workspace: db::models::workspace::Workspace {
                id: Uuid::new_v4(),
                task_id: Uuid::new_v4(),
                container_ref: None,
                branch: "vk/x".to_string(),
                agent_working_dir: None,
                setup_completed_at: None,
                created_at: Utc::now(),
                updated_at: Utc::now(),
                archived,
                pinned: false,
                name: None,
            },
            is_running: false,
            is_errored: false,
        }
    }

    fn process(session_id: Uuid) -> ExecutionProcess {
        use db::models::execution_process::{
            ExecutionProcessRunReason, ExecutionProcessStatus, ExecutorActionField,
        };
        ExecutionProcess {
            id: Uuid::new_v4(),
            session_id,
            run_reason: ExecutionProcessRunReason::CodingAgent,
            executor_action: sqlx::types::Json(ExecutorActionField::Other(serde_json::json!({}))),
            status: ExecutionProcessStatus::Running,
            exit_code: None,
            dropped: false,
            started_at: Utc::now(),
            completed_at: None,
            created_at: Utc::now(),
            updated_at: Utc::now(),
        }
    }

    fn only_op(patch: &Patch) -> serde_json::Value {
        let json = serde_json::to_value(patch).unwrap();
        let ops = json.as_array().expect("patch is an array");
        assert_eq!(ops.len(), 1, "every builder emits exactly one op: {json}");
        ops[0].clone()
    }

    // --- pointer escaping ---------------------------------------------------

    #[test]
    fn escape_pointer_segment_follows_rfc6901_order() {
        assert_eq!(escape_pointer_segment("plain"), "plain");
        assert_eq!(escape_pointer_segment("a/b"), "a~1b");
        assert_eq!(escape_pointer_segment("a~b"), "a~0b");
        // `~` must be escaped before `/`, or "~1" from the slash would be
        // re-escaped to "~01" and decode back as "~1".
        assert_eq!(escape_pointer_segment("~/"), "~0~1");
        assert_eq!(escape_pointer_segment("/~1"), "~1~01");
    }

    #[test]
    fn escaped_segment_round_trips_through_a_json_pointer() {
        let key = "weird/~key";
        let path = format!("/items/{}", escape_pointer_segment(key));
        let mut doc = serde_json::json!({ "items": {} });
        let patch: Patch = serde_json::from_value(serde_json::json!([
            { "op": "add", "path": path, "value": 1 }
        ]))
        .unwrap();
        json_patch::patch(&mut doc, &patch).unwrap();
        assert_eq!(doc["items"][key], 1);
    }

    // --- per-collection builders --------------------------------------------

    #[test]
    fn task_patches_target_the_task_by_id_with_the_full_record() {
        let t = task(Uuid::new_v4());
        let path = format!("/tasks/{}", t.id);
        let value = serde_json::to_value(&t).unwrap();

        assert_eq!(
            only_op(&task_patch::add(&t)),
            serde_json::json!({ "op": "add", "path": path, "value": value })
        );
        assert_eq!(
            only_op(&task_patch::replace(&t)),
            serde_json::json!({ "op": "replace", "path": path, "value": value })
        );
        assert_eq!(
            only_op(&task_patch::remove(t.id)),
            serde_json::json!({ "op": "remove", "path": path })
        );
        // Flattened: the task's own fields sit at the top level of the value.
        assert_eq!(value["project_id"], serde_json::json!(t.project_id));
    }

    #[test]
    fn project_execution_process_and_workspace_patches_use_their_collection() {
        let p = project("p", 0);
        let ep = process(Uuid::new_v4());
        let ws = workspace(false);

        let cases: Vec<(Patch, &str, String)> = vec![
            (project_patch::add(&p), "add", format!("/projects/{}", p.id)),
            (
                project_patch::replace(&p),
                "replace",
                format!("/projects/{}", p.id),
            ),
            (
                project_patch::remove(p.id),
                "remove",
                format!("/projects/{}", p.id),
            ),
            (
                execution_process_patch::add(&ep),
                "add",
                format!("/execution_processes/{}", ep.id),
            ),
            (
                execution_process_patch::replace(&ep),
                "replace",
                format!("/execution_processes/{}", ep.id),
            ),
            (
                execution_process_patch::remove(ep.id),
                "remove",
                format!("/execution_processes/{}", ep.id),
            ),
            (
                workspace_patch::add(&ws),
                "add",
                format!("/workspaces/{}", ws.id),
            ),
            (
                workspace_patch::replace(&ws),
                "replace",
                format!("/workspaces/{}", ws.id),
            ),
            (
                workspace_patch::remove(ws.id),
                "remove",
                format!("/workspaces/{}", ws.id),
            ),
        ];
        for (patch, op, path) in cases {
            let json = only_op(&patch);
            assert_eq!(json["op"], op, "{json}");
            assert_eq!(json["path"], path, "{json}");
            assert_eq!(json.get("value").is_some(), op != "remove", "{json}");
        }

        assert_eq!(
            only_op(&execution_process_patch::add(&ep))["value"],
            serde_json::to_value(&ep).unwrap()
        );
        // The workspace value is flattened, so filters can read `archived`.
        assert_eq!(
            only_op(&workspace_patch::replace(&ws))["value"]["archived"],
            serde_json::json!(false)
        );
    }

    /// Builders are only useful if a client can apply them in sequence to the
    /// snapshot shape the streams send (an object keyed by id).
    #[test]
    fn add_replace_remove_apply_cleanly_to_a_keyed_snapshot() {
        let mut t = task(Uuid::new_v4());
        let mut doc = serde_json::json!({ "tasks": {} });

        json_patch::patch(&mut doc, &task_patch::add(&t)).unwrap();
        assert_eq!(doc["tasks"][t.id.to_string()]["title"], "t");

        t.task.title = "renamed".to_string();
        json_patch::patch(&mut doc, &task_patch::replace(&t)).unwrap();
        assert_eq!(doc["tasks"][t.id.to_string()]["title"], "renamed");

        json_patch::patch(&mut doc, &task_patch::remove(t.id)).unwrap();
        assert_eq!(doc, serde_json::json!({ "tasks": {} }));

        // Replacing or removing something the client never saw is an error
        // the client must tolerate; the builders do not guard against it.
        assert!(json_patch::patch(&mut doc, &task_patch::remove(t.id)).is_err());
    }

    #[test]
    fn project_replace_all_keys_projects_by_id_and_keeps_the_last_duplicate() {
        let a = project("a", 0);
        let mut a_again = a.clone();
        a_again.name = "a-again".to_string();

        let json = only_op(&project_patch::replace_all(&[a.clone(), a_again]));
        let value = json["value"].as_object().unwrap();
        assert_eq!(value.len(), 1);
        assert_eq!(value[&a.id.to_string()]["name"], "a-again");
    }

    // --- scratch -------------------------------------------------------------

    #[test]
    fn scratch_patches_all_target_the_single_scratch_path() {
        use db::models::scratch::{Scratch, ScratchPayload};
        let scratch = Scratch {
            id: Uuid::new_v4(),
            payload: ScratchPayload::DraftTask("draft".to_string()),
            created_at: Utc::now(),
            updated_at: Utc::now(),
        };
        let add = only_op(&scratch_patch::add(&scratch));
        assert_eq!(add["op"], "add");
        assert_eq!(add["path"], "/scratch");
        assert_eq!(add["value"]["id"], scratch.id.to_string());
        assert_eq!(add["value"]["payload"]["type"], "DRAFT_TASK");

        let replace = only_op(&scratch_patch::replace(&scratch));
        assert_eq!(replace["op"], "replace");
        assert_eq!(replace["path"], "/scratch");
    }

    #[test]
    fn scratch_remove_is_a_replace_with_a_deleted_marker_carrying_id_and_type() {
        let id = Uuid::new_v4();
        let json = only_op(&scratch_patch::remove(id, "DRAFT_TASK"));
        assert_eq!(
            json,
            serde_json::json!({
                "op": "replace",
                "path": "/scratch",
                "value": {
                    "id": id.to_string(),
                    "payload": { "type": "DRAFT_TASK" },
                    "deleted": true,
                },
            })
        );
    }
}
