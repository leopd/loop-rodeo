//! Processes a coding agent started that VK can't otherwise see or stop.
//!
//! Agents run their tool commands in a fresh session (`setsid`), which takes
//! them out of the agent's process group. Killing that group — what Stop and
//! the end of a run do — leaves them running, and once the agent is gone they
//! are reparented away and nothing in VK knows they exist. A test run or a
//! `until …; do sleep 5; done` loop can then outlive its task indefinitely.
//!
//! The tracker polls the OS process table, remembers every process that left
//! an agent's group, follows their children, and keeps doing so after the
//! agent has exited. Processes are identified by pid *and* start time, so a
//! recycled pid is never mistaken for one we're tracking.

use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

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

/// One row of the OS process table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcInfo {
    pub pid: i32,
    pub ppid: i32,
    pub pgid: i32,
    /// Start time as printed by `ps -o lstart`. Opaque; only compared.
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

/// A group of processes started by one agent tool call, reported to the UI
/// under the command that started it.
#[derive(Debug, Clone, Serialize, Deserialize, TS, PartialEq, Eq)]
pub struct BackgroundProcess {
    pub pid: i32,
    pub command: String,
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
    root: ProcKey,
}

#[derive(Debug, Clone)]
struct Root {
    workspace_id: Uuid,
    command: String,
    first_seen: Instant,
}

/// The bookkeeping, kept free of I/O so it can be tested against fabricated
/// process tables.
#[derive(Debug, Default)]
pub struct TrackerState {
    agents: HashMap<Uuid, Agent>,
    tracked: HashMap<ProcKey, Tracked>,
    roots: HashMap<ProcKey, Root>,
}

impl TrackerState {
    pub fn register_agent(&mut self, execution_id: Uuid, workspace_id: Uuid, pid: i32) {
        self.agents
            .insert(execution_id, Agent { workspace_id, pid });
    }

    pub fn unregister_agent(&mut self, execution_id: &Uuid) {
        self.agents.remove(execution_id);
    }

    fn is_idle(&self) -> bool {
        self.agents.is_empty() && self.tracked.is_empty()
    }

    /// Fold a fresh process table into the state: forget what has exited,
    /// pick up anything that has left an agent's process group, and follow the
    /// children of everything already tracked.
    pub fn observe(&mut self, procs: &[ProcInfo], now: Instant) {
        let alive: HashSet<ProcKey> = procs.iter().map(ProcInfo::key).collect();
        self.tracked.retain(|k, _| alive.contains(k));

        let by_pid: HashMap<i32, &ProcInfo> = procs.iter().map(|p| (p.pid, p)).collect();
        let agents: HashMap<i32, (i32, Uuid)> = self
            .agents
            .values()
            .filter_map(|a| {
                by_pid
                    .get(&a.pid)
                    .map(|p| (a.pid, (p.pgid, a.workspace_id)))
            })
            .collect();

        for proc in procs {
            let key = proc.key();
            if self.tracked.contains_key(&key) {
                continue;
            }
            if let Some(tracked) = self.classify(proc, &by_pid, &agents) {
                self.roots.entry(tracked.root.clone()).or_insert_with(|| {
                    let command = by_pid
                        .get(&tracked.root.pid)
                        .map(|p| p.command.clone())
                        .unwrap_or_else(|| proc.command.clone());
                    Root {
                        workspace_id: tracked.workspace_id,
                        command,
                        first_seen: now,
                    }
                });
                self.tracked.insert(key, tracked);
            }
        }

        let live_roots: HashSet<&ProcKey> = self.tracked.values().map(|t| &t.root).collect();
        self.roots.retain(|k, _| live_roots.contains(k));
    }

    /// Decide whether `proc` should be tracked, by walking up its ancestry.
    fn classify(
        &self,
        proc: &ProcInfo,
        by_pid: &HashMap<i32, &ProcInfo>,
        agents: &HashMap<i32, (i32, Uuid)>,
    ) -> Option<Tracked> {
        // `chain[0]` is `proc`, followed by its parent, grandparent, ...
        let mut chain: Vec<&ProcInfo> = vec![proc];
        let mut current = proc;
        while let Some(parent) = by_pid.get(&current.ppid) {
            // Below a tracked process: same group as it.
            if let Some(t) = self.tracked.get(&parent.key()) {
                return Some(t.clone());
            }
            if let Some(&(agent_pgid, workspace_id)) = agents.get(&parent.pid) {
                // Below an agent: tracked from the topmost ancestor that left
                // the agent's process group, if any did.
                let root = chain.iter().rev().find(|p| p.pgid != agent_pgid)?;
                return Some(Tracked {
                    workspace_id,
                    root: root.key(),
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

    /// What to show for a workspace: one entry per agent tool call that still
    /// has a process running.
    pub fn list(&self, workspace_id: Uuid, now: Instant) -> Vec<BackgroundProcess> {
        let mut roots: Vec<(&ProcKey, &Root)> = self
            .roots
            .iter()
            .filter(|(_, r)| {
                r.workspace_id == workspace_id
                    && now.saturating_duration_since(r.first_seen) >= MIN_AGE_TO_REPORT
            })
            .collect();
        roots.sort_by_key(|(k, r)| (r.first_seen, k.pid));
        roots
            .into_iter()
            .map(|(k, r)| BackgroundProcess {
                pid: k.pid,
                command: r.command.clone(),
            })
            .collect()
    }

    /// Every tracked pid belonging to a workspace.
    fn pids(&self, workspace_id: Uuid) -> Vec<i32> {
        self.tracked
            .iter()
            .filter(|(_, t)| t.workspace_id == workspace_id)
            .map(|(k, _)| k.pid)
            .collect()
    }
}

/// Parse `ps -A -ww -o pid= -o ppid= -o pgid= -o stat= -o lstart= -o args=`.
///
/// `lstart` is always five whitespace-separated fields
/// (`Mon Dec  7 02:03:26 2026`) under the C locale, so the command is
/// everything after them. Runs of spaces inside the command are collapsed,
/// which is fine for display. Zombies have already exited and are skipped.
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
                started: started.join(" "),
                command,
            })
        })
        .collect()
}

