//! Processes a coding agent started that LR can't otherwise see or stop.
//!
//! Agents run their tool commands in a session of their own, which takes them
//! out of the agent's process group. Killing that group — what Stop and the end
//! of a run do — leaves them running, and once the agent is gone they are
//! reparented away and nothing in LR knows they exist. A test run or a
//! `until …; do sleep 5; done` loop can then outlive its task indefinitely.
//!
//! The tracker polls the OS process table, remembers every process that left
//! an agent's group, follows their children, and keeps doing so after the
//! agent has exited. Processes are identified by pid *and* start time, so a
//! recycled pid is never mistaken for one we're tracking. Each tool call runs
//! in a session of its own, so processes are reported one session at a time.
//!
//! Ancestry is not enough on its own: a job started with `nohup … &` from a
//! shell that then exits is adopted by init within a second, long before the
//! next poll, and is no longer anyone's descendant. So every agent is also
//! started with [`EXECUTION_ID_ENV`] in its environment, which everything it
//! starts inherits; on Linux the tracker reads it back from
//! `/proc/<pid>/environ` to find such jobs wherever they ended up.
//!
//! How the agents lay out their processes is recorded, measured, in
//! `docs/design/agent-run-lifecycle.md`.

use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use chrono::{DateTime, Local, NaiveDateTime, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use ts_rs::TS;
use uuid::Uuid;

/// How often the process table is read while there is anything to watch.
const POLL_INTERVAL: Duration = Duration::from_secs(5);
/// Short-lived commands come and go between polls; only report what has been
/// around for a while, so the UI doesn't flicker on every `ls`.
const MIN_AGE_TO_REPORT: Duration = Duration::from_secs(10);
/// How long a stopped process gets to exit after SIGTERM before SIGKILL.
pub const STOP_GRACE: Duration = Duration::from_secs(30);
/// Set in every execution's environment to its execution process id.
pub const EXECUTION_ID_ENV: &str = "LR_EXECUTION_ID";

/// What the tracker asks the system about individual processes.
pub trait ProcLookups {
    /// The [`EXECUTION_ID_ENV`] a process was started with, if any.
    fn execution_id(&self, pid: i32) -> Option<Uuid>;
    /// What a Cursor command shell is running (see [`cursor_terminal_command`]).
    fn cursor_command(&self, pid: i32) -> Option<String>;
}

/// One row of the OS process table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcInfo {
    pub pid: i32,
    pub ppid: i32,
    pub pgid: i32,
    /// Session id.
    pub sid: i32,
    /// Start time as printed by `ps -o lstart`: part of the process's
    /// identity, and parsed for display by [`parse_lstart`].
    pub started: String,
    pub command: String,
}

impl ProcInfo {
    fn key(&self) -> ProcKey {
        ProcKey {
            pid: self.pid,
            started: self.started.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct ProcKey {
    pid: i32,
    started: String,
}

/// The processes of one agent tool call, reported under the command that
/// started them.
#[derive(Debug, Clone, Serialize, Deserialize, TS, PartialEq, Eq)]
pub struct BackgroundProcess {
    pub pid: i32,
    pub command: String,
    /// When the command started (RFC 3339), if the OS reported it.
    pub started_at: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, TS, PartialEq, Eq)]
pub struct BackgroundProcesses {
    pub processes: Vec<BackgroundProcess>,
    /// A stop is in progress for this workspace.
    pub stopping: bool,
}

#[derive(Debug, Clone)]
struct Agent {
    workspace_id: Uuid,
    pid: i32,
}

#[derive(Debug, Clone)]
struct Tracked {
    workspace_id: Uuid,
    execution_id: Option<Uuid>,
    root: ProcKey,
}

#[derive(Debug, Clone)]
struct Root {
    workspace_id: Uuid,
    execution_id: Option<Uuid>,
    command: String,
    /// `command` is what the agent actually ran, not a stand-in.
    command_known: bool,
    started_at: Option<DateTime<Utc>>,
    first_seen: Instant,
    /// The agent's own machinery rather than something it ran.
    machinery: bool,
}

/// Processes that agents keep outside their process group for the whole run,
/// as part of how they work rather than as something the user asked for. They
/// are tracked like everything else, so their children are followed, but they
/// are not jobs: not listed, not stopped, and they don't count as work in
/// progress.
fn is_agent_machinery(command: &str) -> bool {
    // Cursor (Grok agent-host): the shell host, and the runtime under it.
    (command.contains("stop_bound=") && command.contains("remove_after_exit="))
        || command.contains("/.grok/runtime/")
}

/// Cursor (Grok agent-host) runs each command as
/// `bash … read -r -d '' __cursor_command <&5 …`: the command itself arrives on
/// a file descriptor and never shows up in the process table.
fn is_cursor_command_shell(command: &str) -> bool {
    command.contains("__cursor_command")
}

/// Parse `ps -o lstart` (C locale, e.g. `Mon Dec 7 02:03:26 2026`) as local
/// time.
pub fn parse_lstart(started: &str) -> Option<DateTime<Utc>> {
    let naive = NaiveDateTime::parse_from_str(started, "%a %b %e %H:%M:%S %Y").ok()?;
    Local
        .from_local_datetime(&naive)
        .earliest()
        .map(|t| t.with_timezone(&Utc))
}

/// The topmost process of `chain` (a process followed by its ancestors) that
/// is still in the first one's session.
fn session_top<'a>(chain: &[&'a ProcInfo]) -> &'a ProcInfo {
    let sid = chain[0].sid;
    let mut top = chain[0];
    for p in &chain[1..] {
        if p.sid != sid {
            break;
        }
        top = p;
    }
    top
}

