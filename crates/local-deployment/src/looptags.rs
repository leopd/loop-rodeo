//! The looptag runtime (`docs/design/looptags.md`): firing hooks, starting
//! looptag agents, delivering their messages to the main agent, the timer,
//! and the tools that agents and frontmatter share.
//!
//! The rules, briefly:
//! - Turn-end hooks fire only when a main-agent turn ends naturally. The
//!   card's looptags fire in card order, one looptag agent at a time; what
//!   they send is delivered to the main agent as one follow-up once they are
//!   all done, and only then is the card finalized.
//! - Timer hooks fire whether or not the main agent is running. Their
//!   messages wait until the main agent is idle.
//! - LR never decides what a looptag agent does; it records what happened.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

use chrono::Utc;
use db::models::{
    execution_process::{
        ExecutionContext, ExecutionProcess, ExecutionProcessRunReason, ExecutionProcessStatus,
    },
    looptag::{
        LooptagEvent, LooptagEventKind, LooptagMessage, NewLooptagEvent, SessionTurn, TaskLooptag,
    },
    project_repo::ProjectRepo,
    session::Session,
    task::{Task, TaskStatus, normalize_status_summary},
    workspace::Workspace,
    workspace_repo::WorkspaceRepo,
};
use executors::{
    actions::{
        ExecutorAction, ExecutorActionType, coding_agent_initial::CodingAgentInitialRequest,
    },
    profile::{ExecutorConfigs, ExecutorProfileId},
};
use serde::Serialize;
use serde_json::{Value, json};
use services::services::{
    agent_prompt::substitute_variables,
    container::{ContainerError, ContainerService},
    looptags::{
        self, AliasStatus, ContextItem, FiringVars, ModelProblem, PendingMessage,
        catalog::{Catalog, CatalogEntry, CatalogRepo, LooptagSummary, materialize},
        definition::{
            AgentSession, DEFAULT_GATE_TIMEOUT_SECS, Hook, HookSession, ParsedDefinition, Repeat,
            TimerWhen, ToolCall,
        },
    },
};
use ts_rs::TS;
use uuid::Uuid;

use crate::container::LocalContainerService;

/// How often the timer looks for due timer hooks.
const TIMER_TICK: Duration = Duration::from_secs(30);

/// Test knob: how many seconds a timer hook's "minute" lasts. Set, the timer
/// also ticks every second, so API tests can watch a timer fire.
pub const SECONDS_PER_MINUTE_ENV: &str = "LR_LOOPTAG_SECONDS_PER_MINUTE";

fn seconds_per_minute() -> Option<i64> {
    std::env::var(SECONDS_PER_MINUTE_ENV)
        .ok()
        .and_then(|v| v.trim().parse::<i64>().ok())
        .filter(|n| *n > 0)
}
/// Size limits for what goes into prompts and the record.
const GATE_OUTPUT_MAX: usize = 16 * 1024;
const TOOL_RESULT_MAX: usize = 48 * 1024;
const RECORD_PROMPT_MAX: usize = 32 * 1024;

/// In-memory state of the runtime. Lost on restart, which at worst leaves a
/// card in In Progress whose turn-end hooks didn't finish; everything that
/// matters (attachments, messages, the record) is in the database.
#[derive(Default)]
pub struct LooptagRuntime {
    /// Per workspace: the turn-end firing in progress.
    batches: Mutex<HashMap<Uuid, Batch>>,
    /// Main-agent executions stopped by a looptag agent's `stop_agent`: their
    /// end delivers waiting messages instead of finalizing the card.
    stopped_by_looptag: Mutex<HashSet<Uuid>>,
    /// One `settle` at a time per workspace.
    settle_locks: Mutex<HashMap<Uuid, Arc<tokio::sync::Mutex<()>>>>,
    /// Workspaces to settle, handled by the worker `spawn_looptag_timer`
    /// starts. A channel rather than a spawned call because settling can run
    /// tools that ask for another settle.
    settle_tx: Mutex<Option<tokio::sync::mpsc::UnboundedSender<Uuid>>>,
}

/// The turn-end hooks still to fire after a main-agent turn.
struct Batch {
    remaining: VecDeque<Uuid>,
    /// The looptag agent this batch is waiting on.
    running: Option<Uuid>,
    /// The main agent's last execution, to finalize the card with once the
    /// batch is done and nothing was delivered.
    finalize_with: Uuid,
}

/// Who is calling a tool.
#[derive(Debug, Clone)]
pub struct LooptagCaller {
    pub task: Task,
    pub workspace: Option<Workspace>,
    /// The calling session; `None` for the operator or LR itself.
    pub session: Option<Session>,
    /// The looptag on whose behalf the call is made: the caller's looptag
    /// session, or the looptag whose frontmatter runs it.
    pub looptag: Option<String>,
}

impl LooptagCaller {
    fn actor(&self) -> Option<Uuid> {
        self.session.as_ref().map(|s| s.id)
    }
}

/// What happened when a hook came due.
#[derive(Debug, PartialEq, Eq)]
enum FireOutcome {
    /// Didn't fire (gate passed, capped, bad definition).
    Skipped,
    /// Fired without starting an agent.
    Done,
    /// Started a looptag agent in this session.
    Started(Uuid),
    /// Waiting for the operator to map a model alias.
    Paused,
}

/// One attached looptag, as the card shows it.
#[derive(Debug, Clone, Serialize, TS)]
pub struct AttachedLooptag {
    #[serde(flatten)]
    #[ts(flatten)]
    pub attachment: TaskLooptag,
    /// The definition the name resolves to, if it resolves.
    pub definition: Option<LooptagSummary>,
    pub max_firings: Option<u32>,
    pub model_problem: Option<ModelProblem>,
    /// The looptag agent sessions this attachment started, newest first.
    pub session_ids: Vec<Uuid>,
    pub running_session_id: Option<Uuid>,
}

/// Everything the card UI needs about its looptags.
#[derive(Debug, Clone, Serialize, TS)]
pub struct TaskLooptags {
    pub enabled: bool,
    pub attached: Vec<AttachedLooptag>,
    pub available: Vec<LooptagSummary>,
    /// Workspaces of this card other than the newest: looptags don't act in
    /// them.
    pub older_attempts: usize,
}

/// The aliases and anything waiting on one, for settings and the dialog that
/// asks the operator to map an alias.
#[derive(Debug, Clone, Serialize, TS)]
pub struct ModelAliasState {
    pub aliases: Vec<AliasStatus>,
    /// Aliases paused firings are waiting for.
    pub needed: Vec<NeededAlias>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct NeededAlias {
    pub alias: String,
    pub broken: bool,
    pub task_id: Uuid,
    pub task_title: String,
    pub looptag: String,
}

fn ce(e: impl std::fmt::Display) -> ContainerError {
    ContainerError::Other(anyhow::anyhow!("{e}"))
}

impl LocalContainerService {
    pub async fn looptags_enabled(&self) -> bool {
        self.config.read().await.looptags_enabled
    }

    // ---------------------------------------------------------------- lookups

    /// The card's newest attempt: the only one looptags act in.
    async fn newest_workspace(&self, task_id: Uuid) -> Result<Option<Workspace>, ContainerError> {
        Ok(Workspace::fetch_all(&self.db.pool, Some(task_id))
            .await
            .map_err(ce)?
            .into_iter()
            .next())
    }

