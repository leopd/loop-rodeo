use std::{
    collections::HashSet,
    io,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use db::{
    DBService,
    models::{workspace::Workspace, workspace_repo::WorkspaceRepo},
};
use executors::logs::utils::{ConversationPatch, patch::escape_json_pointer_segment};
use futures::StreamExt;
use git::{Commit, DiffTarget, GitService, GitServiceError};
use notify::{RecommendedWatcher, RecursiveMode};
use notify_debouncer_full::{
    DebounceEventResult, DebouncedEvent, Debouncer, RecommendedCache, new_debouncer,
};
use sqlx::SqlitePool;
use thiserror::Error;
use tokio::{sync::mpsc, task::JoinHandle};
use tokio_stream::wrappers::{IntervalStream, ReceiverStream};
use utils::{
    diff::{self, Diff},
    log_msg::LogMsg,
};
use uuid::Uuid;

use crate::services::filesystem_watcher::{self, FilesystemWatcherError};

#[derive(Debug, Clone, Default)]
pub struct DiffStats {
    pub files_changed: usize,
    pub lines_added: usize,
    pub lines_removed: usize,
}

/// Computes the diff the UI shows for one repo of a workspace: the worktree
/// (including uncommitted changes) against the merge-base of the workspace branch
/// and the target branch. Returns that merge-base along with the diffs.
pub async fn compute_repo_diff(
    git: &GitService,
    repo_path: &Path,
    worktree_path: &Path,
    workspace_branch: &str,
    target_branch: &str,
    path_filter: Option<Vec<String>>,
) -> Result<(Commit, Vec<Diff>), GitServiceError> {
    let git = git.clone();
    let repo_path = repo_path.to_path_buf();
    let worktree_path = worktree_path.to_path_buf();
    let workspace_branch = workspace_branch.to_string();
    let target_branch = target_branch.to_string();
    tokio::task::spawn_blocking(move || {
        let base_commit = git.get_base_commit(&repo_path, &workspace_branch, &target_branch)?;
        let filter: Option<Vec<&str>> = path_filter
            .as_ref()
            .map(|paths| paths.iter().map(String::as_str).collect());
        let diffs = git.get_diffs(
            DiffTarget::Worktree {
                worktree_path: &worktree_path,
                base_commit: &base_commit,
            },
            filter.as_deref(),
        )?;
        Ok((base_commit, diffs))
    })
    .await
    .map_err(|e| GitServiceError::IoError(io::Error::other(e)))?
}

/// Computes diff stats for a workspace by comparing against target branches.
pub async fn compute_diff_stats(
    pool: &SqlitePool,
    git: &GitService,
    workspace: &Workspace,
) -> Option<DiffStats> {
    let container_ref = workspace.container_ref.as_ref()?;

    let workspace_repos =
        WorkspaceRepo::find_repos_with_target_branch_for_workspace(pool, workspace.id)
            .await
            .ok()?;

    let mut stats = DiffStats::default();

    for repo_with_branch in workspace_repos {
        let worktree_path = PathBuf::from(container_ref).join(&repo_with_branch.repo.name);

        if let Ok((_, diffs)) = compute_repo_diff(
            git,
            &repo_with_branch.repo.path,
            &worktree_path,
            &workspace.branch,
            &repo_with_branch.target_branch,
            None,
        )
        .await
        {
            for diff in diffs {
                stats.files_changed += 1;
                stats.lines_added += diff.additions.unwrap_or(0);
                stats.lines_removed += diff.deletions.unwrap_or(0);
            }
        }
    }

    Some(stats)
}

/// Maximum cumulative diff bytes to stream before omitting content (200MB)
pub const MAX_CUMULATIVE_DIFF_BYTES: usize = 200 * 1024 * 1024;

const DIFF_STREAM_CHANNEL_CAPACITY: usize = 1000;

/// Errors that can occur during diff stream creation and operation
#[derive(Error, Debug)]
pub enum DiffStreamError {
    #[error("Git service error: {0}")]
    GitService(#[from] GitServiceError),
    #[error("Filesystem watcher error: {0}")]
    FilesystemWatcher(#[from] FilesystemWatcherError),
    #[error("Task join error: {0}")]
    TaskJoin(#[from] tokio::task::JoinError),
    #[error("IO error: {0}")]
    Io(#[from] io::Error),
    #[error("Notify error: {0}")]
    Notify(#[from] notify::Error),
}

/// Diff stream that owns the filesystem watcher task
/// When this stream is dropped, the watcher is automatically cleaned up
pub struct DiffStreamHandle {
    stream: futures::stream::BoxStream<'static, Result<LogMsg, io::Error>>,
    _watcher_task: Option<JoinHandle<()>>,
}

impl futures::Stream for DiffStreamHandle {
    type Item = Result<LogMsg, io::Error>;

    fn poll_next(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        // Delegate to inner stream
        std::pin::Pin::new(&mut self.stream).poll_next(cx)
    }
}

impl Drop for DiffStreamHandle {
    fn drop(&mut self) {
        if let Some(handle) = self._watcher_task.take() {
            handle.abort();
        }
    }
}

impl DiffStreamHandle {
    /// Create a new DiffStreamHandle from a boxed stream and optional watcher task
    pub fn new(
        stream: futures::stream::BoxStream<'static, Result<LogMsg, io::Error>>,
        watcher_task: Option<JoinHandle<()>>,
    ) -> Self {
        Self {
            stream,
            _watcher_task: watcher_task,
        }
    }
}

#[derive(Clone)]
pub struct DiffStreamArgs {
    pub git_service: GitService,
    pub db: DBService,
    pub workspace_id: Uuid,
    pub repo_id: Uuid,
    pub repo_path: PathBuf,
    pub worktree_path: PathBuf,
    pub branch: String,
    pub target_branch: String,
    pub base_commit: Commit,
    pub stats_only: bool,
    pub path_prefix: Option<String>,
}

struct DiffStreamManager {
    args: DiffStreamArgs,
    tx: mpsc::Sender<Result<LogMsg, io::Error>>,
    cumulative: Arc<AtomicUsize>,
    known_paths: Arc<std::sync::RwLock<HashSet<String>>>,
    full_sent: Arc<std::sync::RwLock<HashSet<String>>>,
    current_base_commit: Commit,
    current_target_branch: String,
}

enum DiffEvent {
    Filesystem(DebounceEventResult),
    GitStateChange,
    CheckTarget,
}

pub async fn create(args: DiffStreamArgs) -> Result<DiffStreamHandle, DiffStreamError> {
    let (tx, rx) = mpsc::channel::<Result<LogMsg, io::Error>>(DIFF_STREAM_CHANNEL_CAPACITY);
    let manager_args = args.clone();

    let watcher_task = tokio::spawn(async move {
        let mut manager = DiffStreamManager::new(manager_args, tx);
        if let Err(e) = manager.run().await {
            tracing::error!("Diff stream manager failed: {e}");
            let _ = manager.tx.send(Err(io::Error::other(e.to_string()))).await;
        }
    });

    Ok(DiffStreamHandle::new(
        ReceiverStream::new(rx).boxed(),
        Some(watcher_task),
    ))
}

impl DiffStreamManager {
    fn new(args: DiffStreamArgs, tx: mpsc::Sender<Result<LogMsg, io::Error>>) -> Self {
        Self {
            current_base_commit: args.base_commit.clone(),
            current_target_branch: args.target_branch.clone(),
            args,
            tx,
            cumulative: Arc::new(AtomicUsize::new(0)),
            known_paths: Arc::new(std::sync::RwLock::new(HashSet::new())),
            full_sent: Arc::new(std::sync::RwLock::new(HashSet::new())),
        }
    }

    async fn run(&mut self) -> Result<(), DiffStreamError> {
        self.reset_stream().await?;

        // Send Ready message to indicate initial data has been sent
        let _ready_error = self.tx.send(Ok(LogMsg::Ready)).await;

        let (fs_debouncer, mut fs_rx, canonical_worktree) =
            filesystem_watcher::async_watcher(self.args.worktree_path.clone())
                .map_err(|e| io::Error::other(e.to_string()))?;
        let _fs_guard = fs_debouncer;

        let (git_debouncer, mut git_rx) =
            match setup_git_watcher(&self.args.git_service, &self.args.worktree_path) {
                Some((d, rx)) => (Some(d), Some(rx)),
                None => (None, None),
            };
        let _git_guard = git_debouncer;

        let mut target_interval =
            IntervalStream::new(tokio::time::interval(Duration::from_secs(1)));

        loop {
            let event = tokio::select! {
                Some(res) = fs_rx.next() => DiffEvent::Filesystem(res),
                Ok(()) = async {
                    match git_rx.as_mut() {
                        Some(rx) => rx.changed().await,
                        None => std::future::pending().await,
                    }
                } => DiffEvent::GitStateChange,
                _ = target_interval.next() => DiffEvent::CheckTarget,
                else => break,
            };

            match event {
                DiffEvent::Filesystem(res) => match res {
                    Ok(events) => {
                        self.handle_fs_events(events, &canonical_worktree).await?;
                    }
                    Err(e) => {
                        tracing::error!("Filesystem watcher error: {e:?}");
                        return Err(io::Error::other(format!("{e:?}")).into());
                    }
                },
                DiffEvent::GitStateChange => {
                    self.handle_git_state_change().await?;
                }
                DiffEvent::CheckTarget => {
                    self.handle_target_check().await?;
                }
            }
        }
        Ok(())
    }

    async fn reset_stream(&mut self) -> Result<(), DiffStreamError> {
        let paths_to_clear: Vec<String> = {
            let mut guard = self.known_paths.write().unwrap();
            guard.drain().collect()
        };

        for raw_path in paths_to_clear {
            let prefixed = prefix_path(raw_path, self.args.path_prefix.as_deref());
            let patch = ConversationPatch::remove_diff(escape_json_pointer_segment(&prefixed));
            if self.tx.send(Ok(LogMsg::JsonPatch(patch))).await.is_err() {
                return Ok(());
            }
        }

        self.cumulative.store(0, Ordering::Relaxed);
        self.full_sent.write().unwrap().clear();

        let diffs = self.fetch_diffs().await?;
        self.send_diffs(diffs).await?;

        Ok(())
    }

    async fn fetch_diffs(&self) -> Result<Vec<Diff>, DiffStreamError> {
        let git = self.args.git_service.clone();
        let worktree = self.args.worktree_path.clone();
        let base = self.current_base_commit.clone();
        let stats_only = self.args.stats_only;
        let cumulative = self.cumulative.clone();

        tokio::task::spawn_blocking(move || {
            let diffs = git.get_diffs(
                DiffTarget::Worktree {
                    worktree_path: &worktree,
                    base_commit: &base,
                },
                None,
            )?;

            let mut processed_diffs = Vec::with_capacity(diffs.len());
            for mut diff in diffs {
                apply_stream_omit_policy(&mut diff, &cumulative, stats_only);
                processed_diffs.push(diff);
            }
            Ok(processed_diffs)
        })
        .await?
    }

    async fn send_diffs(&self, diffs: Vec<Diff>) -> Result<(), DiffStreamError> {
        for mut diff in diffs {
            let raw_path = GitService::diff_path(&diff);

            {
                let mut guard = self.known_paths.write().unwrap();
                guard.insert(raw_path.clone());
            }

            if !diff.content_omitted {
                let mut guard = self.full_sent.write().unwrap();
                guard.insert(raw_path.clone());
            }

            let prefixed_entry = prefix_path(raw_path, self.args.path_prefix.as_deref());
            if let Some(old) = diff.old_path {
                diff.old_path = Some(prefix_path(old, self.args.path_prefix.as_deref()));
            }
            if let Some(new) = diff.new_path {
                diff.new_path = Some(prefix_path(new, self.args.path_prefix.as_deref()));
            }
            diff.repo_id = Some(self.args.repo_id);

            let patch =
                ConversationPatch::add_diff(escape_json_pointer_segment(&prefixed_entry), diff);
            if self.tx.send(Ok(LogMsg::JsonPatch(patch))).await.is_err() {
                return Ok(());
            }
        }
        Ok(())
    }

    async fn handle_fs_events(
        &self,
        events: Vec<DebouncedEvent>,
        canonical_worktree: &Path,
    ) -> Result<(), DiffStreamError> {
        let changed_paths =
            extract_changed_paths(&events, canonical_worktree, &self.args.worktree_path);

        if changed_paths.is_empty() {
            return Ok(());
        }

        let git = self.args.git_service.clone();
        let worktree = self.args.worktree_path.clone();
        let base = self.current_base_commit.clone();
        let cumulative = self.cumulative.clone();
        let full_sent = self.full_sent.clone();
        let known_paths = self.known_paths.clone();
        let stats_only = self.args.stats_only;
        let prefix = self.args.path_prefix.clone();
        let repo_id = self.args.repo_id;

        let messages = tokio::task::spawn_blocking(move || {
            process_file_changes(
                &git,
                &worktree,
                &base,
                &changed_paths,
                &cumulative,
                &full_sent,
                &known_paths,
                stats_only,
                prefix.as_deref(),
                repo_id,
            )
        })
        .await??;

        for msg in messages {
            if self.tx.send(Ok(msg)).await.is_err() {
                return Ok(());
            }
        }
        Ok(())
    }

    async fn handle_git_state_change(&mut self) -> Result<(), DiffStreamError> {
        let Some(new_base) = self
            .recompute_base_commit(&self.current_target_branch)
            .await
        else {
            return Ok(());
        };

        if new_base.as_oid() != self.current_base_commit.as_oid() {
            self.current_base_commit = new_base;
            self.reset_stream().await?;
        }
        Ok(())
    }

    async fn handle_target_check(&mut self) -> Result<(), DiffStreamError> {
        let Ok(Some(repo)) = WorkspaceRepo::find_by_workspace_and_repo_id(
            &self.args.db.pool,
            self.args.workspace_id,
            self.args.repo_id,
        )
        .await
        else {
            return Ok(());
        };

        if repo.target_branch != self.current_target_branch
            && let Some(new_base) = self.recompute_base_commit(&repo.target_branch).await
        {
            self.current_target_branch = repo.target_branch;
            self.current_base_commit = new_base;
            self.reset_stream().await?;
        }
        Ok(())
    }

    async fn recompute_base_commit(&self, target_branch: &str) -> Option<Commit> {
        let git = self.args.git_service.clone();
        let repo_path = self.args.repo_path.clone();
        let branch = self.args.branch.clone();
        let target = target_branch.to_string();

        tokio::task::spawn_blocking(move || git.get_base_commit(&repo_path, &branch, &target).ok())
            .await
            .ok()
            .flatten()
    }
}

fn prefix_path(path: String, prefix: Option<&str>) -> String {
    match prefix {
        Some(p) => format!("{p}/{path}"),
        None => path,
    }
}

pub fn apply_stream_omit_policy(diff: &mut Diff, sent_bytes: &Arc<AtomicUsize>, stats_only: bool) {
    if stats_only {
        omit_diff_contents(diff);
        return;
    }

    let mut size = 0usize;
    if let Some(ref s) = diff.old_content {
        size += s.len();
    }
    if let Some(ref s) = diff.new_content {
        size += s.len();
    }

    if size == 0 {
        return;
    }

    let current = sent_bytes.load(Ordering::Relaxed);
    if current.saturating_add(size) > MAX_CUMULATIVE_DIFF_BYTES {
        omit_diff_contents(diff);
    } else {
        let _ = sent_bytes.fetch_add(size, Ordering::Relaxed);
    }
}

fn omit_diff_contents(diff: &mut Diff) {
    if diff.additions.is_none()
        && diff.deletions.is_none()
        && (diff.old_content.is_some() || diff.new_content.is_some())
    {
        let old = diff.old_content.as_deref().unwrap_or("");
        let new = diff.new_content.as_deref().unwrap_or("");
        let (add, del) = diff::compute_line_change_counts(old, new);
        diff.additions = Some(add);
        diff.deletions = Some(del);
    }

    diff.old_content = None;
    diff.new_content = None;
    diff.content_omitted = true;
}

fn extract_changed_paths(
    events: &[DebouncedEvent],
    canonical_worktree_path: &Path,
    worktree_path: &Path,
) -> Vec<String> {
    events
        .iter()
        .flat_map(|event| &event.paths)
        .filter_map(|path| {
            path.strip_prefix(canonical_worktree_path)
                .or_else(|_| path.strip_prefix(worktree_path))
                .ok()
                .map(|p| p.to_string_lossy().replace('\\', "/"))
        })
        .filter(|s| !s.is_empty())
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn process_file_changes(
    git_service: &GitService,
    worktree_path: &Path,
    base_commit: &Commit,
    changed_paths: &[String],
    cumulative_bytes: &Arc<AtomicUsize>,
    full_sent_paths: &Arc<std::sync::RwLock<HashSet<String>>>,
    known_paths: &Arc<std::sync::RwLock<HashSet<String>>>,
    stats_only: bool,
    path_prefix: Option<&str>,
    repo_id: Uuid,
) -> Result<Vec<LogMsg>, DiffStreamError> {
    let path_filter: Vec<&str> = changed_paths.iter().map(|s| s.as_str()).collect();

    let current_diffs = git_service.get_diffs(
        DiffTarget::Worktree {
            worktree_path,
            base_commit,
        },
        Some(&path_filter),
    )?;

    let mut msgs = Vec::new();
    let mut files_with_diffs = HashSet::new();

    for mut diff in current_diffs {
        let raw_file_path = GitService::diff_path(&diff);
        files_with_diffs.insert(raw_file_path.clone());
        {
            let mut guard = known_paths.write().unwrap();
            guard.insert(raw_file_path.clone());
        }

        apply_stream_omit_policy(&mut diff, cumulative_bytes, stats_only);

        if diff.content_omitted {
            if full_sent_paths.read().unwrap().contains(&raw_file_path) {
                continue;
            }
        } else {
            let mut guard = full_sent_paths.write().unwrap();
            guard.insert(raw_file_path.clone());
        }

        let prefixed_entry_index = prefix_path(raw_file_path, path_prefix);
        if let Some(old) = diff.old_path {
            diff.old_path = Some(prefix_path(old, path_prefix));
        }
        if let Some(new) = diff.new_path {
            diff.new_path = Some(prefix_path(new, path_prefix));
        }
        diff.repo_id = Some(repo_id);

        let patch =
            ConversationPatch::add_diff(escape_json_pointer_segment(&prefixed_entry_index), diff);
        msgs.push(LogMsg::JsonPatch(patch));
    }

    for changed_path in changed_paths {
        if !files_with_diffs.contains(changed_path) {
            let prefixed_path = prefix_path(changed_path.clone(), path_prefix);
            let patch = ConversationPatch::remove_diff(escape_json_pointer_segment(&prefixed_path));
            msgs.push(LogMsg::JsonPatch(patch));
            {
                let mut guard = known_paths.write().unwrap();
                guard.remove(changed_path);
            }
        }
    }

    Ok(msgs)
}

/// Watches `.git/HEAD` and `.git/logs/HEAD` for changes.
/// Correctly resolves gitdir even for worktrees.
fn setup_git_watcher(
    git: &GitService,
    worktree_path: &Path,
) -> Option<(
    Debouncer<RecommendedWatcher, RecommendedCache>,
    tokio::sync::watch::Receiver<()>,
)> {
    let Ok(repo) = git.open_repo(worktree_path) else {
        tracing::warn!(
            "Failed to open git repo at {:?}, git events will be ignored",
            worktree_path
        );
        return None;
    };

    // For worktrees, repo.path() points to the actual gitdir (e.g. .git/worktrees/name or .git/)
    let gitdir = repo.path();
    let paths_to_watch = vec![gitdir.join("HEAD"), gitdir.join("logs").join("HEAD")];

    let (tx, rx) = tokio::sync::watch::channel(());

    // Create debouncer with short timeout since git operations might touch multiple files
    let mut debouncer = new_debouncer(
        Duration::from_millis(200),
        None,
        move |res: DebounceEventResult| {
            if res.is_ok() {
                let _ = tx.send(());
            }
        },
    )
    .ok()?;

    let mut watched_any = false;
    for path in paths_to_watch {
        if path.exists() {
            if let Err(e) = debouncer.watch(&path, RecursiveMode::NonRecursive) {
                tracing::debug!("Failed to watch git path {:?}: {}", path, e);
            } else {
                watched_any = true;
            }
        }
    }

    if !watched_any {
        return None;
    }

    Some((debouncer, rx))
}

#[cfg(test)]
mod tests {
    use std::fs;

    use git2::{Repository, build::CheckoutBuilder};
    use serde_json::Value;
    use tempfile::TempDir;
    use utils::diff::DiffChangeKind;

    use super::*;

    // --- temp repo helpers -------------------------------------------------

    /// A repo whose `main` has `a.txt` and `gone.txt`, with `feature` checked
    /// out one commit ahead (a.txt edited). `main` then moves on separately
    /// (main.txt), so the merge-base is the first `main` commit.
    struct TestRepo {
        _dir: TempDir,
        path: PathBuf,
        git: GitService,
        merge_base: git2::Oid,
    }

    fn write(repo: &Path, rel: &str, content: &str) {
        let path = repo.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    fn checkout(repo: &Path, branch: &str) {
        let r = Repository::open(repo).unwrap();
        r.set_head(&format!("refs/heads/{branch}")).unwrap();
        r.checkout_head(Some(CheckoutBuilder::new().force()))
            .unwrap();
    }

    fn head(repo: &Path) -> git2::Oid {
        Repository::open(repo)
            .unwrap()
            .head()
            .unwrap()
            .peel_to_commit()
            .unwrap()
            .id()
    }

    fn test_repo() -> TestRepo {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("repo");
        let git = GitService::new();
        git.initialize_repo_with_main_branch(&path).unwrap();
        {
            let r = Repository::open(&path).unwrap();
            let mut cfg = r.config().unwrap();
            cfg.set_str("user.name", "Test").unwrap();
            cfg.set_str("user.email", "test@example.com").unwrap();
        }
        write(&path, "a.txt", "one\ntwo\n");
        write(&path, "gone.txt", "bye\n");
        git.commit(&path, "base").unwrap();
        let merge_base = head(&path);

        {
            let r = Repository::open(&path).unwrap();
            let c = r.find_commit(merge_base).unwrap();
            r.branch("feature", &c, false).unwrap();
        }
        write(&path, "main.txt", "main only\n");
        git.commit(&path, "main moves on").unwrap();

        checkout(&path, "feature");
        write(&path, "a.txt", "one\nTWO\nthree\n");
        git.commit(&path, "feature work").unwrap();

        TestRepo {
            _dir: dir,
            path,
            git,
            merge_base,
        }
    }

    fn by_path(diffs: &[Diff]) -> Vec<(String, String)> {
        let mut v: Vec<_> = diffs
            .iter()
            .map(|d| (GitService::diff_path(d), format!("{:?}", d.change)))
            .collect();
        v.sort();
        v
    }

    // --- compute_repo_diff -------------------------------------------------

    #[tokio::test]
    async fn compute_repo_diff_is_worktree_against_merge_base() {
        let r = test_repo();
        // Uncommitted work on top: a new untracked file and a deletion.
        write(&r.path, "new.txt", "fresh\n");
        fs::remove_file(r.path.join("gone.txt")).unwrap();

        let (base, diffs) = compute_repo_diff(&r.git, &r.path, &r.path, "feature", "main", None)
            .await
            .unwrap();

        assert_eq!(base.as_oid(), r.merge_base);
        // main.txt only exists on main after the fork: not part of this diff.
        assert_eq!(
            by_path(&diffs),
            vec![
                ("a.txt".to_string(), "Modified".to_string()),
                ("gone.txt".to_string(), "Deleted".to_string()),
                ("new.txt".to_string(), "Added".to_string()),
            ]
        );
        let a = diffs
            .iter()
            .find(|d| GitService::diff_path(d) == "a.txt")
            .unwrap();
        assert_eq!(a.old_content.as_deref(), Some("one\ntwo\n"));
        assert_eq!(a.new_content.as_deref(), Some("one\nTWO\nthree\n"));
    }

    #[tokio::test]
    async fn compute_repo_diff_honours_the_path_filter() {
        let r = test_repo();
        write(&r.path, "new.txt", "fresh\n");

        let (_, diffs) = compute_repo_diff(
            &r.git,
            &r.path,
            &r.path,
            "feature",
            "main",
            Some(vec!["new.txt".to_string()]),
        )
        .await
        .unwrap();
        assert_eq!(
            by_path(&diffs),
            vec![("new.txt".to_string(), "Added".to_string())]
        );
    }

    #[tokio::test]
    async fn compute_repo_diff_fails_for_an_unknown_target_branch() {
        let r = test_repo();
        let result =
            compute_repo_diff(&r.git, &r.path, &r.path, "feature", "no-such-branch", None).await;
        assert!(result.is_err());
    }

    // --- omit policy ---------------------------------------------------------

    fn diff_with(old: Option<&str>, new: Option<&str>) -> Diff {
        Diff {
            change: DiffChangeKind::Modified,
            old_path: Some("f".to_string()),
            new_path: Some("f".to_string()),
            old_content: old.map(str::to_string),
            new_content: new.map(str::to_string),
            content_omitted: false,
            additions: None,
            deletions: None,
            repo_id: None,
        }
    }

    #[test]
    fn stats_only_strips_content_but_keeps_line_counts() {
        let sent = Arc::new(AtomicUsize::new(0));
        let mut d = diff_with(Some("a\nb\n"), Some("a\nB\nc\n"));
        apply_stream_omit_policy(&mut d, &sent, true);

        assert!(d.content_omitted);
        assert_eq!((d.old_content, d.new_content), (None, None));
        assert_eq!((d.additions, d.deletions), (Some(2), Some(1)));
        assert_eq!(sent.load(Ordering::Relaxed), 0, "nothing was sent");
    }

    #[test]
    fn omitting_keeps_precomputed_counts() {
        let sent = Arc::new(AtomicUsize::new(0));
        let mut d = diff_with(Some("x\n"), Some("y\n"));
        d.additions = Some(40);
        d.deletions = Some(7);
        apply_stream_omit_policy(&mut d, &sent, true);
        assert_eq!((d.additions, d.deletions), (Some(40), Some(7)));
    }

    #[test]
    fn content_is_sent_and_counted_until_the_cumulative_cap() {
        let sent = Arc::new(AtomicUsize::new(0));
        let mut small = diff_with(Some("abc"), Some("de"));
        apply_stream_omit_policy(&mut small, &sent, false);
        assert!(!small.content_omitted);
        assert_eq!(small.new_content.as_deref(), Some("de"));
        assert_eq!(sent.load(Ordering::Relaxed), 5);

        // Exactly reaching the cap is still allowed...
        sent.store(MAX_CUMULATIVE_DIFF_BYTES - 5, Ordering::Relaxed);
        let mut fits = diff_with(Some("abc"), Some("de"));
        apply_stream_omit_policy(&mut fits, &sent, false);
        assert!(!fits.content_omitted);
        assert_eq!(sent.load(Ordering::Relaxed), MAX_CUMULATIVE_DIFF_BYTES);

        // ...one byte over is not, and the budget is not charged for it.
        let mut over = diff_with(Some("y\n"), Some("z\n"));
        apply_stream_omit_policy(&mut over, &sent, false);
        assert!(over.content_omitted);
        assert_eq!((over.old_content, over.new_content), (None, None));
        assert_eq!((over.additions, over.deletions), (Some(1), Some(1)));
        assert_eq!(sent.load(Ordering::Relaxed), MAX_CUMULATIVE_DIFF_BYTES);
    }

    /// An added file has no old content. When its content is omitted
    /// without precomputed counts, `omit_diff_contents` diffs "" against the
    /// new text, and `compute_line_change_counts` pads "" to "\n", so the
    /// file is reported with one phantom deletion (a deleted file likewise
    /// gets a phantom addition). Latent today: `GitService::get_diffs` fills
    /// in counts itself, so this path only sees diffs built elsewhere.
    #[test]
    #[ignore = "suspected bug: omitted added file counts one phantom deletion"]
    fn omitting_an_added_file_counts_no_deletions() {
        let sent = Arc::new(AtomicUsize::new(0));
        let mut added = diff_with(None, Some("z\n"));
        apply_stream_omit_policy(&mut added, &sent, true);
        assert_eq!((added.additions, added.deletions), (Some(1), Some(0)));
    }

    #[test]
    fn diffs_without_content_are_left_alone() {
        // e.g. binary files, whose content git reports as None.
        let sent = Arc::new(AtomicUsize::new(MAX_CUMULATIVE_DIFF_BYTES));
        let mut d = diff_with(None, None);
        apply_stream_omit_policy(&mut d, &sent, false);
        assert!(!d.content_omitted);
        assert_eq!((d.additions, d.deletions), (None, None));
    }

    // --- path helpers --------------------------------------------------------

    #[test]
    fn prefix_path_joins_with_a_slash_only_when_prefixed() {
        assert_eq!(prefix_path("a/b.rs".to_string(), None), "a/b.rs");
        assert_eq!(
            prefix_path("a/b.rs".to_string(), Some("repo")),
            "repo/a/b.rs"
        );
    }

    fn event(paths: &[&Path]) -> DebouncedEvent {
        let mut e = notify::Event::new(notify::EventKind::Any);
        for p in paths {
            e = e.add_path(p.to_path_buf());
        }
        DebouncedEvent::new(e, std::time::Instant::now())
    }

    #[test]
    fn extract_changed_paths_makes_paths_worktree_relative() {
        let canonical = Path::new("/real/wt");
        let given = Path::new("/link/wt");
        let events = vec![
            event(&[Path::new("/real/wt/src/a.rs"), Path::new("/link/wt/b.rs")]),
            // Outside the worktree, and the worktree root itself: dropped.
            event(&[Path::new("/elsewhere/c.rs"), Path::new("/real/wt")]),
        ];
        assert_eq!(
            extract_changed_paths(&events, canonical, given),
            vec!["src/a.rs".to_string(), "b.rs".to_string()]
        );
    }

    // --- process_file_changes ------------------------------------------------

    struct Tracker {
        cumulative: Arc<AtomicUsize>,
        full_sent: Arc<std::sync::RwLock<HashSet<String>>>,
        known: Arc<std::sync::RwLock<HashSet<String>>>,
    }

    impl Tracker {
        fn new() -> Self {
            Self {
                cumulative: Arc::new(AtomicUsize::new(0)),
                full_sent: Arc::new(std::sync::RwLock::new(HashSet::new())),
                known: Arc::new(std::sync::RwLock::new(HashSet::new())),
            }
        }

        fn process(
            &self,
            r: &TestRepo,
            changed: &[&str],
            stats_only: bool,
            prefix: Option<&str>,
            repo_id: Uuid,
        ) -> Vec<Value> {
            let changed: Vec<String> = changed.iter().map(|s| s.to_string()).collect();
            process_file_changes(
                &r.git,
                &r.path,
                &Commit::new(r.merge_base),
                &changed,
                &self.cumulative,
                &self.full_sent,
                &self.known,
                stats_only,
                prefix,
                repo_id,
            )
            .unwrap()
            .iter()
            .map(|m| match m {
                LogMsg::JsonPatch(p) => serde_json::to_value(p).unwrap()[0].clone(),
                other => panic!("unexpected {other:?}"),
            })
            .collect()
        }
    }

    #[test]
    fn changed_files_become_prefixed_add_patches_and_reverted_files_removes() {
        let r = test_repo();
        let repo_id = Uuid::new_v4();
        let tracker = Tracker::new();
        write(&r.path, "dir/new file.txt", "hi\n");
        // a.txt is changed on the branch; b-untouched.txt never differed.
        let ops = tracker.process(
            &r,
            &["dir/new file.txt", "b-untouched.txt"],
            false,
            Some("my-repo"),
            repo_id,
        );

        assert_eq!(ops.len(), 2, "{ops:?}");
        assert_eq!(ops[0]["op"], "add");
        // The prefixed path is one pointer segment, so its slashes are escaped.
        assert_eq!(ops[0]["path"], "/entries/my-repo~1dir~1new file.txt");
        let content = &ops[0]["value"]["content"];
        assert_eq!(content["newPath"], "my-repo/dir/new file.txt");
        assert_eq!(content["repoId"], repo_id.to_string());
        assert_eq!(content["newContent"], "hi\n");
        // A changed path with no diff is removed from the client's view.
        assert_eq!(
            ops[1],
            serde_json::json!({ "op": "remove", "path": "/entries/my-repo~1b-untouched.txt" })
        );
        assert!(tracker.known.read().unwrap().contains("dir/new file.txt"));
        assert!(
            tracker
                .full_sent
                .read()
                .unwrap()
                .contains("dir/new file.txt")
        );

        // Reverting the file: now it has no diff, so it is removed and forgotten.
        fs::remove_file(r.path.join("dir/new file.txt")).unwrap();
        let ops = tracker.process(&r, &["dir/new file.txt"], false, Some("my-repo"), repo_id);
        assert_eq!(
            ops,
            vec![serde_json::json!({
                "op": "remove",
                "path": "/entries/my-repo~1dir~1new file.txt"
            })]
        );
        assert!(!tracker.known.read().unwrap().contains("dir/new file.txt"));
    }

    #[test]
    fn an_omitted_update_does_not_replace_content_the_client_already_has() {
        let r = test_repo();
        let tracker = Tracker::new();
        let ops = tracker.process(&r, &["a.txt"], false, None, Uuid::new_v4());
        assert_eq!(ops.len(), 1);
        assert_eq!(ops[0]["path"], "/entries/a.txt");
        assert_eq!(ops[0]["value"]["content"]["contentOmitted"], false);

        // Budget exhausted: the next change to the same file would arrive
        // without content, which would blank the full diff the client shows.
        tracker
            .cumulative
            .store(MAX_CUMULATIVE_DIFF_BYTES, Ordering::Relaxed);
        write(&r.path, "a.txt", "changed again\n");
        assert!(
            tracker
                .process(&r, &["a.txt"], false, None, Uuid::new_v4())
                .is_empty()
        );

        // A file never sent in full does get its omitted (stats-only) entry.
        write(&r.path, "big.txt", "x\n");
        let ops = tracker.process(&r, &["big.txt"], false, None, Uuid::new_v4());
        assert_eq!(ops.len(), 1);
        assert_eq!(ops[0]["value"]["content"]["contentOmitted"], true);
        assert_eq!(ops[0]["value"]["content"]["additions"], 1);
    }

    // --- the whole stream ------------------------------------------------------

    async fn next_msg(handle: &mut DiffStreamHandle) -> LogMsg {
        tokio::time::timeout(Duration::from_secs(10), handle.next())
            .await
            .expect("no message within 10s")
            .expect("stream ended")
            .expect("stream error")
    }

    #[tokio::test]
    async fn stream_sends_initial_diffs_then_ready_then_live_changes() {
        let r = test_repo();
        let repo_id = Uuid::new_v4();
        let args = DiffStreamArgs {
            git_service: r.git.clone(),
            db: DBService {
                pool: db::test_support::migrated_pool().await,
            },
            workspace_id: Uuid::new_v4(),
            repo_id,
            repo_path: r.path.clone(),
            worktree_path: r.path.clone(),
            branch: "feature".to_string(),
            target_branch: "main".to_string(),
            base_commit: Commit::new(r.merge_base),
            stats_only: false,
            path_prefix: Some("repo".to_string()),
        };
        let mut handle = create(args).await.unwrap();

        let first = match next_msg(&mut handle).await {
            LogMsg::JsonPatch(p) => serde_json::to_value(p).unwrap(),
            other => panic!("expected the initial diff, got {other:?}"),
        };
        assert_eq!(first[0]["op"], "add");
        assert_eq!(first[0]["path"], "/entries/repo~1a.txt");
        assert_eq!(first[0]["value"]["content"]["repoId"], repo_id.to_string());
        assert!(matches!(next_msg(&mut handle).await, LogMsg::Ready));

        // Give the watcher a moment to start, then change a file.
        tokio::time::sleep(Duration::from_millis(300)).await;
        write(&r.path, "live.txt", "now\n");
        let live = loop {
            if let LogMsg::JsonPatch(p) = next_msg(&mut handle).await {
                let v = serde_json::to_value(p).unwrap();
                if v[0]["path"] == "/entries/repo~1live.txt" {
                    break v;
                }
            }
        };
        assert_eq!(live[0]["op"], "add");
        assert_eq!(live[0]["value"]["content"]["newContent"], "now\n");

        fs::remove_file(r.path.join("live.txt")).unwrap();
        let removed = loop {
            if let LogMsg::JsonPatch(p) = next_msg(&mut handle).await {
                let v = serde_json::to_value(p).unwrap();
                if v[0]["path"] == "/entries/repo~1live.txt" && v[0]["op"] == "remove" {
                    break v;
                }
            }
        };
        assert_eq!(removed[0]["op"], "remove");
    }
}