/// The bookkeeping, kept free of I/O so it can be tested against fabricated
/// process tables.
#[derive(Debug, Default)]
pub struct TrackerState {
    agents: HashMap<Uuid, Agent>,
    /// Every coding-agent execution ever registered: its workspace and the
    /// agent's process group. Kept after the agent exits, so a job it left
    /// behind can still be told apart from the agent itself.
    known: HashMap<Uuid, (Uuid, i32)>,
    /// Processes already checked for an execution id and found without one
    /// that belongs to an agent, so their environment is read only once.
    untagged: HashSet<ProcKey>,
    tracked: HashMap<ProcKey, Tracked>,
    roots: HashMap<ProcKey, Root>,
}

impl TrackerState {
    pub fn register_agent(&mut self, execution_id: Uuid, workspace_id: Uuid, pid: i32) {
        self.agents
            .insert(execution_id, Agent { workspace_id, pid });
        // Agents are spawned as group leaders, so the pid is the group id.
        self.known.insert(execution_id, (workspace_id, pid));
    }

    pub fn unregister_agent(&mut self, execution_id: &Uuid) {
        self.agents.remove(execution_id);
    }

    /// The running agent whose process (and process group) is `pid`.
    pub fn agent_by_pid(&self, pid: i32) -> Option<Uuid> {
        self.agents
            .iter()
            .find(|(_, agent)| agent.pid == pid)
            .map(|(id, _)| *id)
    }

    fn is_idle(&self) -> bool {
        self.agents.is_empty() && self.tracked.is_empty()
    }

    /// Fold a fresh process table into the state: forget what has exited,
    /// pick up anything that has left an agent's process group, and follow the
    /// children of everything already tracked.
    ///
    pub fn observe(&mut self, procs: &[ProcInfo], now: Instant, lookups: &dyn ProcLookups) {
        let alive: HashSet<ProcKey> = procs.iter().map(ProcInfo::key).collect();
        self.tracked.retain(|k, _| alive.contains(k));
        self.untagged.retain(|k| alive.contains(k));

        let by_pid: HashMap<i32, &ProcInfo> = procs.iter().map(|p| (p.pid, p)).collect();
        let agents: HashMap<i32, (i32, Uuid, Uuid)> = self
            .agents
            .iter()
            .filter_map(|(exec, a)| {
                by_pid
                    .get(&a.pid)
                    .map(|p| (a.pid, (p.pgid, a.workspace_id, *exec)))
            })
            .collect();

        // Parents before children, so a child of a process first seen in this
        // same table joins that process's group rather than starting its own.
        let mut ordered: Vec<&ProcInfo> = procs.iter().collect();
        ordered.sort_by_key(|p| depth(p, &by_pid));
        for proc in ordered {
            let key = proc.key();
            if self.tracked.contains_key(&key) {
                continue;
            }
            let tracked = self
                .classify(proc, &by_pid, &agents)
                .or_else(|| self.classify_by_tag(proc, &by_pid, lookups));
            if let Some(tracked) = tracked {
                self.roots.entry(tracked.root.clone()).or_insert_with(|| {
                    let root = by_pid.get(&tracked.root.pid).copied().unwrap_or(proc);
                    Root {
                        workspace_id: tracked.workspace_id,
                        execution_id: tracked.execution_id,
                        command: root.command.clone(),
                        command_known: !is_cursor_command_shell(&root.command),
                        started_at: parse_lstart(&root.started),
                        first_seen: now,
                        machinery: is_agent_machinery(&root.command),
                    }
                });
                self.tracked.insert(key, tracked);
            }
        }

        let live_roots: HashSet<&ProcKey> = self.tracked.values().map(|t| &t.root).collect();
        self.roots.retain(|k, _| live_roots.contains(k));

        // Name the commands that the process table doesn't show: what the
        // agent recorded if it did, otherwise the command's own child.
        for (key, root) in self.roots.iter_mut().filter(|(_, r)| !r.command_known) {
            if let Some(command) = lookups.cursor_command(key.pid) {
                root.command = command;
                root.command_known = true;
            } else if let Some(child) = procs.iter().find(|p| p.ppid == key.pid) {
                root.command = child.command.clone();
            }
        }
    }

    /// Decide whether `proc` should be tracked, by walking up its ancestry.
    fn classify(
        &self,
        proc: &ProcInfo,
        by_pid: &HashMap<i32, &ProcInfo>,
        agents: &HashMap<i32, (i32, Uuid, Uuid)>,
    ) -> Option<Tracked> {
        // `chain[0]` is `proc`, followed by its parent, grandparent, ...
        let mut chain: Vec<&ProcInfo> = vec![proc];
        let mut current = proc;
        while let Some(parent) = by_pid.get(&current.ppid) {
            if let Some(t) = self.tracked.get(&parent.key()) {
                // Below a tracked process: part of the same tool call while in
                // its session, a tool call of its own once in a new one.
                let root = if parent.sid == proc.sid {
                    t.root.clone()
                } else {
                    session_top(&chain).key()
                };
                return Some(Tracked {
                    workspace_id: t.workspace_id,
                    execution_id: t.execution_id,
                    root,
                });
            }
            if let Some(&(agent_pgid, workspace_id, execution_id)) = agents.get(&parent.pid) {
                // Below an agent: only what left its process group.
                if chain.iter().all(|p| p.pgid == agent_pgid) {
                    return None;
                }
                return Some(Tracked {
                    workspace_id,
                    execution_id: Some(execution_id),
                    root: session_top(&chain).key(),
                });
            }
            if chain.len() > 64 || parent.pid <= 1 {
                return None;
            }
            chain.push(parent);
            current = parent;
        }
        None
    }