    /// The definitions visible to a card: the user's, its repos' (at their
    /// base branches, in repo order), and the built-ins.
    pub async fn looptag_catalog(&self, task: &Task) -> Result<Catalog, ContainerError> {
        let pool = &self.db.pool;
        let repos: Vec<CatalogRepo> = match self.newest_workspace(task.id).await? {
            Some(ws) => WorkspaceRepo::find_repos_with_target_branch_for_workspace(pool, ws.id)
                .await?
                .into_iter()
                .map(|r| CatalogRepo {
                    name: r.repo.name,
                    path: r.repo.path,
                    base_branch: r.target_branch,
                })
                .collect(),
            None => ProjectRepo::find_repos_for_project(pool, task.project_id)
                .await?
                .into_iter()
                .map(|r| CatalogRepo {
                    base_branch: r
                        .default_target_branch
                        .clone()
                        .unwrap_or_else(|| "HEAD".to_string()),
                    name: r.name,
                    path: r.path,
                })
                .collect(),
        };
        tokio::task::spawn_blocking(move || Catalog::load(&repos))
            .await
            .map_err(ce)
    }

    /// The main session of a workspace, if it has one.
    async fn main_session(&self, workspace_id: Uuid) -> Result<Option<Session>, ContainerError> {
        Ok(Session::find_latest_by_workspace_id(&self.db.pool, workspace_id).await?)
    }

    /// The profile the card's main agent runs on.
    async fn card_profile(&self, workspace_id: Uuid) -> ExecutorProfileId {
        if let Ok(Some(main)) = self.main_session(workspace_id).await
            && let Ok(Some(p)) =
                ExecutionProcess::latest_executor_profile_for_session(&self.db.pool, main.id).await
        {
            return p;
        }
        self.config.read().await.executor_profile.clone()
    }

    /// Running processes in a workspace: whether the main session is busy
    /// (agent or scripts), and the running looptag agents' sessions.
    async fn activity(&self, workspace_id: Uuid) -> Result<(bool, Vec<Session>), ContainerError> {
        let mut main_busy = false;
        let mut looptag_sessions = Vec::new();
        for p in ExecutionProcess::find_running(&self.db.pool).await? {
            if p.run_reason == ExecutionProcessRunReason::DevServer {
                continue;
            }
            let Some(session) = Session::find_by_id(&self.db.pool, p.session_id).await? else {
                continue;
            };
            if session.workspace_id != workspace_id {
                continue;
            }
            if session.is_looptag() {
                looptag_sessions.push(session);
            } else {
                main_busy = true;
            }
        }
        Ok((main_busy, looptag_sessions))
    }

    /// Whether another coding agent than `except` is running in the
    /// workspace. Used for "the last one out commits".
    pub(crate) async fn other_agent_running(&self, workspace_id: Uuid, except: Uuid) -> bool {
        let Ok(running) = ExecutionProcess::find_running(&self.db.pool).await else {
            return false;
        };
        for p in running {
            if p.id == except || p.run_reason != ExecutionProcessRunReason::CodingAgent {
                continue;
            }
            if let Ok(Some(s)) = Session::find_by_id(&self.db.pool, p.session_id).await
                && s.workspace_id == workspace_id
            {
                return true;
            }
        }
        false
    }

    async fn record(&self, event: NewLooptagEvent<'_>) {
        if let Err(e) = LooptagEvent::record(&self.db.pool, event).await {
            tracing::warn!("Failed to record looptag event: {e}");
        }
    }

    fn settle_lock(&self, workspace_id: Uuid) -> Arc<tokio::sync::Mutex<()>> {
        self.looptags
            .settle_locks
            .lock()
            .unwrap()
            .entry(workspace_id)
            .or_default()
            .clone()
    }

    // ------------------------------------------------------------ turn start

    /// The card's turn-start texts, in card order, for a main-agent turn.
    pub(crate) async fn looptag_turn_start(&self, workspace: &Workspace) -> Option<String> {
        if !self.looptags_enabled().await {
            return None;
        }
        let task = workspace.parent_task(&self.db.pool).await.ok()??;
        if self.newest_workspace(task.id).await.ok()??.id != workspace.id {
            return None;
        }
        let attached = TaskLooptag::find_by_task(&self.db.pool, task.id)
            .await
            .ok()?;
        if attached.is_empty() {
            return None;
        }
        let catalog = self.looptag_catalog(&task).await.ok()?;
        let texts: Vec<(String, String)> = attached
            .iter()
            .filter_map(|a| {
                let def = catalog.resolve(&a.name)?.definition.as_ref().ok()?;
                Some((a.name.clone(), def.turn_start_text()?))
            })
            .collect();
        looptags::compose_turn_start(&texts)
    }

    // ------------------------------------------------- operator interactions

    /// The operator sent the card's main agent a message: hooks that fire
    /// once per operator message may fire again, and any messages from
    /// looptags still waiting ride along after the operator's.
    pub async fn looptag_operator_message(&self, workspace: &Workspace, prompt: &str) -> String {
        if !self.looptags_enabled().await {
            return prompt.to_string();
        }
        if let Err(e) = TaskLooptag::wake_all(&self.db.pool, workspace.task_id).await {
            tracing::warn!("Failed to wake looptags: {e}");
        }
        // The operator spoke: whatever turn-end batch was running is moot.
        self.looptags.batches.lock().unwrap().remove(&workspace.id);
        match self.take_pending(workspace).await {
            Some((delivery, _)) => format!("{prompt}\n\n{delivery}"),
            None => prompt.to_string(),
        }
    }

    /// Take the waiting messages for a workspace's main agent, merged.
    async fn take_pending(&self, workspace: &Workspace) -> Option<(String, usize)> {
        let pool = &self.db.pool;
        let pending = LooptagMessage::find_pending(pool, workspace.id)
            .await
            .ok()?;
        if pending.is_empty() {
            return None;
        }
        let positions: HashMap<String, i64> = TaskLooptag::find_by_task(pool, workspace.task_id)
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|a| (a.name, a.position))
            .collect();
        let messages: Vec<PendingMessage> = pending
            .iter()
            .map(|m| PendingMessage {
                looptag: m.looptag_name.clone(),
                position: positions.get(&m.looptag_name).copied(),
                text: m.message.clone(),
            })
            .collect();
        let text = looptags::compose_delivery(&messages)?;
        let ids: Vec<Uuid> = pending.iter().map(|m| m.id).collect();
        LooptagMessage::mark_delivered(pool, &ids).await.ok()?;
        self.record(NewLooptagEvent {
            task_id: workspace.task_id,
            kind: LooptagEventKind::Delivered,
            looptag_name: None,
            actor_session_id: None,
            session_id: None,
            detail: json!({
                "count": ids.len(),
                "from": pending.iter().map(|m| m.looptag_name.clone()).collect::<Vec<_>>(),
            }),
        })
        .await;
        Some((text, ids.len()))
    }

    // ---------------------------------------------------- the end of a run