#[cfg(unix)]
async fn read_process_table() -> std::io::Result<Vec<ProcInfo>> {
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
    Ok(parse_ps(&String::from_utf8_lossy(&output.stdout)))
}

#[cfg(not(unix))]
async fn read_process_table() -> std::io::Result<Vec<ProcInfo>> {
    Ok(Vec::new())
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

    /// Read the process table now. Call before tearing an agent down, so that
    /// anything it started since the last poll is caught while it is still a
    /// visible descendant.
    pub async fn scan(&self) {
        match read_process_table().await {
            Ok(procs) => self.state.lock().unwrap().observe(&procs, Instant::now()),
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

    fn p(pid: i32, ppid: i32, pgid: i32, command: &str) -> ProcInfo {
        ProcInfo {
            pid,
            ppid,
            pgid,
            started: format!("start-{pid}"),
            command: command.to_string(),
        }
    }

    const WS: Uuid = Uuid::from_u128(1);
    const EXEC: Uuid = Uuid::from_u128(2);

    /// The process tree Claude Code actually produces: npm -> sh -> claude,
    /// an MCP server in the agent's group, and a tool call in its own session.
    fn claude_tree() -> Vec<ProcInfo> {
        vec![
            p(1, 0, 1, "init"),
            p(100, 1, 100, "vk-server"),
            p(200, 100, 200, "npm exec claude-code"),
            p(201, 200, 200, "sh -c claude"),
            p(202, 201, 200, "claude -p"),
            p(203, 202, 200, "mcp_task_server"),
            p(300, 202, 300, "bash -c make e2e"),
            p(301, 300, 301, "bash -c make e2e"),
            p(302, 301, 301, "make e2e"),
        ]
    }

    fn later(t: Instant) -> Instant {
        t + MIN_AGE_TO_REPORT
    }

    #[test]
    fn tracks_what_leaves_the_agent_group_but_not_the_agent_itself() {
        let mut s = TrackerState::default();
        s.register_agent(EXEC, WS, 200);
        let t0 = Instant::now();
        s.observe(&claude_tree(), t0);

        let mut pids = s.pids(WS);
        pids.sort();
        assert_eq!(pids, vec![300, 301, 302]);
        assert_eq!(
            s.list(WS, later(t0)),
            vec![BackgroundProcess {
                pid: 300,
                command: "bash -c make e2e".to_string()
            }]
        );
    }

    #[test]
    fn keeps_tracking_after_the_agent_exits_and_its_jobs_are_reparented() {
        let mut s = TrackerState::default();
        s.register_agent(EXEC, WS, 200);
        let t0 = Instant::now();
        s.observe(&claude_tree(), t0);
        s.unregister_agent(&EXEC);

        // Agent gone; the job's shell is now a child of init and has started
        // a new command.
        let after = vec![
            p(1, 0, 1, "init"),
            p(300, 1, 300, "bash -c make e2e"),
            p(301, 300, 301, "bash -c make e2e"),
            p(400, 301, 301, "cargo test"),
        ];
        s.observe(&after, later(t0));

        let mut pids = s.pids(WS);
        pids.sort();
        assert_eq!(pids, vec![300, 301, 400]);
        assert_eq!(s.list(WS, later(t0)).len(), 1);
    }

    #[test]
    fn forgets_processes_that_exit_and_ignores_a_recycled_pid() {
        let mut s = TrackerState::default();
        s.register_agent(EXEC, WS, 200);
        let t0 = Instant::now();
        s.observe(&claude_tree(), t0);
        s.unregister_agent(&EXEC);

        // Everything exited; pid 300 has been reused by something unrelated.
        let mut recycled = p(300, 1, 300, "unrelated");
        recycled.started = "a different time".to_string();
        s.observe(&[p(1, 0, 1, "init"), recycled], later(t0));

        assert!(s.pids(WS).is_empty());
        assert!(s.list(WS, later(t0)).is_empty());
        assert!(s.is_idle());
    }

    #[test]
    fn does_not_report_short_lived_commands() {
        let mut s = TrackerState::default();
        s.register_agent(EXEC, WS, 200);
        let t0 = Instant::now();
        s.observe(&claude_tree(), t0);
        assert!(s.list(WS, t0 + Duration::from_secs(5)).is_empty());
    }

    #[test]
    fn keeps_workspaces_apart() {
        let other = Uuid::from_u128(3);
        let mut s = TrackerState::default();
        s.register_agent(EXEC, WS, 200);
        let t0 = Instant::now();
        s.observe(&claude_tree(), t0);
        assert!(s.list(other, later(t0)).is_empty());
        assert!(s.pids(other).is_empty());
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

    #[cfg(unix)]
    #[tokio::test]
    async fn reads_the_real_process_table() {
        let procs = read_process_table().await.expect("ps should run");
        let me = std::process::id() as i32;
        assert!(procs.iter().any(|p| p.pid == me), "own pid missing");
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

        // Kill the agent the way VK does; the job survives it.
        agent.kill().await.unwrap();
        let _ = agent.wait().await;
        tracker.unregister_agent(&EXEC);
        tracker.scan().await;
        assert_eq!(tracker.state.lock().unwrap().pids(WS), found);

        tracker.stop(WS).await;
        assert!(tracker.state.lock().unwrap().pids(WS).is_empty());
        assert!(!tracker.list(WS).stopping);
    }
}