    /// Claim a process the ancestry walk didn't, by the execution id it was
    /// started with: a job that has been adopted by init, or that was started
    /// while LR wasn't looking. While the agent runs, anything in its process
    /// group is the agent itself (it, its wrappers, its MCP servers), not a
    /// job; once it has exited, whatever is left in that group was left behind.
    fn classify_by_tag(
        &mut self,
        proc: &ProcInfo,
        by_pid: &HashMap<i32, &ProcInfo>,
        lookups: &dyn ProcLookups,
    ) -> Option<Tracked> {
        let key = proc.key();
        if self.untagged.contains(&key) {
            return None;
        }
        let Some((execution_id, (workspace_id, agent_pgid))) = lookups
            .execution_id(proc.pid)
            .and_then(|exec| self.known.get(&exec).map(|&known| (exec, known)))
        else {
            self.untagged.insert(key);
            return None;
        };
        let agent_alive = self
            .agents
            .get(&execution_id)
            .is_some_and(|a| by_pid.contains_key(&a.pid));
        if agent_alive && proc.pgid == agent_pgid {
            return None; // part of the agent; checked again once it exits
        }
        let mut chain = vec![proc];
        let mut current = proc;
        while let Some(parent) = by_pid.get(&current.ppid) {
            if parent.pid <= 1 || chain.len() > 64 {
                break;
            }
            chain.push(parent);
            current = parent;
        }
        Some(Tracked {
            workspace_id,
            execution_id: Some(execution_id),
            root: session_top(&chain).key(),
        })
    }

    /// What to show for a workspace: one entry per agent tool call that still
    /// has a process running, oldest first.
    pub fn list(&self, workspace_id: Uuid, now: Instant) -> Vec<BackgroundProcess> {
        let mut roots: Vec<(&ProcKey, &Root)> = self
            .roots
            .iter()
            .filter(|(_, r)| {
                r.workspace_id == workspace_id
                    && !r.machinery
                    && now.saturating_duration_since(r.first_seen) >= MIN_AGE_TO_REPORT
            })
            .collect();
        roots.sort_by_key(|(k, r)| (r.started_at, r.first_seen, k.pid));
        roots
            .into_iter()
            .map(|(k, r)| BackgroundProcess {
                pid: k.pid,
                command: r.command.clone(),
                started_at: r.started_at.map(|t| t.to_rfc3339()),
            })
            .collect()
    }

    /// Whether anything an execution's agent ran is still running — however
    /// briefly, and whether or not the agent is still waiting on it.
    pub fn has_jobs(&self, execution_id: Uuid) -> bool {
        self.roots
            .values()
            .any(|r| !r.machinery && r.execution_id == Some(execution_id))
    }

    /// Every tracked pid belonging to a workspace's jobs.
    fn pids(&self, workspace_id: Uuid) -> Vec<i32> {
        self.tracked
            .iter()
            .filter(|(_, t)| {
                t.workspace_id == workspace_id
                    && self.roots.get(&t.root).is_some_and(|r| !r.machinery)
            })
            .map(|(k, _)| k.pid)
            .collect()
    }
}

/// How many ancestors `proc` has in the table (capped).
fn depth(proc: &ProcInfo, by_pid: &HashMap<i32, &ProcInfo>) -> usize {
    let mut depth = 0;
    let mut current = proc;
    while let Some(parent) = by_pid.get(&current.ppid) {
        depth += 1;
        if depth > 64 || parent.pid == current.pid {
            break;
        }
        current = parent;
    }
    depth
}

/// Parse `ps -A -ww -o pid= -o ppid= -o pgid= -o stat= -o lstart= -o args=`.
///
/// `lstart` is always five whitespace-separated fields
/// (`Mon Dec  7 02:03:26 2026`) under the C locale, so the command is
/// everything after them. Runs of spaces inside the command are collapsed,
/// which is fine for display. Zombies have already exited and are skipped.
/// `ps` has no portable session column, so `sid` is left as the process group
/// here and filled in by the caller.
pub fn parse_ps(output: &str) -> Vec<ProcInfo> {
    output
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let pid = fields.next()?.parse().ok()?;
            let ppid = fields.next()?.parse().ok()?;
            let pgid = fields.next()?.parse().ok()?;
            if fields.next()?.starts_with('Z') {
                return None;
            }
            let started: Vec<&str> = fields.by_ref().take(5).collect();
            if started.len() != 5 {
                return None;
            }
            let command = fields.collect::<Vec<_>>().join(" ");
            Some(ProcInfo {
                pid,
                ppid,
                pgid,
                sid: pgid,
                started: started.join(" "),
                command,
            })
        })
        .collect()
}

#[cfg(unix)]
async fn read_process_table() -> std::io::Result<Vec<ProcInfo>> {
    use nix::unistd::{Pid, getsid};

    let output = tokio::process::Command::new("ps")
        .args([
            "-A", "-ww", "-o", "pid=", "-o", "ppid=", "-o", "pgid=", "-o", "stat=", "-o",
            "lstart=", "-o", "args=",
        ])
        .env("LC_ALL", "C")
        .kill_on_drop(true)
        .output()
        .await?;
    if !output.status.success() {
        return Err(std::io::Error::other(format!(
            "ps exited with {}",
            output.status
        )));
    }
    let mut procs = parse_ps(&String::from_utf8_lossy(&output.stdout));
    for proc in &mut procs {
        if let Ok(sid) = getsid(Some(Pid::from_raw(proc.pid))) {
            proc.sid = sid.as_raw();
        }
    }
    Ok(procs)
}

#[cfg(not(unix))]
async fn read_process_table() -> std::io::Result<Vec<ProcInfo>> {
    Ok(Vec::new())
}