    /// A main-session run has ended and the card would now be finalized.
    /// Returns `true` when looptags took over; the caller must then not
    /// finalize the card (the runtime does, when the hooks are done).
    pub(crate) async fn looptag_main_run_over(&self, ctx: &ExecutionContext) -> bool {
        if ctx.session.is_looptag() || !self.looptags_enabled().await {
            return false;
        }
        match self.newest_workspace(ctx.task.id).await {
            Ok(Some(ws)) if ws.id == ctx.workspace.id => {}
            _ => return false,
        }
        let pool = &self.db.pool;
        // The coding agent's run, even if this context is the cleanup script
        // that ran after it.
        let agent_run = match ctx.execution_process.run_reason {
            ExecutionProcessRunReason::CodingAgent => Some(ctx.execution_process.clone()),
            _ => ExecutionProcess::find_latest_by_session_and_run_reason(
                pool,
                ctx.session.id,
                &ExecutionProcessRunReason::CodingAgent,
            )
            .await
            .ok()
            .flatten(),
        };
        let Some(agent_run) = agent_run else {
            return false;
        };
        let stopped_by_looptag = self
            .looptags
            .stopped_by_looptag
            .lock()
            .unwrap()
            .remove(&agent_run.id);
        let natural = agent_run.status == ExecutionProcessStatus::Completed
            && matches!(
                ctx.execution_process.status,
                ExecutionProcessStatus::Completed
            );

        if natural {
            let attached = TaskLooptag::find_by_task(pool, ctx.task.id)
                .await
                .unwrap_or_default();
            let remaining: VecDeque<Uuid> = attached.iter().map(|a| a.id).collect();
            if remaining.is_empty()
                && LooptagMessage::find_pending(pool, ctx.workspace.id)
                    .await
                    .map(|p| p.is_empty())
                    .unwrap_or(true)
            {
                return false;
            }
            self.looptags.batches.lock().unwrap().insert(
                ctx.workspace.id,
                Batch {
                    remaining,
                    running: None,
                    finalize_with: ctx.execution_process.id,
                },
            );
        } else if stopped_by_looptag {
            // No hooks, but the looptag that stopped it has something to say.
            self.looptags.batches.lock().unwrap().insert(
                ctx.workspace.id,
                Batch {
                    remaining: VecDeque::new(),
                    running: None,
                    finalize_with: ctx.execution_process.id,
                },
            );
        } else {
            // Stopped by the operator, or failed: no hooks, nothing delivered.
            return false;
        }
        self.request_settle(ctx.workspace.id);
        true
    }

    /// A looptag agent's run has ended.
    pub(crate) async fn looptag_agent_run_over(&self, ctx: &ExecutionContext) {
        if let Some(batch) = self
            .looptags
            .batches
            .lock()
            .unwrap()
            .get_mut(&ctx.workspace.id)
            && batch.running == Some(ctx.session.id)
        {
            batch.running = None;
        }
        self.request_settle(ctx.workspace.id);
    }

    /// Move a workspace's looptag work forward: fire the next turn-end hook,
    /// or deliver waiting messages, or finalize the card. Safe to call at any
    /// time; it does nothing while the main agent or the batch's looptag
    /// agent is running.
    pub async fn looptag_settle(&self, workspace_id: Uuid) {
        let lock = self.settle_lock(workspace_id);
        let _guard = lock.lock().await;
        if let Err(e) = self.settle_inner(workspace_id).await {
            tracing::error!("Looptag settle failed for workspace {workspace_id}: {e}");
        }
    }

    async fn settle_inner(&self, workspace_id: Uuid) -> Result<(), ContainerError> {
        let pool = &self.db.pool;
        let Some(workspace) = Workspace::find_by_id(pool, workspace_id).await? else {
            return Ok(());
        };
        let (main_busy, _) = self.activity(workspace_id).await?;
        if main_busy {
            return Ok(());
        }
        // Fire the batch's next hooks until one starts an agent.
        loop {
            let next = {
                let mut batches = self.looptags.batches.lock().unwrap();
                match batches.get_mut(&workspace_id) {
                    Some(b) if b.running.is_some() => return Ok(()),
                    Some(b) => b.remaining.pop_front(),
                    None => None,
                }
            };
            let Some(attachment_id) = next else { break };
            let outcome = self
                .fire_attachment(attachment_id, "turn_end")
                .await
                .unwrap_or_else(|e| {
                    tracing::error!("Turn-end hook failed: {e}");
                    FireOutcome::Skipped
                });
            if let FireOutcome::Started(session_id) = outcome {
                if let Some(b) = self.looptags.batches.lock().unwrap().get_mut(&workspace_id) {
                    b.running = Some(session_id);
                }
                return Ok(());
            }
        }

        // Nothing left to fire: deliver, or finalize.
        if let Some((delivery, _)) = self.take_pending(&workspace).await {
            self.looptags.batches.lock().unwrap().remove(&workspace_id);
            let Some(main) = self.main_session(workspace_id).await? else {
                return Ok(());
            };
            let profile = self.card_profile(workspace_id).await;
            self.start_follow_up(&workspace, &main, delivery, &profile, false)
                .await?;
            return Ok(());
        }

        let finalize_with = {
            let batches = self.looptags.batches.lock().unwrap();
            batches.get(&workspace_id).map(|b| b.finalize_with)
        };
        let Some(exec_id) = finalize_with else {
            return Ok(());
        };
        // Paused firings hold the card until the operator maps the alias.
        let paused = LooptagEvent::find_paused(pool)
            .await?
            .into_iter()
            .any(|e| e.task_id == workspace.task_id);
        if paused {
            return Ok(());
        }
        // A looptag agent still running (a timer's) holds it too.
        let (_, running) = self.activity(workspace_id).await?;
        if !running.is_empty() {
            return Ok(());
        }
        self.looptags.batches.lock().unwrap().remove(&workspace_id);
        if let Ok(ctx) = ExecutionProcess::load_context(pool, exec_id).await {
            self.finalize_task(&ctx).await;
        }
        Ok(())
    }

    // ------------------------------------------------------------- firing