/// [`ProcLookups`] against the running system.
struct SystemLookups;

impl ProcLookups for SystemLookups {
    fn execution_id(&self, pid: i32) -> Option<Uuid> {
        // Only processes of the same user are readable, which are the only ones
        // an agent can have started.
        let environ = std::fs::read(format!("/proc/{pid}/environ")).ok()?;
        execution_id_from_environ(&environ)
    }

    fn cursor_command(&self, pid: i32) -> Option<String> {
        cursor_terminal_command(pid)
    }
}

/// [`EXECUTION_ID_ENV`] from the NUL-separated contents of `/proc/<pid>/environ`.
fn execution_id_from_environ(environ: &[u8]) -> Option<Uuid> {
    let prefix = format!("{EXECUTION_ID_ENV}=");
    environ
        .split(|&b| b == 0)
        .find_map(|var| var.strip_prefix(prefix.as_bytes()))
        .and_then(|value| std::str::from_utf8(value).ok())
        .and_then(|value| Uuid::parse_str(value).ok())
}

/// The command a Cursor (Grok agent-host) shell with this pid is running,
/// from the record the agent keeps of each background command:
/// `~/.grok/agent-host/projects/<cwd-slug>/terminals/<id>.txt`, whose header
/// has `pid: …` and `command: "…"`. Foreground commands have no record.
fn cursor_terminal_command(pid: i32) -> Option<String> {
    let projects = dirs::home_dir()?.join(".grok/agent-host/projects");
    for project in std::fs::read_dir(projects).ok()?.flatten() {
        let Ok(terminals) = std::fs::read_dir(project.path().join("terminals")) else {
            continue;
        };
        for record in terminals.flatten() {
            if let Some(command) = terminal_record_command(&record.path(), pid) {
                return Some(command);
            }
        }
    }
    None
}

/// The `command` of a Cursor terminal record, if the record is for `pid`.
fn terminal_record_command(path: &Path, pid: i32) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    parse_terminal_record(&text, pid)
}

fn parse_terminal_record(text: &str, pid: i32) -> Option<String> {
    // Only the header, between the first two `---` lines.
    let header = text
        .lines()
        .skip_while(|l| l.trim() != "---")
        .skip(1)
        .take_while(|l| l.trim() != "---");
    let mut matches_pid = false;
    let mut command = None;
    for line in header {
        if let Some(value) = line.strip_prefix("pid:") {
            matches_pid = value.trim().parse::<i32>().ok() == Some(pid);
        } else if let Some(value) = line.strip_prefix("command:") {
            let value = value.trim();
            command = serde_json::from_str::<String>(value)
                .ok()
                .or_else(|| Some(value.to_string()));
        }
    }
    if matches_pid { command } else { None }
}

#[cfg(unix)]
fn signal_all(pids: &[i32], signal: nix::sys::signal::Signal) {
    use nix::{sys::signal::kill, unistd::Pid};
    for &pid in pids {
        if let Err(e) = kill(Pid::from_raw(pid), signal)
            && e != nix::errno::Errno::ESRCH
        {
            tracing::warn!("Failed to send {signal:?} to background process {pid}: {e}");
        }
    }
}

/// Shared, polling front end to [`TrackerState`].
#[derive(Default)]
pub struct BackgroundProcessTracker {
    state: Mutex<TrackerState>,
    stopping: Mutex<HashSet<Uuid>>,
}