    /// Fire one attachment's hook (`turn_end` or `timer`).
    async fn fire_attachment(
        &self,
        attachment_id: Uuid,
        trigger: &str,
    ) -> Result<FireOutcome, ContainerError> {
        let pool = &self.db.pool;
        let Some(attachment) = TaskLooptag::find_by_id(pool, attachment_id).await? else {
            return Ok(FireOutcome::Skipped);
        };
        let Some(task) = Task::find_by_id(pool, attachment.task_id).await? else {
            return Ok(FireOutcome::Skipped);
        };
        let Some(workspace) = self.newest_workspace(task.id).await? else {
            return Ok(FireOutcome::Skipped);
        };
        let catalog = self.looptag_catalog(&task).await?;
        let Some(entry) = catalog.resolve(&attachment.name) else {
            self.record(NewLooptagEvent {
                task_id: task.id,
                kind: LooptagEventKind::Failed,
                looptag_name: Some(&attachment.name),
                actor_session_id: None,
                session_id: None,
                detail: json!({"trigger": trigger, "error": "no definition with this name"}),
            })
            .await;
            return Ok(FireOutcome::Skipped);
        };
        let def = match &entry.definition {
            Ok(d) => d.clone(),
            Err(e) => {
                self.record(NewLooptagEvent {
                    task_id: task.id,
                    kind: LooptagEventKind::Failed,
                    looptag_name: Some(&attachment.name),
                    actor_session_id: None,
                    session_id: None,
                    detail: json!({"trigger": trigger, "error": e}),
                })
                .await;
                return Ok(FireOutcome::Skipped);
            }
        };
        let hook = match trigger {
            "turn_end" => def.frontmatter.turn_end.clone(),
            "timer" => def.frontmatter.timer.clone(),
            _ => None,
        };
        let Some(hook) = hook else {
            return Ok(FireOutcome::Skipped);
        };
        let once = trigger == "turn_end"
            && hook.repeat.unwrap_or_default() == Repeat::OncePerOperatorMessage;
        if once && attachment.rested {
            return Ok(FireOutcome::Skipped);
        }
        self.fire(
            &task,
            &workspace,
            &attachment,
            entry,
            &def,
            &hook,
            trigger,
            once,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn fire(
        &self,
        task: &Task,
        workspace: &Workspace,
        attachment: &TaskLooptag,
        entry: &CatalogEntry,
        def: &ParsedDefinition,
        hook: &Hook,
        trigger: &str,
        rest: bool,
    ) -> Result<FireOutcome, ContainerError> {
        let pool = &self.db.pool;
        let name = attachment.name.as_str();
        let max = def.frontmatter.max_firings();
        let base = json!({
            "trigger": trigger,
            "source": looptags::catalog::describe(entry),
            "hash": def.hash,
            "attachment_id": attachment.id,
            "workspace_id": workspace.id,
        });
        let with = |extra: Value| {
            let mut d = base.clone();
            if let (Value::Object(d), Value::Object(extra)) = (&mut d, extra) {
                d.extend(extra);
            }
            d
        };

        if attachment.firings >= max as i64 {
            TaskLooptag::detach(pool, attachment.id).await?;
            self.record(NewLooptagEvent {
                task_id: task.id,
                kind: LooptagEventKind::CapReached,
                looptag_name: Some(name),
                actor_session_id: None,
                session_id: None,
                detail: with(json!({"max_firings": max})),
            })
            .await;
            return Ok(FireOutcome::Skipped);
        }

        // The model first: a firing that can't run shouldn't run its gate or
        // change anything.
        let profile = if hook.session == HookSession::Agent && !hook_is_tools_only(def, hook) {
            let aliases = self.config.read().await.model_aliases.clone();
            let configs = ExecutorConfigs::get_cached();
            let card = self.card_profile(workspace.id).await;
            match looptags::resolve_model(&def.frontmatter.model_choice(), &aliases, &card, |p| {
                looptags::profile_exists(&configs, p)
            }) {
                Ok(p) => Some(p),
                Err(problem) => {
                    let kind = if problem.alias().is_some() {
                        LooptagEventKind::Paused
                    } else {
                        LooptagEventKind::Failed
                    };
                    self.record(NewLooptagEvent {
                        task_id: task.id,
                        kind,
                        looptag_name: Some(name),
                        actor_session_id: None,
                        session_id: None,
                        detail: with(json!({
                            "alias": problem.alias(),
                            "problem": problem,
                            "error": problem.to_string(),
                        })),
                    })
                    .await;
                    return Ok(if kind == LooptagEventKind::Paused {
                        FireOutcome::Paused
                    } else {
                        FireOutcome::Skipped
                    });
                }
            }
        } else {
            None
        };

        let gate = match &hook.gate {
            Some(cmd) => match self.run_gate(workspace, entry, def, hook, cmd).await {
                Ok((0, output)) => {
                    self.record(NewLooptagEvent {
                        task_id: task.id,
                        kind: LooptagEventKind::Skipped,
                        looptag_name: Some(name),
                        actor_session_id: None,
                        session_id: None,
                        detail: with(json!({
                            "reason": "gate passed",
                            "gate": {"exit_code": 0, "output": looptags::truncate(&output, 2048)},
                        })),
                    })
                    .await;
                    return Ok(FireOutcome::Skipped);
                }
                Ok((code, output)) => Some((code, looptags::truncate(&output, GATE_OUTPUT_MAX))),
                Err(e) => Some((-1, format!("The gate script could not be run: {e}"))),
            },
            None => None,
        };

        TaskLooptag::record_firing(pool, attachment.id, rest).await?;
        let firing = attachment.firings as u32 + 1;

        let caller = LooptagCaller {
            task: task.clone(),
            workspace: Some(workspace.clone()),
            session: None,
            looptag: Some(name.to_string()),
        };
        let mut items = Vec::new();
        for call in &hook.tools {
            let result = match self
                .looptag_tool(&caller, &call.tool, call.args.clone())
                .await
            {
                Ok(v) => looptags::truncate(&pretty(&v), TOOL_RESULT_MAX),
                Err(e) => format!("Error: {e}"),
            };
            items.push(ContextItem {
                tool: tool_label(call),
                result,
            });
        }

        let raw = match trigger {
            "turn_end" => def.prompt_text(hook.prompt.as_ref()),
            _ => def.prompt_text(hook.prompt.as_ref()),
        };
        let mut detail = with(json!({
            "firing": firing,
            "max_firings": max,
            "session": hook.session,
            "tools": hook.tools.iter().map(tool_label).collect::<Vec<_>>(),
        }));
        if let Some((code, output)) = &gate {
            detail["gate"] = json!({"exit_code": code, "output": looptags::truncate(output, 4096)});
        }

        if raw.trim().is_empty() {
            // A hook of tool calls only.
            self.record(NewLooptagEvent {
                task_id: task.id,
                kind: LooptagEventKind::Fired,
                looptag_name: Some(name),
                actor_session_id: None,
                session_id: None,
                detail,
            })
            .await;
            return Ok(FireOutcome::Done);
        }

        let vars = FiringVars {
            looptag: name.to_string(),
            firing,
            max_firings: max,
            trigger: trigger.to_string(),
            gate_output: gate.as_ref().map(|(_, o)| o.clone()),
            gate_exit_code: gate.as_ref().map(|(c, _)| *c),
        };
        let gate_in_prompt = raw.contains("gate.output");
        let text = looptags::substitute_firing_vars(&raw, &vars);
        let text = match self.prompt_context(workspace, task).await {
            Ok(ctx) => substitute_variables(&text, &ctx),
            Err(_) => text,
        };
        let prompt = looptags::append_starting_context(
            &text,
            gate.as_ref().map(|(c, o)| (o.as_str(), *c)),
            gate_in_prompt,
            &items,
        );
        detail["prompt"] = json!(looptags::truncate(&prompt, RECORD_PROMPT_MAX));

        match (hook.session, profile) {
            (HookSession::Main, _) => {
                LooptagMessage::create(pool, workspace.id, name, None, &prompt).await?;
                self.record(NewLooptagEvent {
                    task_id: task.id,
                    kind: LooptagEventKind::Fired,
                    looptag_name: Some(name),
                    actor_session_id: None,
                    session_id: None,
                    detail,
                })
                .await;
                Ok(FireOutcome::Done)
            }
            (HookSession::Agent, Some(profile)) => {
                // A persistent looptag agent continues this attachment's
                // last session, unless the model now runs on another agent
                // CLI, which can't resume it.
                let executor = profile.executor.to_string();
                let resume = if hook.agent_session.unwrap_or_default() == AgentSession::Persistent {
                    Session::find_by_workspace_id(pool, workspace.id)
                        .await?
                        .into_iter()
                        .filter(|s| s.looptag_attachment_id == Some(attachment.id))
                        .max_by_key(|s| s.created_at)
                        .filter(|s| s.executor.as_deref() == Some(executor.as_str()))
                } else {
                    None
                };
                detail["profile"] = json!(profile.to_string());
                detail["resumed"] = json!(resume.is_some());
                if let Some(session) = resume {
                    let started = self
                        .start_follow_up(workspace, &session, prompt, &profile, false)
                        .await;
                    let (kind, outcome) = match &started {
                        Ok(_) => (LooptagEventKind::Fired, FireOutcome::Started(session.id)),
                        Err(e) => {
                            detail["error"] = json!(e.to_string());
                            (LooptagEventKind::Failed, FireOutcome::Skipped)
                        }
                    };
                    self.record(NewLooptagEvent {
                        task_id: task.id,
                        kind,
                        looptag_name: Some(name),
                        actor_session_id: None,
                        session_id: Some(session.id),
                        detail,
                    })
                    .await;
                    return Ok(outcome);
                }
                let session = Session::create_looptag(
                    pool,
                    Uuid::new_v4(),
                    workspace.id,
                    &executor,
                    name,
                    attachment.id,
                )
                .await?;
                let working_dir = workspace
                    .agent_working_dir
                    .as_ref()
                    .filter(|d| !d.is_empty())
                    .cloned();
                let action = ExecutorAction::new(
                    ExecutorActionType::CodingAgentInitialRequest(CodingAgentInitialRequest {
                        prompt,
                        executor_profile_id: profile,
                        working_dir,
                    }),
                    None,
                );
                let started = self
                    .start_execution(
                        workspace,
                        &session,
                        &action,
                        &ExecutionProcessRunReason::CodingAgent,
                    )
                    .await;
                let (kind, outcome) = match &started {
                    Ok(_) => (LooptagEventKind::Fired, FireOutcome::Started(session.id)),
                    Err(e) => {
                        detail["error"] = json!(e.to_string());
                        (LooptagEventKind::Failed, FireOutcome::Skipped)
                    }
                };
                self.record(NewLooptagEvent {
                    task_id: task.id,
                    kind,
                    looptag_name: Some(name),
                    actor_session_id: None,
                    session_id: Some(session.id),
                    detail,
                })
                .await;
                Ok(outcome)
            }
            (HookSession::Agent, None) => Ok(FireOutcome::Skipped),
        }
    }

    /// Run a hook's gate in the workspace. Returns the exit code (-1 if it
    /// was killed or timed out) and the combined output.
    async fn run_gate(
        &self,
        workspace: &Workspace,
        entry: &CatalogEntry,
        def: &ParsedDefinition,
        hook: &Hook,
        cmd: &str,
    ) -> Result<(i32, String), String> {
        let root = workspace
            .container_ref
            .as_ref()
            .map(PathBuf::from)
            .ok_or("the attempt has no worktree")?;
        let repos = WorkspaceRepo::find_repos_for_workspace(&self.db.pool, workspace.id)
            .await
            .map_err(|e| e.to_string())?;
        let cwd = match &entry.scope {
            looptags::catalog::LooptagScope::Project { repo } => root.join(repo),
            _ if repos.len() == 1 => root.join(&repos[0].name),
            _ => root.clone(),
        };
        let dir = materialize(def).map_err(|e| e.to_string())?;
        let cmd = rewrite_relative_command(cmd, dir.path());
        let timeout =
            Duration::from_secs(hook.gate_timeout_secs.unwrap_or(DEFAULT_GATE_TIMEOUT_SECS));
        let mut command = if cfg!(windows) {
            let mut c = tokio::process::Command::new("cmd");
            c.arg("/C").arg(&cmd);
            c
        } else {
            let mut c = tokio::process::Command::new("sh");
            c.arg("-c").arg(format!("{cmd} 2>&1"));
            c
        };
        command
            .current_dir(&cwd)
            .env("LOOPTAG_DIR", dir.path())
            .env("LR_TASK_ID", workspace.task_id.to_string())
            .env("LR_WORKSPACE_ID", workspace.id.to_string())
            .stdin(std::process::Stdio::null())
            .kill_on_drop(true);
        let output = tokio::time::timeout(timeout, command.output())
            .await
            .map_err(|_| format!("timed out after {}s", timeout.as_secs()))?
            .map_err(|e| e.to_string())?;
        let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
        text.push_str(&String::from_utf8_lossy(&output.stderr));
        Ok((output.status.code().unwrap_or(-1), text))
    }

    async fn prompt_context(
        &self,
        workspace: &Workspace,
        task: &Task,
    ) -> Result<services::services::agent_prompt::PromptContext, ContainerError> {
        let project = task
            .parent_project(&self.db.pool)
            .await?
            .ok_or_else(|| ce("project not found"))?;
        self.build_prompt_context(workspace, task, &project).await
    }

    // ---------------------------------------------------------------- timer

    /// Ask the worker to settle a workspace soon.
    pub fn request_settle(&self, workspace_id: Uuid) {
        if let Some(tx) = self.looptags.settle_tx.lock().unwrap().as_ref() {
            let _ = tx.send(workspace_id);
        }
    }

    /// Start the settle worker, and look for due timer hooks every few
    /// seconds, for as long as LR runs.
    pub fn spawn_looptag_timer(&self) {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Uuid>();
        *self.looptags.settle_tx.lock().unwrap() = Some(tx);
        let worker = self.clone();
        tokio::spawn(async move {
            while let Some(ws) = rx.recv().await {
                worker.looptag_settle(ws).await;
            }
        });
        let this = self.clone();
        tokio::spawn(async move {
            let tick = if seconds_per_minute().is_some() {
                Duration::from_secs(1)
            } else {
                TIMER_TICK
            };
            let mut ticks = tokio::time::interval(tick);
            loop {
                ticks.tick().await;
                if !this.looptags_enabled().await {
                    continue;
                }
                if let Err(e) = this.timer_tick().await {
                    tracing::warn!("Looptag timer tick failed: {e}");
                }
            }
        });
    }

    async fn timer_tick(&self) -> Result<(), ContainerError> {
        let pool = &self.db.pool;
        let attachments = TaskLooptag::find_all(pool).await?;
        let mut catalogs: HashMap<Uuid, Catalog> = HashMap::new();
        for attachment in attachments {
            let Some(task) = Task::find_by_id(pool, attachment.task_id).await? else {
                continue;
            };
            // In Review waits for the operator: timers rest until the card is
            // back in progress.
            if task.status != TaskStatus::InProgress {
                continue;
            }
            let Some(workspace) = self.newest_workspace(task.id).await? else {
                continue;
            };
            if workspace.container_ref.is_none() || workspace.archived {
                continue;
            }
            if let std::collections::hash_map::Entry::Vacant(slot) = catalogs.entry(task.id) {
                slot.insert(self.looptag_catalog(&task).await?);
            }
            let Some(entry) = catalogs[&task.id].resolve(&attachment.name) else {
                continue;
            };
            let Ok(def) = &entry.definition else { continue };
            let Some(timer) = &def.frontmatter.timer else {
                continue;
            };
            let minutes = timer.every_minutes.unwrap_or(1) as i64;
            let every = match seconds_per_minute() {
                Some(secs) => chrono::Duration::seconds(minutes * secs),
                None => chrono::Duration::minutes(minutes),
            };
            let since = attachment.last_fired_at.unwrap_or(attachment.created_at);
            if Utc::now() - since < every {
                continue;
            }
            let (main_busy, looptag_running) = self.activity(workspace.id).await?;
            let when_ok = match timer.when.unwrap_or_default() {
                TimerWhen::Any => true,
                TimerWhen::Idle => !main_busy,
                TimerWhen::Running => main_busy,
            };
            TaskLooptag::touch_timer(pool, attachment.id).await?;
            if !when_ok {
                continue;
            }
            if looptag_running
                .iter()
                .any(|s| s.looptag_attachment_id == Some(attachment.id))
            {
                self.record(NewLooptagEvent {
                    task_id: task.id,
                    kind: LooptagEventKind::Skipped,
                    looptag_name: Some(&attachment.name),
                    actor_session_id: None,
                    session_id: None,
                    detail: json!({"trigger": "timer", "reason": "its previous looptag agent is still running"}),
                })
                .await;
                continue;
            }
            let outcome = self
                .fire(
                    &task,
                    &workspace,
                    &attachment,
                    entry,
                    def,
                    timer,
                    "timer",
                    false,
                )
                .await?;
            if outcome == FireOutcome::Done && !main_busy {
                // A main-session timer hook: deliver now.
                self.looptag_settle(workspace.id).await;
            }
        }
        Ok(())
    }

    // ---------------------------------------------------- paused firings

    /// Run paused firings whose alias is now mapped. Called when the operator
    /// saves an alias.
    pub async fn looptag_resume_paused(&self) -> Result<(), ContainerError> {
        let pool = &self.db.pool;
        let aliases = self.config.read().await.model_aliases.clone();
        let configs = ExecutorConfigs::get_cached();
        for event in LooptagEvent::find_paused(pool).await? {
            let Some(alias) = event.detail.get("alias").and_then(Value::as_str) else {
                LooptagEvent::mark_resumed(pool, event.id).await?;
                continue;
            };
            let ok = aliases
                .get(alias)
                .is_some_and(|p| looptags::profile_exists(&configs, p));
            if !ok {
                continue;
            }
            LooptagEvent::mark_resumed(pool, event.id).await?;
            let attachment_id = event
                .detail
                .get("attachment_id")
                .and_then(Value::as_str)
                .and_then(|s| s.parse::<Uuid>().ok());
            let trigger = event
                .detail
                .get("trigger")
                .and_then(Value::as_str)
                .unwrap_or("turn_end")
                .to_string();
            let Some(attachment_id) = attachment_id else {
                continue;
            };
            let outcome = self.fire_attachment(attachment_id, &trigger).await?;
            if let Some(ws) = event
                .detail
                .get("workspace_id")
                .and_then(Value::as_str)
                .and_then(|s| s.parse::<Uuid>().ok())
            {
                if let FireOutcome::Started(session) = outcome
                    && let Some(b) = self.looptags.batches.lock().unwrap().get_mut(&ws)
                    && b.running.is_none()
                {
                    b.running = Some(session);
                }
                self.request_settle(ws);
            }
        }
        Ok(())
    }

    /// The aliases, and which ones paused firings need.
    pub async fn looptag_alias_state(&self) -> Result<ModelAliasState, ContainerError> {
        let pool = &self.db.pool;
        let aliases = self.config.read().await.model_aliases.clone();
        let configs = ExecutorConfigs::get_cached();
        let statuses =
            looptags::alias_statuses(&aliases, |p| looptags::profile_exists(&configs, p));
        let mut needed = Vec::new();
        for event in LooptagEvent::find_paused(pool).await? {
            let Some(alias) = event.detail.get("alias").and_then(Value::as_str) else {
                continue;
            };
            let status = statuses.iter().find(|s| s.alias == alias);
            let usable = status.is_some_and(|s| s.profile.is_some() && !s.broken);
            if usable {
                continue;
            }
            let title = Task::find_by_id(pool, event.task_id)
                .await?
                .map(|t| t.title)
                .unwrap_or_default();
            needed.push(NeededAlias {
                alias: alias.to_string(),
                broken: status.is_some_and(|s| s.broken),
                task_id: event.task_id,
                task_title: title,
                looptag: event.looptag_name.clone().unwrap_or_default(),
            });
        }
        Ok(ModelAliasState {
            aliases: statuses,
            needed,
        })
    }

    // ---------------------------------------------------------------- UI

    /// The card's looptags, for the UI.
    pub async fn task_looptags(&self, task: &Task) -> Result<TaskLooptags, ContainerError> {
        let pool = &self.db.pool;
        let enabled = self.looptags_enabled().await;
        let catalog = self.looptag_catalog(task).await?;
        let summaries = catalog.summaries();
        let workspaces = Workspace::fetch_all(pool, Some(task.id))
            .await
            .map_err(ce)?;
        let newest = workspaces.first().cloned();
        let sessions = match &newest {
            Some(ws) => Session::find_by_workspace_id(pool, ws.id).await?,
            None => Vec::new(),
        };
        let running = match &newest {
            Some(ws) => self.activity(ws.id).await?.1,
            None => Vec::new(),
        };
        let aliases = self.config.read().await.model_aliases.clone();
        let configs = ExecutorConfigs::get_cached();
        let card = match &newest {
            Some(ws) => self.card_profile(ws.id).await,
            None => self.config.read().await.executor_profile.clone(),
        };
        let mut attached = Vec::new();
        for a in TaskLooptag::find_by_task(pool, task.id).await? {
            let entry = catalog.resolve(&a.name);
            let definition = entry.and_then(|e| {
                summaries
                    .iter()
                    .find(|s| s.scope == e.scope && s.name == e.name)
                    .cloned()
            });
            let parsed = entry.and_then(|e| e.definition.as_ref().ok());
            let model_problem = parsed.and_then(|d| {
                let needs_model = [
                    d.frontmatter.turn_end.as_ref(),
                    d.frontmatter.timer.as_ref(),
                ]
                .into_iter()
                .flatten()
                .any(|h| h.session == HookSession::Agent && !hook_is_tools_only(d, h));
                if !needs_model {
                    return None;
                }
                looptags::resolve_model(&d.frontmatter.model_choice(), &aliases, &card, |p| {
                    looptags::profile_exists(&configs, p)
                })
                .err()
            });
            let session_ids: Vec<Uuid> = sessions
                .iter()
                .filter(|s| s.looptag_attachment_id == Some(a.id))
                .map(|s| s.id)
                .collect();
            let running_session_id = running
                .iter()
                .find(|s| s.looptag_attachment_id == Some(a.id))
                .map(|s| s.id);
            attached.push(AttachedLooptag {
                max_firings: parsed.map(|d| d.frontmatter.max_firings()),
                attachment: a,
                definition,
                model_problem,
                session_ids,
                running_session_id,
            });
        }
        Ok(TaskLooptags {
            enabled,
            attached,
            available: summaries,
            older_attempts: workspaces.len().saturating_sub(1),
        })
    }

    /// Stop whatever is running in one session (a looptag agent, usually).
    pub async fn stop_session(&self, session_id: Uuid) -> Result<(), ContainerError> {
        for p in ExecutionProcess::find_running(&self.db.pool).await? {
            if p.session_id == session_id && p.run_reason != ExecutionProcessRunReason::DevServer {
                self.stop_execution(&p, ExecutionProcessStatus::Killed)
                    .await?;
            }
        }
        Ok(())
    }

    // ---------------------------------------------------------------- tools

    /// Work out which session is calling from an MCP server: the session ID
    /// it was given, else the agent process it descends from, else the only
    /// agent running in the workspace.
    pub async fn looptag_resolve_caller(
        &self,
        workspace: &Workspace,
        session_id: Option<Uuid>,
        pid: Option<u32>,
    ) -> Option<Session> {
        let pool = &self.db.pool;
        if let Some(id) = session_id
            && let Ok(Some(s)) = Session::find_by_id(pool, id).await
            && s.workspace_id == workspace.id
        {
            return Some(s);
        }
        if let Some(pid) = pid {
            for ancestor in ancestors(pid).await {
                if let Some(exec) = self.background_processes.agent_by_pid(ancestor as i32)
                    && let Ok(Some(p)) = ExecutionProcess::find_by_id(pool, exec).await
                    && let Ok(Some(s)) = Session::find_by_id(pool, p.session_id).await
                    && s.workspace_id == workspace.id
                {
                    return Some(s);
                }
            }
        }
        let mut sessions = Vec::new();
        for p in ExecutionProcess::find_running(pool).await.ok()? {
            if p.run_reason != ExecutionProcessRunReason::CodingAgent {
                continue;
            }
            if let Ok(Some(s)) = Session::find_by_id(pool, p.session_id).await
                && s.workspace_id == workspace.id
            {
                sessions.push(s);
            }
        }
        if sessions.len() == 1 {
            return sessions.pop();
        }
        None
    }

    /// Run one looptag tool. Agents reach this through the MCP server,
    /// frontmatter directly, the UI for attach/detach/move.
    pub async fn looptag_tool(
        &self,
        caller: &LooptagCaller,
        tool: &str,
        args: Value,
    ) -> Result<Value, String> {
        let pool = &self.db.pool;
        let task = &caller.task;
        let arg_str = |k: &str| args.get(k).and_then(Value::as_str).map(str::to_string);
        let arg_usize = |k: &str| args.get(k).and_then(Value::as_u64).map(|n| n as usize);
        match tool {
            "looptag_list" => {
                let state = self.task_looptags(task).await.map_err(|e| e.to_string())?;
                Ok(json!({
                    "attached": state.attached.iter().map(|a| json!({
                        "name": a.attachment.name,
                        "position": a.attachment.position,
                        "firings": a.attachment.firings,
                        "max_firings": a.max_firings,
                        "source": a.definition.as_ref().map(|d| d.qualified_name.clone()),
                        "hooks": a.definition.as_ref().map(|d| d.hooks.clone()),
                        "error": a.definition.as_ref().and_then(|d| d.error.clone())
                            .or_else(|| a.definition.is_none().then(|| "no definition with this name".into())),
                    })).collect::<Vec<_>>(),
                    "available": state.available.iter().map(|s| json!({
                        "name": s.name,
                        "qualified_name": s.qualified_name,
                        "description": s.description,
                        "hooks": s.hooks,
                        "shadowed_by": s.shadowed_by,
                        "error": s.error,
                    })).collect::<Vec<_>>(),
                }))
            }
            "looptag_attach" => {
                let name = arg_str("name").ok_or("`name` is required")?;
                let catalog = self
                    .looptag_catalog(task)
                    .await
                    .map_err(|e| e.to_string())?;
                let entry = catalog.resolve(&name).ok_or_else(|| {
                    format!(
                        "no looptag named `{name}`. Available: {}",
                        catalog.valid_names().join(", ")
                    )
                })?;
                let def = entry
                    .definition
                    .as_ref()
                    .map_err(|e| format!("`{name}` can't be used: {e}"))?;
                let row = TaskLooptag::attach(
                    pool,
                    task.id,
                    &name,
                    arg_usize("position"),
                    caller.actor(),
                )
                .await
                .map_err(|e| e.to_string())?
                .ok_or_else(|| format!("`{name}` is already attached to this card"))?;
                self.record(NewLooptagEvent {
                    task_id: task.id,
                    kind: LooptagEventKind::Attached,
                    looptag_name: Some(&name),
                    actor_session_id: caller.actor(),
                    session_id: None,
                    detail: json!({
                        "position": row.position,
                        "source": looptags::catalog::describe(entry),
                        "by_looptag": caller.looptag,
                    }),
                })
                .await;
                Ok(json!({
                    "attached": name,
                    "position": row.position,
                    "turn_start_instructions": def.turn_start_text(),
                }))
            }
            "looptag_detach" => {
                let name = arg_str("name")
                    .or_else(|| caller.looptag.clone())
                    .ok_or("`name` is required")?;
                let row = TaskLooptag::find_by_name(pool, task.id, &name)
                    .await
                    .map_err(|e| e.to_string())?
                    .ok_or_else(|| format!("`{name}` is not attached to this card"))?;
                TaskLooptag::detach(pool, row.id)
                    .await
                    .map_err(|e| e.to_string())?;
                self.record(NewLooptagEvent {
                    task_id: task.id,
                    kind: LooptagEventKind::Detached,
                    looptag_name: Some(&name),
                    actor_session_id: caller.actor(),
                    session_id: None,
                    detail: json!({"firings": row.firings, "by_looptag": caller.looptag}),
                })
                .await;
                Ok(json!({"detached": name}))
            }
            "looptag_move" => {
                let name = arg_str("name").ok_or("`name` is required")?;
                let position = arg_usize("position").ok_or("`position` is required")?;
                let row = TaskLooptag::find_by_name(pool, task.id, &name)
                    .await
                    .map_err(|e| e.to_string())?
                    .ok_or_else(|| format!("`{name}` is not attached to this card"))?;
                TaskLooptag::move_to(pool, row.id, position)
                    .await
                    .map_err(|e| e.to_string())?;
                self.record(NewLooptagEvent {
                    task_id: task.id,
                    kind: LooptagEventKind::Moved,
                    looptag_name: Some(&name),
                    actor_session_id: caller.actor(),
                    session_id: None,
                    detail: json!({"from": row.position, "to": position, "by_looptag": caller.looptag}),
                })
                .await;
                let order: Vec<String> = TaskLooptag::find_by_task(pool, task.id)
                    .await
                    .map_err(|e| e.to_string())?
                    .into_iter()
                    .map(|a| a.name)
                    .collect();
                Ok(json!({"order": order}))
            }
            "get_task" => Ok(json!({
                "id": task.id,
                "title": task.title,
                "description": task.description,
                "status": task.status,
                "status_summary": task.status_summary,
            })),
            "set_status_summary" => {
                let text = arg_str("status_summary").ok_or("`status_summary` is required")?;
                let text = normalize_status_summary(&text)?;
                Task::set_status_summary(pool, task.id, text)
                    .await
                    .map_err(|e| e.to_string())?;
                Ok(json!({"status_summary": text}))
            }
            "get_session_log" => {
                let ws = caller.workspace.as_ref().ok_or("the card has no attempt")?;
                let tail = args
                    .get("tail")
                    .and_then(Value::as_i64)
                    .unwrap_or(20)
                    .clamp(1, 200);
                let session = match arg_str("session_id").and_then(|s| s.parse::<Uuid>().ok()) {
                    Some(id) => Session::find_by_id(pool, id)
                        .await
                        .map_err(|e| e.to_string())?
                        .filter(|s| s.workspace_id == ws.id),
                    None => self.main_session(ws.id).await.map_err(|e| e.to_string())?,
                }
                .ok_or("no such session in this attempt")?;
                let turns = SessionTurn::find_tail(pool, session.id, tail)
                    .await
                    .map_err(|e| e.to_string())?;
                Ok(json!({
                    "session_id": session.id,
                    "looptag": session.looptag_name,
                    "note": "Each turn is the message the agent was given and its final reply. Tool calls in between are not included.",
                    "turns": turns.iter().map(|t| json!({
                        "at": t.created_at,
                        "status": t.status,
                        "prompt": t.prompt.as_deref().map(|p| looptags::truncate(p, 8 * 1024)),
                        "final_message": t.summary.as_deref().map(|p| looptags::truncate(p, 8 * 1024)),
                    })).collect::<Vec<_>>(),
                }))
            }
            "get_diff" => {
                let ws = caller.workspace.as_ref().ok_or("the card has no attempt")?;
                let max = arg_usize("max_bytes").unwrap_or(TOOL_RESULT_MAX);
                self.diff_summary(ws, max).await
            }
            "tell_agent" => {
                let message = arg_str("message").ok_or("`message` is required")?;
                if message.trim().is_empty() {
                    return Err("`message` is empty".into());
                }
                let looptag = caller.looptag.clone().ok_or(
                    "only looptag agents (and looptag frontmatter) can send the main agent messages; \
                     Loop Rodeo couldn't tell that this caller is one",
                )?;
                let ws = caller.workspace.as_ref().ok_or("the card has no attempt")?;
                LooptagMessage::create(pool, ws.id, &looptag, caller.actor(), &message)
                    .await
                    .map_err(|e| e.to_string())?;
                self.record(NewLooptagEvent {
                    task_id: task.id,
                    kind: LooptagEventKind::Told,
                    looptag_name: Some(&looptag),
                    actor_session_id: caller.actor(),
                    session_id: None,
                    detail: json!({"message": looptags::truncate(&message, 8 * 1024)}),
                })
                .await;
                if caller.session.is_none() {
                    // From frontmatter: no run of ours to wait for.
                    self.request_settle(ws.id);
                }
                Ok(json!({
                    "queued": true,
                    "delivery": "when your run ends and the main agent is idle, together with any other looptags' messages",
                }))
            }
            "stop_agent" => {
                let looptag = caller
                    .looptag
                    .clone()
                    .ok_or("only looptag agents can stop the main agent")?;
                let ws = caller.workspace.as_ref().ok_or("the card has no attempt")?;
                let main = self
                    .main_session(ws.id)
                    .await
                    .map_err(|e| e.to_string())?
                    .ok_or("the card has no main agent")?;
                let Some(run) =
                    ExecutionProcess::find_running_coding_agent_for_session(pool, main.id)
                        .await
                        .map_err(|e| e.to_string())?
                else {
                    return Ok(
                        json!({"stopped": false, "reason": "the main agent is not running"}),
                    );
                };
                self.looptags
                    .stopped_by_looptag
                    .lock()
                    .unwrap()
                    .insert(run.id);
                self.record(NewLooptagEvent {
                    task_id: task.id,
                    kind: LooptagEventKind::Stopped,
                    looptag_name: Some(&looptag),
                    actor_session_id: caller.actor(),
                    session_id: Some(main.id),
                    detail: json!({"execution_process_id": run.id, "reason": arg_str("reason")}),
                })
                .await;
                self.stop_execution(&run, ExecutionProcessStatus::Killed)
                    .await
                    .map_err(|e| e.to_string())?;
                Ok(json!({"stopped": true}))
            }
            other => Err(format!(
                "unknown tool `{other}`. Looptag tools: looptag_list, looptag_attach, looptag_detach, \
                 looptag_move, get_task, set_status_summary, get_session_log, get_diff, tell_agent, stop_agent"
            )),
        }
    }

    /// The attempt's changes against each repo's base branch, from git.
    async fn diff_summary(&self, workspace: &Workspace, max: usize) -> Result<Value, String> {
        let root = workspace
            .container_ref
            .as_ref()
            .map(PathBuf::from)
            .ok_or("the attempt has no worktree")?;
        let repos =
            WorkspaceRepo::find_repos_with_target_branch_for_workspace(&self.db.pool, workspace.id)
                .await
                .map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        let mut budget = max;
        for r in repos {
            let dir = root.join(&r.repo.name);
            let git = |args: Vec<String>| {
                let dir = dir.clone();
                async move {
                    let o = tokio::process::Command::new("git")
                        .args(&args)
                        .current_dir(&dir)
                        .output()
                        .await
                        .map_err(|e| e.to_string())?;
                    if !o.status.success() {
                        return Err(String::from_utf8_lossy(&o.stderr).trim().to_string());
                    }
                    Ok::<String, String>(String::from_utf8_lossy(&o.stdout).into_owned())
                }
            };
            let base = match git(vec![
                "merge-base".into(),
                "HEAD".into(),
                r.target_branch.clone(),
            ])
            .await
            {
                Ok(b) => b.trim().to_string(),
                Err(e) => {
                    out.push(json!({"repo": r.repo.name, "error": e}));
                    continue;
                }
            };
            let stat = git(vec!["diff".into(), "--stat".into(), base.clone()]).await?;
            let patch = git(vec!["diff".into(), base.clone()]).await?;
            let patch_text = looptags::truncate(&patch, budget);
            budget = budget.saturating_sub(patch_text.len());
            out.push(json!({
                "repo": r.repo.name,
                "target_branch": r.target_branch,
                "base_commit": base,
                "stat": stat,
                "patch": patch_text,
                "note": "Tracked files only: new files the agent hasn't added to git are not shown.",
            }));
        }
        Ok(json!({ "repos": out }))
    }
}

/// Whether a hook would start no agent: it has no prompt text.
fn hook_is_tools_only(def: &ParsedDefinition, hook: &Hook) -> bool {
    def.prompt_text(hook.prompt.as_ref()).trim().is_empty()
}

fn tool_label(call: &ToolCall) -> String {
    match &call.args {
        Value::Object(m) if !m.is_empty() => format!("{} {}", call.tool, Value::Object(m.clone())),
        _ => call.tool.clone(),
    }
}

fn pretty(v: &Value) -> String {
    serde_json::to_string_pretty(v).unwrap_or_else(|_| v.to_string())
}

/// Make `./script` (or `../x`) at the start of a gate command point into the
/// definition's directory, so scripts shipped with a looptag can be run
/// wherever the command runs.
pub fn rewrite_relative_command(cmd: &str, def_dir: &std::path::Path) -> String {
    let trimmed = cmd.trim_start();
    let first_end = trimmed.find(char::is_whitespace).unwrap_or(trimmed.len());
    let (first, rest) = trimmed.split_at(first_end);
    if first.starts_with("./") || first.starts_with("../") {
        let abs = def_dir.join(first);
        format!(
            "'{}'{}",
            abs.display().to_string().replace('\'', "'\\''"),
            rest
        )
    } else {
        cmd.to_string()
    }
}

/// `pid` and its ancestors, nearest first.
async fn ancestors(pid: u32) -> Vec<u32> {
    let mut out = vec![pid];
    let mut current = pid;
    for _ in 0..32 {
        let Some(parent) = parent_pid(current).await else {
            break;
        };
        if parent <= 1 || out.contains(&parent) {
            break;
        }
        out.push(parent);
        current = parent;
    }
    out
}

async fn parent_pid(pid: u32) -> Option<u32> {
    #[cfg(target_os = "linux")]
    {
        let stat = tokio::fs::read_to_string(format!("/proc/{pid}/stat"))
            .await
            .ok()?;
        // The command name is in parentheses and may contain spaces.
        let after = &stat[stat.rfind(')')? + 2..];
        return after.split_whitespace().nth(1)?.parse().ok();
    }
    #[allow(unreachable_code)]
    {
        let out = tokio::process::Command::new("ps")
            .args(["-o", "ppid=", "-p", &pid.to_string()])
            .output()
            .await
            .ok()?;
        String::from_utf8_lossy(&out.stdout).trim().parse().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_gate_commands_point_into_the_definition() {
        let dir = std::path::Path::new("/tmp/looptag-x");
        assert_eq!(
            rewrite_relative_command("./run-tests.sh --fast", dir),
            "'/tmp/looptag-x/./run-tests.sh' --fast"
        );
        assert_eq!(rewrite_relative_command("pnpm test", dir), "pnpm test");
    }

    #[tokio::test]
    async fn ancestors_include_this_process_parent() {
        let me = std::process::id();
        let chain = ancestors(me).await;
        assert_eq!(chain[0], me);
        if cfg!(unix) {
            assert!(chain.len() >= 2, "{chain:?}");
        }
    }
}