impl BackgroundProcessTracker {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Poll the process table for as long as the tracker exists.
    pub fn spawn_poller(self: &Arc<Self>) {
        let weak = Arc::downgrade(self);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(POLL_INTERVAL).await;
                let Some(tracker) = weak.upgrade() else {
                    return;
                };
                if !tracker.state.lock().unwrap().is_idle() {
                    tracker.scan().await;
                }
            }
        });
    }

    pub fn register_agent(&self, execution_id: Uuid, workspace_id: Uuid, pid: i32) {
        self.state
            .lock()
            .unwrap()
            .register_agent(execution_id, workspace_id, pid);
    }

    /// Forget the agent itself. Whatever it started stays tracked.
    pub fn unregister_agent(&self, execution_id: &Uuid) {
        self.state.lock().unwrap().unregister_agent(execution_id);
    }

    /// The execution of the running agent whose pid (which is also its process
    /// group id: agents are spawned as group leaders) is `pid`.
    pub fn agent_by_pid(&self, pid: i32) -> Option<Uuid> {
        self.state.lock().unwrap().agent_by_pid(pid)
    }

    /// Read the process table now. Call before tearing an agent down, so that
    /// anything it started since the last poll is caught while it is still a
    /// visible descendant.
    pub async fn scan(&self) {
        match read_process_table().await {
            Ok(procs) => self
                .state
                .lock()
                .unwrap()
                .observe(&procs, Instant::now(), &SystemLookups),
            Err(e) => tracing::warn!("Failed to read the process table: {e}"),
        }
    }

    pub fn list(&self, workspace_id: Uuid) -> BackgroundProcesses {
        BackgroundProcesses {
            processes: self
                .state
                .lock()
                .unwrap()
                .list(workspace_id, Instant::now()),
            stopping: self.stopping.lock().unwrap().contains(&workspace_id),
        }
    }

    /// See [`TrackerState::has_jobs`]. As of the last poll.
    pub fn has_jobs(&self, execution_id: Uuid) -> bool {
        self.state.lock().unwrap().has_jobs(execution_id)
    }

    /// Stop everything tracked for a workspace: SIGTERM, then SIGKILL whatever
    /// is still running after [`STOP_GRACE`]. Processes that appear meanwhile
    /// (a shell starting its next command) get the same treatment.
    pub async fn stop(&self, workspace_id: Uuid) {
        if !self.stopping.lock().unwrap().insert(workspace_id) {
            return; // already stopping
        }
        self.run_stop(workspace_id).await;
    }

    /// Like [`Self::stop`], but returns at once. The workspace reports
    /// `stopping` from the moment this returns.
    pub fn stop_in_background(self: &Arc<Self>, workspace_id: Uuid) {
        if !self.stopping.lock().unwrap().insert(workspace_id) {
            return;
        }
        let tracker = self.clone();
        tokio::spawn(async move { tracker.run_stop(workspace_id).await });
    }

    async fn run_stop(&self, workspace_id: Uuid) {
        self.scan().await;

        #[cfg(unix)]
        {
            use nix::sys::signal::Signal;

            let deadline = Instant::now() + STOP_GRACE;
            let mut signalled: HashSet<i32> = HashSet::new();
            loop {
                let pids = self.state.lock().unwrap().pids(workspace_id);
                if pids.is_empty() {
                    break;
                }
                let fresh: Vec<i32> = pids
                    .iter()
                    .copied()
                    .filter(|p| !signalled.contains(p))
                    .collect();
                signal_all(&fresh, Signal::SIGTERM);
                signalled.extend(fresh);

                if Instant::now() >= deadline {
                    tracing::info!(
                        "Background processes {pids:?} outlived SIGTERM by {STOP_GRACE:?}; killing"
                    );
                    signal_all(&pids, Signal::SIGKILL);
                    tokio::time::sleep(Duration::from_millis(500)).await;
                    self.scan().await;
                    break;
                }
                tokio::time::sleep(Duration::from_secs(1)).await;
                self.scan().await;
            }
        }

        self.stopping.lock().unwrap().remove(&workspace_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(pid: i32, ppid: i32, pgid: i32, sid: i32, command: &str) -> ProcInfo {
        ProcInfo {
            pid,
            ppid,
            pgid,
            sid,
            started: format!("start-{pid}"),
            command: command.to_string(),
        }
    }

    const WS: Uuid = Uuid::from_u128(1);
    const EXEC: Uuid = Uuid::from_u128(2);

    /// Lookups for fabricated process tables.
    #[derive(Default)]
    struct Fake {
        tags: HashMap<i32, Uuid>,
        records: HashMap<i32, String>,
    }

    impl ProcLookups for Fake {
        fn execution_id(&self, pid: i32) -> Option<Uuid> {
            self.tags.get(&pid).copied()
        }
        fn cursor_command(&self, pid: i32) -> Option<String> {
            self.records.get(&pid).cloned()
        }
    }

    fn no_records() -> Fake {
        Fake::default()
    }

    fn later(t: Instant) -> Instant {
        t + MIN_AGE_TO_REPORT
    }

    fn sorted(mut v: Vec<i32>) -> Vec<i32> {
        v.sort();
        v
    }

    /// The process tree Claude Code produces (from `ps` on a live run): npm ->
    /// sh -> claude, an MCP server in the agent's group, and a Bash tool call
    /// in a session of its own, with a pipeline in a group of its own inside
    /// it.
    fn claude_tree() -> Vec<ProcInfo> {
        vec![
            p(1, 0, 1, 1, "init"),
            p(100, 1, 100, 100, "lr-server"),
            p(200, 100, 200, 100, "npm exec claude-code"),
            p(201, 200, 200, 100, "sh -c claude"),
            p(202, 201, 200, 100, "claude -p"),
            p(203, 202, 200, 100, "mcp_task_server"),
            p(
                300,
                202,
                300,
                300,
                "/bin/bash -c source snap.sh && eval 'make e2e'",
            ),
            p(
                301,
                300,
                301,
                300,
                "/bin/bash -c source snap.sh && eval 'make e2e'",
            ),
            p(302, 301, 301, 300, "make e2e"),
        ]
    }

    /// The process tree Cursor (Grok agent-host 2.0.15) produces, measured:
    /// a shell host in its own session for the whole run, the runtime under
    /// it, and each command in a session of its own under the runtime.
    fn cursor_tree() -> Vec<ProcInfo> {
        vec![
            p(1, 0, 1, 1, "init"),
            p(100, 1, 100, 100, "lr-server"),
            p(
                200,
                100,
                200,
                100,
                "cursor-agent -p --output-format=stream-json",
            ),
            p(
                201,
                200,
                201,
                201,
                "/bin/sh -c socket=$1 remove_after_exit=$2 stop_bound=$3 shift 3",
            ),
            p(
                202,
                201,
                201,
                201,
                "/home/u/.grok/runtime/abc/node/bin/node --use-system-ca",
            ),
            p(
                203,
                201,
                201,
                201,
                "/bin/sh -c command -p cat || exit command -p sleep \"$stop_bound\"",
            ),
            p(
                300,
                202,
                300,
                300,
                "/bin/bash -O extglob -c IFS= builtin read -r -d '' __cursor_command <&5",
            ),
            p(301, 300, 300, 300, "python train.py --epochs 100"),
        ]
    }

    #[test]
    fn claude_tracks_the_tool_call_but_not_the_agent_or_its_mcp_server() {
        let mut s = TrackerState::default();
        s.register_agent(EXEC, WS, 200);
        let t0 = Instant::now();
        s.observe(&claude_tree(), t0, &no_records());

        assert_eq!(sorted(s.pids(WS)), vec![300, 301, 302]);
        let listed = s.list(WS, later(t0));
        assert_eq!(listed.len(), 1, "one tool call, one entry: {listed:?}");
        assert_eq!(listed[0].pid, 300);
        assert!(s.has_jobs(EXEC));
    }

    #[test]
    fn cursor_lists_its_command_not_its_shell_host() {
        let mut s = TrackerState::default();
        s.register_agent(EXEC, WS, 200);
        let t0 = Instant::now();
        s.observe(&cursor_tree(), t0, &no_records());

        let listed = s.list(WS, later(t0));
        assert_eq!(listed.len(), 1, "{listed:?}");
        assert_eq!(listed[0].pid, 300);
        // No record for it (a foreground command): named after its child.
        assert_eq!(listed[0].command, "python train.py --epochs 100");
        // Stop must not touch the shell host or runtime.
        assert_eq!(sorted(s.pids(WS)), vec![300, 301]);
        assert!(s.has_jobs(EXEC));
    }

    #[test]
    fn cursor_takes_the_exact_command_from_its_terminal_record() {
        let mut s = TrackerState::default();
        s.register_agent(EXEC, WS, 200);
        let t0 = Instant::now();
        let record = Fake {
            records: HashMap::from([(
                300,
                "python train.py --epochs 100 && echo done".to_string(),
            )]),
            ..Default::default()
        };
        s.observe(&cursor_tree(), t0, &record);
        assert_eq!(
            s.list(WS, later(t0))[0].command,
            "python train.py --epochs 100 && echo done"
        );
    }

    #[test]
    fn cursor_with_nothing_running_has_no_jobs() {
        let mut s = TrackerState::default();
        s.register_agent(EXEC, WS, 200);
        let t0 = Instant::now();
        let idle: Vec<ProcInfo> = cursor_tree().into_iter().filter(|p| p.pid < 300).collect();
        s.observe(&idle, t0, &no_records());

        assert!(s.list(WS, later(t0)).is_empty());
        assert!(!s.has_jobs(EXEC), "the shell host is not a job");
        assert!(s.pids(WS).is_empty());
    }

    /// What OpenCode did when asked to background a job (measured): the tool
    /// call's shell ran `nohup … &` and exited, and the job was adopted by init
    /// before LR's next poll — no longer a descendant of the agent at all.
    #[test]
    fn a_job_adopted_by_init_is_found_by_its_execution_id() {
        let mut s = TrackerState::default();
        s.register_agent(EXEC, WS, 200);
        let tree = vec![
            p(1, 0, 1, 1, "init"),
            p(100, 1, 100, 100, "lr-server"),
            p(200, 100, 200, 100, "npm exec opencode-ai serve"),
            p(201, 200, 200, 100, "opencode serve"),
            p(202, 201, 200, 100, "mcp_task_server"),
            p(500, 1, 500, 500, "sh -c sleep 90; echo done"),
            p(501, 500, 500, 500, "sleep 90"),
            p(600, 100, 600, 600, "npm run dev"),
        ];
        let lookups = Fake {
            // Everything the agent started carries its id: the agent's own
            // processes too. The dev server belongs to another execution.
            tags: HashMap::from([
                (200, EXEC),
                (201, EXEC),
                (202, EXEC),
                (500, EXEC),
                (501, EXEC),
                (600, Uuid::from_u128(9)),
            ]),
            ..Default::default()
        };
        let t0 = Instant::now();
        s.observe(&tree, t0, &lookups);

        assert_eq!(sorted(s.pids(WS)), vec![500, 501]);
        let listed = s.list(WS, later(t0));
        assert_eq!(listed.len(), 1, "{listed:?}");
        assert_eq!(listed[0].command, "sh -c sleep 90; echo done");
        assert!(s.has_jobs(EXEC));

        // Still credited to the run after the agent itself is gone.
        s.unregister_agent(&EXEC);
        let after: Vec<ProcInfo> = tree
            .into_iter()
            .filter(|p| p.pid == 1 || p.pid >= 500)
            .collect();
        s.observe(&after, later(t0), &lookups);
        assert!(s.has_jobs(EXEC));
    }

    #[test]
    fn reads_each_environment_only_once() {
        use std::cell::Cell;

        struct Counting(Cell<usize>);
        impl ProcLookups for Counting {
            fn execution_id(&self, _: i32) -> Option<Uuid> {
                self.0.set(self.0.get() + 1);
                None
            }
            fn cursor_command(&self, _: i32) -> Option<String> {
                None
            }
        }

        let mut s = TrackerState::default();
        s.register_agent(EXEC, WS, 200);
        let lookups = Counting(Cell::new(0));
        let t0 = Instant::now();
        s.observe(&claude_tree(), t0, &lookups);
        let first = lookups.0.get();
        s.observe(&claude_tree(), t0, &lookups);
        assert_eq!(
            lookups.0.get(),
            first,
            "environments re-read on the next poll"
        );
    }

    #[test]
    fn reads_the_execution_id_from_an_environ_file() {
        let id = Uuid::from_u128(42);
        let environ = format!("HOME=/home/u\0LR_EXECUTION_ID={id}\0PATH=/bin\0");
        assert_eq!(execution_id_from_environ(environ.as_bytes()), Some(id));
        assert_eq!(
            execution_id_from_environ(b"HOME=/x\0LR_EXECUTION_IDX=1\0"),
            None
        );
        assert_eq!(
            execution_id_from_environ(b"LR_EXECUTION_ID=not-a-uuid\0"),
            None
        );
    }

    #[test]
    fn keeps_tracking_after_the_agent_exits_and_its_jobs_are_reparented() {
        let mut s = TrackerState::default();
        s.register_agent(EXEC, WS, 200);
        let t0 = Instant::now();
        s.observe(&claude_tree(), t0, &no_records());
        s.unregister_agent(&EXEC);

        // Agent gone; the job's shell is now a child of init and has started
        // a new command.
        let after = vec![
            p(1, 0, 1, 1, "init"),
            p(
                300,
                1,
                300,
                300,
                "/bin/bash -c source snap.sh && eval 'make e2e'",
            ),
            p(
                301,
                300,
                301,
                300,
                "/bin/bash -c source snap.sh && eval 'make e2e'",
            ),
            p(400, 301, 301, 300, "cargo test"),
        ];
        s.observe(&after, later(t0), &no_records());

        assert_eq!(sorted(s.pids(WS)), vec![300, 301, 400]);
        assert_eq!(s.list(WS, later(t0)).len(), 1);
        assert!(s.has_jobs(EXEC));
    }

    #[test]
    fn forgets_processes_that_exit_and_ignores_a_recycled_pid() {
        let mut s = TrackerState::default();
        s.register_agent(EXEC, WS, 200);
        let t0 = Instant::now();
        s.observe(&claude_tree(), t0, &no_records());
        s.unregister_agent(&EXEC);

        // Everything exited; pid 300 has been reused by something unrelated.
        let mut recycled = p(300, 1, 300, 300, "unrelated");
        recycled.started = "a different time".to_string();
        s.observe(&[p(1, 0, 1, 1, "init"), recycled], later(t0), &no_records());

        assert!(s.pids(WS).is_empty());
        assert!(s.list(WS, later(t0)).is_empty());
        assert!(!s.has_jobs(EXEC));
        assert!(s.is_idle());
    }

    #[test]
    fn does_not_report_short_lived_commands() {
        let mut s = TrackerState::default();
        s.register_agent(EXEC, WS, 200);
        let t0 = Instant::now();
        s.observe(&claude_tree(), t0, &no_records());
        assert!(s.list(WS, t0 + Duration::from_secs(5)).is_empty());
        // ...but they still count as work in progress.
        assert!(s.has_jobs(EXEC));
    }

    #[test]
    fn keeps_workspaces_apart() {
        let other = Uuid::from_u128(3);
        let mut s = TrackerState::default();
        s.register_agent(EXEC, WS, 200);
        let t0 = Instant::now();
        s.observe(&claude_tree(), t0, &no_records());
        assert!(s.list(other, later(t0)).is_empty());
        assert!(s.pids(other).is_empty());
        assert!(!s.has_jobs(Uuid::from_u128(4)));
    }

    #[test]
    fn reports_when_each_command_started() {
        let mut tree = claude_tree();
        for proc in &mut tree {
            proc.started = "Tue Dec 8 09:15:00 2026".to_string();
        }
        tree[6].started = "Mon Dec 7 02:03:26 2026".to_string();
        let mut s = TrackerState::default();
        s.register_agent(EXEC, WS, 200);
        let t0 = Instant::now();
        s.observe(&tree, t0, &no_records());
        let expected = parse_lstart("Mon Dec 7 02:03:26 2026")
            .unwrap()
            .to_rfc3339();
        assert_eq!(s.list(WS, later(t0))[0].started_at, Some(expected));
    }

    #[test]
    fn parses_lstart() {
        let t = parse_lstart("Mon Dec 7 02:03:26 2026").expect("parses");
        let local = t.with_timezone(&Local);
        assert_eq!(
            local.format("%Y-%m-%d %H:%M:%S").to_string(),
            "2026-12-07 02:03:26"
        );
        assert!(parse_lstart("garbage").is_none());
    }

    #[test]
    fn parses_ps_output() {
        let out = "    1     0     1 Ss   Mon Dec  7 02:03:26 2026 /sbin/init splash\n\
                   43791 43576 43791 S    Sun Dec  6 13:15:01 2026 /bin/bash -c   until ! pgrep x; do sleep 5; done\n\
                   43800 43791 43791 Z    Sun Dec  6 13:15:02 2026 [sleep] <defunct>\n\
                   garbage line\n";
        let procs = parse_ps(out);
        assert_eq!(procs.len(), 2);
        assert_eq!(procs[0].started, "Mon Dec 7 02:03:26 2026");
        assert_eq!(procs[0].command, "/sbin/init splash");
        assert_eq!(procs[1].pid, 43791);
        assert_eq!(procs[1].ppid, 43576);
        assert_eq!(procs[1].pgid, 43791);
        assert_eq!(
            procs[1].command,
            "/bin/bash -c until ! pgrep x; do sleep 5; done"
        );
    }

    /// Verbatim header of a record written by Cursor (Grok agent-host 2.0.15).
    #[test]
    fn reads_the_command_from_a_cursor_terminal_record() {
        let record = "---\npid: 2248588\ncwd: \"/tmp/repo\"\ncommand: \"sleep 100; echo \\\"done\\\"\"\ntitle: \"Start background sleep job\"\nstatus: running\nstarted_at: 2026-12-11T01:59:14.344Z\nrunning_for_ms: 100049   \n---\nsome output with pid: 1 in it\n";
        assert_eq!(
            parse_terminal_record(record, 2248588),
            Some("sleep 100; echo \"done\"".to_string())
        );
        assert_eq!(parse_terminal_record(record, 1), None);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn reads_the_real_process_table() {
        let procs = read_process_table().await.expect("ps should run");
        let me = std::process::id() as i32;
        let mine = procs.iter().find(|p| p.pid == me).expect("own pid missing");
        let sid = nix::unistd::getsid(None).unwrap().as_raw();
        assert_eq!(mine.sid, sid, "session id filled in");
        assert!(parse_lstart(&mine.started).is_some(), "start time parses");
    }

    /// End to end against real processes: a "tool call" that leaves the
    /// agent's group is found, survives the agent, and is stopped by SIGTERM.
    #[cfg(unix)]
    #[tokio::test]
    async fn stops_a_real_escaped_process() {
        use command_group::AsyncCommandGroup;

        // The "agent": a group leader that starts a job in its own session.
        let mut agent = tokio::process::Command::new("sh")
            .args(["-c", "setsid sleep 300 & sleep 300"])
            .group_spawn()
            .expect("spawn agent");
        let agent_pid = agent.inner().id().unwrap() as i32;

        let tracker = BackgroundProcessTracker::new();
        tracker.register_agent(EXEC, WS, agent_pid);
        let mut found = Vec::new();
        for _ in 0..50 {
            tokio::time::sleep(Duration::from_millis(100)).await;
            tracker.scan().await;
            found = tracker.state.lock().unwrap().pids(WS);
            if !found.is_empty() {
                break;
            }
        }
        assert_eq!(found.len(), 1, "escaped sleep should be tracked");
        assert!(tracker.has_jobs(EXEC));

        // Kill the agent the way LR does; the job survives it.
        agent.kill().await.unwrap();
        let _ = agent.wait().await;
        tracker.unregister_agent(&EXEC);
        tracker.scan().await;
        assert_eq!(tracker.state.lock().unwrap().pids(WS), found);

        tracker.stop(WS).await;
        assert!(tracker.state.lock().unwrap().pids(WS).is_empty());
        assert!(!tracker.has_jobs(EXEC));
        assert!(!tracker.list(WS).stopping);
    }

    /// End to end against real processes, the way OpenCode backgrounds a job:
    /// the agent runs `nohup … &` and exits, the job is adopted by whatever
    /// reaps orphans, and only its environment still says where it came from.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn finds_and_stops_a_real_daemonized_job() {
        use command_group::AsyncCommandGroup;

        let exec = Uuid::new_v4();
        let mut agent = tokio::process::Command::new("sh")
            .args(["-c", "nohup sleep 300 >/dev/null 2>&1 & exit 0"])
            .env(EXECUTION_ID_ENV, exec.to_string())
            .group_spawn()
            .expect("spawn agent");
        let tracker = BackgroundProcessTracker::new();
        tracker.register_agent(exec, WS, agent.inner().id().unwrap() as i32);
        // The agent is gone before LR ever looks.
        agent.wait().await.unwrap();
        tokio::time::sleep(Duration::from_millis(200)).await;
        tracker.scan().await;

        let pids = tracker.state.lock().unwrap().pids(WS);
        assert_eq!(
            pids.len(),
            1,
            "the orphaned sleep should be found: {pids:?}"
        );
        let listed = tracker
            .state
            .lock()
            .unwrap()
            .list(WS, Instant::now() + MIN_AGE_TO_REPORT);
        assert_eq!(listed[0].command, "sleep 300");
        assert!(tracker.has_jobs(exec));

        tracker.stop(WS).await;
        assert!(tracker.state.lock().unwrap().pids(WS).is_empty());
    }

    /// Against the real Cursor CLI, run the way LR runs it. Needs
    /// `cursor-agent` installed and signed in, and spends a small request:
    /// `cargo test -p utils --lib live_cursor -- --ignored --nocapture`
    #[cfg(unix)]
    #[tokio::test]
    #[ignore]
    async fn live_cursor_background_job_is_listed_by_its_command() {
        use command_group::AsyncCommandGroup;
        use tokio::io::AsyncWriteExt;

        let repo = std::env::temp_dir().join(format!("lr-live-cursor-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&repo).unwrap();
        std::process::Command::new("git")
            .arg("init")
            .arg("-q")
            .current_dir(&repo)
            .status()
            .unwrap();

        let mut agent = tokio::process::Command::new("cursor-agent")
            .args([
                "-p",
                "--output-format=stream-json",
                "--force",
                "--stream-partial-output",
            ])
            .current_dir(&repo)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .group_spawn()
            .expect("cursor-agent installed");
        let mut stdin = agent.inner().stdin.take().unwrap();
        stdin
            .write_all(b"Start this exact shell command as a background job: sleep 45; echo live-done. Do not wait for it. Reply with only STARTED.")
            .await
            .unwrap();
        drop(stdin);

        let tracker = BackgroundProcessTracker::new();
        tracker.register_agent(EXEC, WS, agent.inner().id().unwrap() as i32);
        let mut listed = Vec::new();
        for _ in 0..60 {
            tokio::time::sleep(Duration::from_secs(1)).await;
            tracker.scan().await;
            listed = tracker
                .state
                .lock()
                .unwrap()
                .list(WS, Instant::now() + MIN_AGE_TO_REPORT);
            if listed.iter().any(|p| p.command.contains("live-done")) {
                break;
            }
        }
        let _ = agent.kill().await;
        let _ = std::fs::remove_dir_all(&repo);
        // Cursor keeps a record per working directory; don't leave ours behind.
        if let (Some(home), Some(name)) = (dirs::home_dir(), repo.file_name()) {
            let projects = home.join(".grok/agent-host/projects");
            for entry in std::fs::read_dir(&projects).into_iter().flatten().flatten() {
                if entry
                    .file_name()
                    .to_string_lossy()
                    .ends_with(&*name.to_string_lossy())
                {
                    let _ = std::fs::remove_dir_all(entry.path());
                }
            }
        }
        println!("listed: {listed:?}");

        assert_eq!(
            listed.len(),
            1,
            "one job, and not the shell host: {listed:?}"
        );
        assert_eq!(listed[0].command, "sleep 45; echo live-done");
        assert!(listed[0].started_at.is_some());
        assert!(tracker.has_jobs(EXEC));
    }
}
