use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

use futures::{
    SinkExt, StreamExt,
    channel::mpsc::{Receiver, channel},
};
use ignore::{
    WalkBuilder,
    gitignore::{Gitignore, GitignoreBuilder},
};
use notify::{
    RecommendedWatcher, RecursiveMode,
    event::{EventKind, ModifyKind, RenameMode},
};
use notify_debouncer_full::{
    DebounceEventResult, DebouncedEvent, Debouncer, RecommendedCache, new_debouncer,
};
use thiserror::Error;
use utils::path::ALWAYS_SKIP_DIRS;

pub type WatcherComponents = (
    Arc<Mutex<Debouncer<RecommendedWatcher, RecommendedCache>>>,
    Receiver<DebounceEventResult>,
    PathBuf,
);

#[derive(Debug, Error)]
pub enum FilesystemWatcherError {
    #[error(transparent)]
    Notify(#[from] notify::Error),
    #[error(transparent)]
    Ignore(#[from] ignore::Error),
    #[error(transparent)]
    IoError(#[from] std::io::Error),
    #[error("Failed to build gitignore: {0}")]
    GitignoreBuilder(String),
    #[error("Invalid path: {0}")]
    InvalidPath(String),
}

fn canonicalize_lossy(path: &Path) -> PathBuf {
    dunce::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn should_skip_dir(name: &str) -> bool {
    ALWAYS_SKIP_DIRS.contains(&name)
}

/// Check if the platform supports efficient native recursive watching.
/// macOS (FSEvents) and Windows (ReadDirectoryChangesW) support recursive watching natively.
/// Linux (inotify) does not - it requires a watch descriptor per directory.
fn platform_supports_native_recursive() -> bool {
    cfg!(target_os = "macos") || cfg!(target_os = "windows")
}

/// The ignore rules under a watch root, matched the way git does: each
/// `.gitignore` relative to its own directory, the closest one that has an
/// opinion deciding, and `.git/info/exclude` below all of them.
struct IgnoreRules {
    /// One matcher per `.gitignore`, deepest directory first.
    per_dir: Vec<Gitignore>,
    exclude: Gitignore,
}

impl IgnoreRules {
    /// `path` must be absolute (canonical, like the roots the rules were
    /// built from).
    fn is_ignored(&self, path: &Path, is_dir: bool) -> bool {
        for gi in self.per_dir.iter().chain(std::iter::once(&self.exclude)) {
            // A directory's own .gitignore doesn't apply to the directory.
            if path == gi.path() || !path.starts_with(gi.path()) {
                continue;
            }
            let matched = gi.matched_path_or_any_parents(path, is_dir);
            if matched.is_ignore() {
                return true;
            }
            if matched.is_whitelist() {
                return false;
            }
        }
        false
    }
}

fn build_gitignore_set(root: &Path) -> Result<IgnoreRules, FilesystemWatcherError> {
    let mut gitignore_files = Vec::new();

    // Walk once to collect all .gitignore files under root
    // Use git_ignore(true) to avoid walking into gitignored directories
    WalkBuilder::new(root)
        .follow_links(false)
        .hidden(false) // we *want* to see .gitignore
        .git_ignore(true) // Respect gitignore to skip heavy directories
        .filter_entry(|entry| {
            let is_dir = entry.file_type().map(|ft| ft.is_dir()).unwrap_or(false);

            // Skip .git directory
            if is_dir
                && let Some(name) = entry.file_name().to_str()
                && should_skip_dir(name)
            {
                return false;
            }

            // only recurse into directories and .gitignore files
            is_dir
                || entry
                    .file_name()
                    .to_str()
                    .is_some_and(|name| name == ".gitignore")
        })
        .build()
        .try_for_each(|result| {
            // everything that is not a directory and is named .gitignore
            match result {
                Ok(dir_entry) => {
                    if !dir_entry.file_type().map(|ft| ft.is_dir()).unwrap_or(false) {
                        gitignore_files.push(dir_entry.into_path());
                    }
                    Ok(())
                }
                Err(err)
                    if err.io_error().is_some_and(|io_err| {
                        io_err.kind() == std::io::ErrorKind::PermissionDenied
                    }) =>
                {
                    // Skip entries we don't have permission to read
                    tracing::warn!("Permission denied reading path: {}", err);
                    Ok(())
                }
                Err(e) => Err(FilesystemWatcherError::Ignore(e)),
            }
        })?;

    let mut per_dir = gitignore_files
        .iter()
        .filter_map(|file| file.parent().map(|dir| (dir, file)))
        .map(|(dir, file)| {
            let mut builder = GitignoreBuilder::new(dir);
            builder.add(file);
            builder.build()
        })
        .collect::<Result<Vec<_>, _>>()?;
    per_dir.sort_by_key(|gi| std::cmp::Reverse(gi.path().components().count()));

    // Optionally include repo-local excludes
    let mut exclude = GitignoreBuilder::new(root);
    let info_exclude = root.join(".git/info/exclude");
    if info_exclude.exists() {
        exclude.add(info_exclude);
    }

    Ok(IgnoreRules {
        per_dir,
        exclude: exclude.build()?,
    })
}

fn path_allowed(path: &Path, gi: &IgnoreRules, canonical_root: &Path) -> bool {
    let canonical_path = canonicalize_lossy(path);

    // Convert absolute path to relative path from the gitignore root
    let relative_path = match canonical_path.strip_prefix(canonical_root) {
        Ok(rel_path) => rel_path,
        Err(_) => {
            // Path is outside the watched root, don't ignore it
            return true;
        }
    };

    // Check if path is inside any of the always-skip directories
    if let Some(parent) = relative_path.parent() {
        for component in parent.components() {
            if let std::path::Component::Normal(name) = component
                && let Some(name_str) = name.to_str()
                && should_skip_dir(name_str)
            {
                return false;
            }
        }
    }

    let is_dir = if let Ok(metadata) = std::fs::metadata(&canonical_path) {
        metadata.is_dir()
    } else {
        // File may already be gone (e.g., remove event). Fall back to the
        // old extension heuristic so directory-only rules still match.
        // FIXME: capture file-type information earlier (e.g., when we add
        // watches) so we don't have to guess after the fact.
        relative_path.extension().is_none()
    };
    !gi.is_ignored(&canonical_path, is_dir)
}

fn debounced_should_forward(
    event: &DebouncedEvent,
    gi: &IgnoreRules,
    canonical_root: &Path,
) -> bool {
    // DebouncedEvent is a struct that wraps the underlying notify::Event
    if event.kind.is_access() {
        // Ignore access events
        return false;
    }
    // We can check its paths field to determine if the event should be forwarded
    event
        .paths
        .iter()
        .all(|path| path_allowed(path, gi, canonical_root))
}

/// Represents a directory to watch with its recursive mode.
#[derive(Debug, Clone)]
struct WatchTarget {
    path: PathBuf,
    recursive: RecursiveMode,
}

#[derive(Default)]
struct WatchedDirs {
    all: HashSet<PathBuf>,
    recursive: HashSet<PathBuf>,
}

impl WatchedDirs {
    fn contains(&self, path: &Path) -> bool {
        self.all.contains(path)
    }

    fn has_recursive_cover(&self, path: &Path) -> bool {
        self.recursive
            .iter()
            .any(|ancestor| ancestor != path && path.starts_with(ancestor))
    }

    fn insert(&mut self, path: PathBuf, mode: RecursiveMode) {
        if matches!(mode, RecursiveMode::Recursive) {
            self.recursive.insert(path.clone());
        } else {
            self.recursive.remove(&path);
        }
        self.all.insert(path);
    }

    fn remove_dir_and_children<F>(&mut self, prefix: &Path, f: F)
    where
        F: FnMut(&Path),
    {
        self.remove_with_prefix(prefix, true, f);
    }

    fn remove_children_only<F>(&mut self, prefix: &Path, f: F)
    where
        F: FnMut(&Path),
    {
        self.remove_with_prefix(prefix, false, f);
    }

    fn remove_with_prefix<F>(&mut self, prefix: &Path, include_prefix: bool, mut f: F)
    where
        F: FnMut(&Path),
    {
        let to_remove: Vec<PathBuf> = self
            .all
            .iter()
            .filter(|path| path.starts_with(prefix) && (include_prefix || *path != prefix))
            .cloned()
            .collect();

        for path in to_remove {
            self.all.remove(&path);
            self.recursive.remove(&path);
            f(&path);
        }
    }
}

/// Check if a directory or any of its descendants has gitignored directories.
/// Used on macOS/Windows to determine if we can watch recursively.
///
/// This checks recursively to ensure we don't use Recursive mode on a directory
/// that has gitignored descendants (e.g., packages/app1/node_modules).
fn has_ignored_descendants(
    dir: &Path,
    gi: &IgnoreRules,
    canonical_root: &Path,
    allowed_dirs: &std::collections::HashSet<PathBuf>,
    cache: &mut HashMap<PathBuf, bool>,
) -> bool {
    let key = dir.to_path_buf();
    if let Some(&cached) = cache.get(&key) {
        return cached;
    }

    // Read immediate children
    let result = (|| {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return false;
        };

        for entry in entries.flatten() {
            let Ok(file_type) = entry.file_type() else {
                continue;
            };

            if !file_type.is_dir() {
                continue;
            }

            let path = entry.path();

            // Check if this subdirectory should be skipped
            if let Some(name) = path.file_name().and_then(|n| n.to_str())
                && should_skip_dir(name)
            {
                return true;
            }

            // If it's not in allowed_dirs, it means WalkBuilder skipped it (gitignored)
            if !allowed_dirs.contains(&path) && !path_allowed(&path, gi, canonical_root) {
                return true;
            }

            if has_ignored_descendants(&path, gi, canonical_root, allowed_dirs, cache) {
                return true;
            }
        }
        false
    })();

    cache.insert(key, result);
    result
}

/// Collect directories to watch, respecting gitignore and excluding .git.
/// On macOS/Windows, use recursive mode for directories without ignored subdirectories.
/// On Linux, use non-recursive mode for all directories.
fn collect_watch_directories(root: &Path, gi: &IgnoreRules) -> Vec<WatchTarget> {
    let use_recursive = platform_supports_native_recursive();

    let mut allowed_dirs: Vec<PathBuf> = WalkBuilder::new(root)
        .follow_links(false)
        .hidden(false)
        .git_ignore(true) // Respect gitignore to skip node_modules, target, etc.
        .filter_entry(|entry| {
            let is_dir = entry.file_type().map(|ft| ft.is_dir()).unwrap_or(false);
            if !is_dir {
                return false;
            }

            if let Some(name) = entry.file_name().to_str()
                && should_skip_dir(name)
            {
                return false;
            }

            true
        })
        .build()
        .filter_map(|result| result.ok())
        .filter(|entry| entry.file_type().map(|ft| ft.is_dir()).unwrap_or(false))
        .map(|entry| entry.into_path())
        .collect();

    allowed_dirs.sort();

    let allowed_dirs_set: HashSet<PathBuf> = allowed_dirs.iter().cloned().collect();
    let mut ignored_cache = HashMap::new();
    let mut ancestor_stack: Vec<(PathBuf, bool)> = Vec::new();

    allowed_dirs
        .into_iter()
        .filter_map(|path| {
            while ancestor_stack
                .last()
                .is_some_and(|(ancestor, _)| !path.starts_with(ancestor))
            {
                ancestor_stack.pop();
            }

            if ancestor_stack
                .last()
                .is_some_and(|(_, is_recursive)| *is_recursive)
            {
                return None;
            }

            let recursive_mode = if use_recursive {
                if has_ignored_descendants(&path, gi, root, &allowed_dirs_set, &mut ignored_cache) {
                    RecursiveMode::NonRecursive
                } else {
                    RecursiveMode::Recursive
                }
            } else {
                RecursiveMode::NonRecursive
            };

            let is_recursive = matches!(recursive_mode, RecursiveMode::Recursive);
            ancestor_stack.push((path.clone(), is_recursive));

            Some(WatchTarget {
                path,
                recursive: recursive_mode,
            })
        })
        .collect()
}

/// Helper to determine watch mode for a directory (used for dynamically added directories).
/// This does a simple check of immediate children only, since we don't have the full
/// allowed_dirs set at runtime.
fn determine_watch_mode(path: &Path, gi: &IgnoreRules, canonical_root: &Path) -> RecursiveMode {
    if !platform_supports_native_recursive() {
        return RecursiveMode::NonRecursive;
    }

    let Ok(entries) = std::fs::read_dir(path) else {
        return RecursiveMode::Recursive;
    };

    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };

        if !file_type.is_dir() {
            continue;
        }

        let child_path = entry.path();

        if let Some(name) = child_path.file_name().and_then(|n| n.to_str())
            && should_skip_dir(name)
        {
            return RecursiveMode::NonRecursive;
        }

        if !path_allowed(&child_path, gi, canonical_root) {
            return RecursiveMode::NonRecursive;
        }
    }

    RecursiveMode::Recursive
}

/// Add a watch for a newly created directory
fn add_directory_watch(
    debouncer: &mut Debouncer<RecommendedWatcher, RecommendedCache>,
    watched_dirs: &mut WatchedDirs,
    dir_path: &Path,
    gi: &IgnoreRules,
    canonical_root: &Path,
) {
    let canonical_dir = canonicalize_lossy(dir_path);

    if !path_allowed(&canonical_dir, gi, canonical_root) {
        return;
    }

    if watched_dirs.contains(&canonical_dir) || watched_dirs.has_recursive_cover(&canonical_dir) {
        return;
    }

    let mode = determine_watch_mode(&canonical_dir, gi, canonical_root);

    if let Err(e) = debouncer.watch(&canonical_dir, mode) {
        tracing::warn!("Failed to watch new directory {:?}: {}", canonical_dir, e);
    } else {
        if matches!(mode, RecursiveMode::Recursive) {
            watched_dirs.remove_children_only(&canonical_dir, |child| {
                if let Err(err) = debouncer.unwatch(child) {
                    tracing::warn!("Could not unwatch covered directory {:?}: {}", child, err);
                }
            });
        }

        watched_dirs.insert(canonical_dir, mode);
    }
}

/// Remove a watch for a deleted directory
fn remove_directory_watch(
    debouncer: &mut Debouncer<RecommendedWatcher, RecommendedCache>,
    watched_dirs: &mut WatchedDirs,
    dir_path: &Path,
) {
    let canonical_dir = canonicalize_lossy(dir_path);

    watched_dirs.remove_dir_and_children(&canonical_dir, |path| {
        if let Err(e) = debouncer.unwatch(path) {
            tracing::warn!("Could not unwatch deleted directory {:?}: {}", path, e);
        }
    });
}

pub fn async_watcher(root: PathBuf) -> Result<WatcherComponents, FilesystemWatcherError> {
    let canonical_root = canonicalize_lossy(&root);
    let gi_set = Arc::new(build_gitignore_set(&canonical_root)?);
    // NOTE: changes to .gitignore aren’t picked up until the watcher is rebuilt.
    // Recomputing on every change would require rebuilding the full watcher fleet.

    let (mut raw_tx, mut raw_rx) = channel::<DebounceEventResult>(64);
    let (mut filtered_tx, filtered_rx) = channel::<DebounceEventResult>(64);

    let gi_clone = gi_set.clone();
    let root_for_task = canonical_root.clone();

    let debouncer_unwrapped = new_debouncer(
        Duration::from_millis(200),
        None,
        move |res: DebounceEventResult| {
            futures::executor::block_on(async {
                raw_tx.send(res).await.ok();
            });
        },
    )?;

    let debouncer = Arc::new(Mutex::new(debouncer_unwrapped));
    let debouncer_for_init = debouncer.clone();
    let debouncer_for_task = Arc::downgrade(&debouncer);

    let watched_dirs: Arc<Mutex<WatchedDirs>> = Arc::new(Mutex::new(WatchedDirs::default()));
    let watched_dirs_for_task = watched_dirs.clone();

    let watch_targets = collect_watch_directories(&canonical_root, &gi_set);
    {
        let mut debouncer_guard = debouncer_for_init.lock().unwrap();
        let mut watched = watched_dirs.lock().unwrap();

        for target in &watch_targets {
            if let Err(e) = debouncer_guard.watch(&target.path, target.recursive) {
                tracing::warn!("Failed to watch {:?}: {}", target.path, e);
            } else {
                watched.insert(target.path.clone(), target.recursive);
            }
        }
    }

    std::thread::spawn(move || {
        while let Some(result) = futures::executor::block_on(async { raw_rx.next().await }) {
            let Some(debouncer_arc) = debouncer_for_task.upgrade() else {
                break;
            };

            match result {
                Ok(events) => {
                    let mut debouncer_guard = debouncer_arc.lock().unwrap();
                    let mut watched = watched_dirs_for_task.lock().unwrap();

                    for event in &events {
                        if event.kind.is_create() {
                            for path in &event.paths {
                                if path.is_dir() {
                                    add_directory_watch(
                                        &mut debouncer_guard,
                                        &mut watched,
                                        path,
                                        &gi_clone,
                                        &root_for_task,
                                    );
                                }
                            }
                        } else if event.kind.is_remove() {
                            for path in &event.paths {
                                remove_directory_watch(&mut debouncer_guard, &mut watched, path);
                            }
                        } else if let EventKind::Modify(ModifyKind::Name(mode)) = &event.kind {
                            match mode {
                                RenameMode::From => {
                                    for path in &event.paths {
                                        remove_directory_watch(
                                            &mut debouncer_guard,
                                            &mut watched,
                                            path,
                                        );
                                    }
                                }
                                RenameMode::To => {
                                    for path in &event.paths {
                                        if path.is_dir() {
                                            add_directory_watch(
                                                &mut debouncer_guard,
                                                &mut watched,
                                                path,
                                                &gi_clone,
                                                &root_for_task,
                                            );
                                        }
                                    }
                                }
                                RenameMode::Both => {
                                    if let Some((from, rest)) = event.paths.split_first() {
                                        remove_directory_watch(
                                            &mut debouncer_guard,
                                            &mut watched,
                                            from,
                                        );

                                        if let Some(to) = rest.last()
                                            && to.is_dir()
                                        {
                                            add_directory_watch(
                                                &mut debouncer_guard,
                                                &mut watched,
                                                to,
                                                &gi_clone,
                                                &root_for_task,
                                            );
                                        }
                                    }
                                }
                                RenameMode::Any | RenameMode::Other => {
                                    for path in &event.paths {
                                        remove_directory_watch(
                                            &mut debouncer_guard,
                                            &mut watched,
                                            path,
                                        );
                                    }

                                    for path in &event.paths {
                                        if path.is_dir() {
                                            add_directory_watch(
                                                &mut debouncer_guard,
                                                &mut watched,
                                                path,
                                                &gi_clone,
                                                &root_for_task,
                                            );
                                        }
                                    }
                                }
                            }
                        }
                    }

                    drop(debouncer_guard);
                    drop(watched);

                    let filtered_events: Vec<DebouncedEvent> = events
                        .into_iter()
                        .filter(|ev| debounced_should_forward(ev, &gi_set, &root_for_task))
                        .collect();

                    if !filtered_events.is_empty() {
                        futures::executor::block_on(async {
                            filtered_tx.send(Ok(filtered_events)).await.ok();
                        });
                    }
                }
                Err(errors) => {
                    futures::executor::block_on(async {
                        filtered_tx.send(Err(errors)).await.ok();
                    });
                }
            }
        }
    });

    Ok((debouncer, filtered_rx, canonical_root))
}

#[cfg(test)]
mod tests {
    use std::{fs, time::Instant};

    use notify::{
        Event,
        event::{AccessKind, CreateKind, DataChange},
    };
    use tempfile::TempDir;

    use super::*;

    /// A temp dir and its canonical path (what `async_watcher` and the
    /// gitignore matcher work with).
    fn temp_root() -> (TempDir, PathBuf) {
        let dir = TempDir::new().unwrap();
        let root = dunce::canonicalize(dir.path()).unwrap();
        (dir, root)
    }

    fn write(path: &Path, contents: &str) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, contents).unwrap();
    }

    fn allowed(root: &Path, rel: &str) -> bool {
        let gi = build_gitignore_set(root).unwrap();
        path_allowed(&root.join(rel), &gi, root)
    }

    fn event(kind: EventKind, paths: &[PathBuf]) -> DebouncedEvent {
        let mut e = Event::new(kind);
        for p in paths {
            e = e.add_path(p.clone());
        }
        DebouncedEvent::new(e, Instant::now())
    }

    fn modify() -> EventKind {
        EventKind::Modify(ModifyKind::Data(DataChange::Content))
    }

    // --- gitignore / path filtering -------------------------------------------

    #[test]
    fn root_gitignore_rules_apply() {
        let (_d, root) = temp_root();
        write(&root.join(".gitignore"), "*.log\nsecret.txt\n");
        write(&root.join("app.log"), "");
        write(&root.join("src/deep/trace.log"), "");
        write(&root.join("secret.txt"), "");
        write(&root.join("src/main.rs"), "");

        assert!(!allowed(&root, "app.log"));
        assert!(!allowed(&root, "src/deep/trace.log"));
        assert!(!allowed(&root, "secret.txt"));
        assert!(allowed(&root, "src/main.rs"));
        assert!(allowed(&root, ".gitignore"));
    }

    #[test]
    fn nested_gitignore_applies_only_below_its_directory() {
        let (_d, root) = temp_root();
        write(&root.join("pkg/.gitignore"), "*.tmp\n");
        write(&root.join("pkg/a.tmp"), "");
        write(&root.join("pkg/sub/b.tmp"), "");
        write(&root.join("top.tmp"), "");

        assert!(!allowed(&root, "pkg/a.tmp"));
        assert!(!allowed(&root, "pkg/sub/b.tmp"));
    }

    // A nested file's patterns apply below its own directory only, anchored
    // ones relative to it: `pkg/.gitignore: *.tmp` must not hide `top.tmp`,
    // and its `/gen` means `pkg/gen/`, not the root's `gen/`.
    #[test]
    fn nested_gitignore_does_not_leak_to_the_rest_of_the_tree() {
        let (_d, root) = temp_root();
        write(&root.join("pkg/.gitignore"), "*.tmp\n/gen\n");
        write(&root.join("top.tmp"), "");
        write(&root.join("gen/code.rs"), "");
        write(&root.join("pkg/gen/code.rs"), "");

        assert!(allowed(&root, "top.tmp"));
        assert!(allowed(&root, "gen/code.rs"));
        assert!(!allowed(&root, "pkg/gen/code.rs"));
    }

    // The closest .gitignore with an opinion decides, as in git: a nested
    // negation re-includes what the root ignores, for that directory only.
    #[test]
    fn nested_gitignore_overrides_the_root_one() {
        let (_d, root) = temp_root();
        write(&root.join(".gitignore"), "*.log\n");
        write(&root.join("pkg/.gitignore"), "!keep.log\n");
        write(&root.join("pkg/keep.log"), "");
        write(&root.join("pkg/other.log"), "");
        write(&root.join("keep.log"), "");

        assert!(allowed(&root, "pkg/keep.log"));
        assert!(!allowed(&root, "pkg/other.log"));
        assert!(!allowed(&root, "keep.log"));
    }

    #[test]
    fn git_info_exclude_is_respected() {
        let (_d, root) = temp_root();
        write(&root.join(".git/info/exclude"), "local-only.txt\n");
        write(&root.join("local-only.txt"), "");
        write(&root.join("shared.txt"), "");

        assert!(!allowed(&root, "local-only.txt"));
        assert!(allowed(&root, "shared.txt"));
    }

    #[test]
    fn directory_only_rule_matches_dirs_and_their_contents_not_files() {
        let (_d, root) = temp_root();
        write(&root.join(".gitignore"), "build/\n");
        write(&root.join("build/out.o"), "");
        write(&root.join("src/build"), ""); // a *file* named build

        assert!(!allowed(&root, "build"));
        assert!(!allowed(&root, "build/out.o"));
        assert!(!allowed(&root, "build/not-yet-created.o"));
        assert!(allowed(&root, "src/build"));
    }

    #[test]
    fn negation_re_includes_a_path() {
        let (_d, root) = temp_root();
        write(&root.join(".gitignore"), "*.env\n!keep.env\n");
        write(&root.join("prod.env"), "");
        write(&root.join("keep.env"), "");

        assert!(!allowed(&root, "prod.env"));
        assert!(allowed(&root, "keep.env"));
    }

    #[test]
    fn always_skip_dirs_are_filtered_without_any_gitignore() {
        let (_d, root) = temp_root();
        write(&root.join(".git/HEAD"), "ref: refs/heads/main\n");
        write(&root.join("node_modules/pkg/index.js"), "");
        write(&root.join("web/node_modules/x.js"), "");
        write(&root.join("src/lib.rs"), "");

        assert!(ALWAYS_SKIP_DIRS.contains(&".git"));
        assert!(ALWAYS_SKIP_DIRS.contains(&"node_modules"));
        assert!(!allowed(&root, ".git/HEAD"));
        assert!(!allowed(&root, ".git/objects/ab/cdef"));
        assert!(!allowed(&root, "node_modules/pkg/index.js"));
        assert!(!allowed(&root, "web/node_modules/x.js"));
        assert!(allowed(&root, "src/lib.rs"));
    }

    #[test]
    fn paths_outside_root_are_allowed() {
        let (_d, root) = temp_root();
        write(&root.join(".gitignore"), "*.log\n");
        let (_other, elsewhere) = temp_root();
        write(&elsewhere.join("x.log"), "");

        let gi = build_gitignore_set(&root).unwrap();
        assert!(path_allowed(&elsewhere.join("x.log"), &gi, &root));
    }

    #[test]
    fn removed_paths_use_the_extension_heuristic() {
        let (_d, root) = temp_root();
        write(&root.join(".gitignore"), "dist/\n");
        let gi = build_gitignore_set(&root).unwrap();

        // Neither exists: an extension-less path is guessed to be a directory,
        // so the directory-only rule matches; with an extension it's a file.
        assert!(!path_allowed(&root.join("dist"), &gi, &root));
        assert!(!path_allowed(&root.join("dist/bundle.js"), &gi, &root));
        assert!(path_allowed(&root.join("sub/dist.js"), &gi, &root));
    }

    #[test]
    fn access_events_are_dropped() {
        let (_d, root) = temp_root();
        let gi = build_gitignore_set(&root).unwrap();
        let ev = event(EventKind::Access(AccessKind::Any), &[root.join("a.rs")]);
        assert!(!debounced_should_forward(&ev, &gi, &root));
        let ev = event(modify(), &[root.join("a.rs")]);
        assert!(debounced_should_forward(&ev, &gi, &root));
    }

    #[test]
    fn event_is_forwarded_only_if_all_paths_are_allowed() {
        let (_d, root) = temp_root();
        write(&root.join(".gitignore"), "*.log\n");
        let gi = build_gitignore_set(&root).unwrap();

        let ok = event(modify(), &[root.join("a.rs"), root.join("b.rs")]);
        assert!(debounced_should_forward(&ok, &gi, &root));

        // e.g. a rename from an allowed name to an ignored one
        let mixed = event(
            EventKind::Modify(ModifyKind::Name(RenameMode::Both)),
            &[root.join("a.rs"), root.join("a.log")],
        );
        assert!(!debounced_should_forward(&mixed, &gi, &root));

        let in_git = event(
            EventKind::Create(CreateKind::File),
            &[root.join(".git/index.lock")],
        );
        assert!(!debounced_should_forward(&in_git, &gi, &root));
    }

    // --- WatchedDirs ----------------------------------------------------------

    fn removed_by(f: impl FnOnce(&mut Vec<PathBuf>)) -> Vec<PathBuf> {
        let mut v = Vec::new();
        f(&mut v);
        v.sort();
        v
    }

    #[test]
    fn watched_dirs_recursive_cover() {
        let mut w = WatchedDirs::default();
        w.insert(PathBuf::from("/r/a"), RecursiveMode::Recursive);
        w.insert(PathBuf::from("/r/b"), RecursiveMode::NonRecursive);

        assert!(w.contains(Path::new("/r/a")));
        assert!(w.has_recursive_cover(Path::new("/r/a/x")));
        assert!(w.has_recursive_cover(Path::new("/r/a/x/y")));
        // A directory doesn't cover itself, and component-wise prefix only.
        assert!(!w.has_recursive_cover(Path::new("/r/a")));
        assert!(!w.has_recursive_cover(Path::new("/r/ab")));
        // Non-recursive watches cover nothing.
        assert!(!w.has_recursive_cover(Path::new("/r/b/x")));

        // Re-inserting as non-recursive drops the cover.
        w.insert(PathBuf::from("/r/a"), RecursiveMode::NonRecursive);
        assert!(!w.has_recursive_cover(Path::new("/r/a/x")));
        assert!(w.contains(Path::new("/r/a")));
    }

    #[test]
    fn watched_dirs_remove_dir_and_children() {
        let mut w = WatchedDirs::default();
        for p in ["/r/a", "/r/a/b", "/r/a/b/c", "/r/ab", "/r/z"] {
            w.insert(PathBuf::from(p), RecursiveMode::NonRecursive);
        }
        w.insert(PathBuf::from("/r/a/rec"), RecursiveMode::Recursive);

        let removed = removed_by(|v| {
            w.remove_dir_and_children(Path::new("/r/a"), |p| v.push(p.to_path_buf()))
        });
        assert_eq!(
            removed,
            ["/r/a", "/r/a/b", "/r/a/b/c", "/r/a/rec"]
                .map(PathBuf::from)
                .to_vec()
        );
        assert!(!w.contains(Path::new("/r/a")));
        assert!(!w.has_recursive_cover(Path::new("/r/a/rec/x")));
        assert!(w.contains(Path::new("/r/ab")));
        assert!(w.contains(Path::new("/r/z")));
    }

    #[test]
    fn watched_dirs_remove_children_only_keeps_the_parent() {
        let mut w = WatchedDirs::default();
        for p in ["/r/a", "/r/a/b", "/r/a/b/c", "/r/ab"] {
            w.insert(PathBuf::from(p), RecursiveMode::NonRecursive);
        }

        let removed =
            removed_by(|v| w.remove_children_only(Path::new("/r/a"), |p| v.push(p.to_path_buf())));
        assert_eq!(removed, ["/r/a/b", "/r/a/b/c"].map(PathBuf::from).to_vec());
        assert!(w.contains(Path::new("/r/a")));
        assert!(w.contains(Path::new("/r/ab")));

        // Removing something unknown is a no-op.
        let removed = removed_by(|v| {
            w.remove_dir_and_children(Path::new("/nope"), |p| v.push(p.to_path_buf()))
        });
        assert!(removed.is_empty());
    }

    // --- choosing what to watch -----------------------------------------------

    /// root/{src/{a,b},docs,build/out,node_modules/pkg,.git/objects,web/node_modules}
    /// with `build/` gitignored.
    fn sample_tree() -> (TempDir, PathBuf) {
        let (d, root) = temp_root();
        write(&root.join(".gitignore"), "build/\n");
        for dir in [
            "src/a",
            "src/b",
            "docs",
            "build/out",
            "node_modules/pkg",
            ".git/objects",
            "web/node_modules/x",
        ] {
            fs::create_dir_all(root.join(dir)).unwrap();
        }
        (d, root)
    }

    #[test]
    fn collect_watch_directories_skips_ignored_and_always_skipped_dirs() {
        let (_d, root) = sample_tree();
        let gi = build_gitignore_set(&root).unwrap();
        let targets = collect_watch_directories(&root, &gi);
        let mut paths: Vec<PathBuf> = targets.iter().map(|t| t.path.clone()).collect();
        paths.sort();

        for t in &targets {
            let rel = t.path.strip_prefix(&root).unwrap();
            for c in rel.components() {
                let name = c.as_os_str().to_str().unwrap();
                assert!(
                    !ALWAYS_SKIP_DIRS.contains(&name) && name != "build",
                    "should not watch {:?}",
                    t.path
                );
            }
        }

        #[cfg(target_os = "linux")]
        {
            let expected: Vec<PathBuf> = ["", "docs", "src", "src/a", "src/b", "web"]
                .iter()
                .map(|r| {
                    if r.is_empty() {
                        root.clone()
                    } else {
                        root.join(r)
                    }
                })
                .collect();
            assert_eq!(paths, expected);
            assert!(
                targets
                    .iter()
                    .all(|t| matches!(t.recursive, RecursiveMode::NonRecursive))
            );
        }

        #[cfg(any(target_os = "macos", target_os = "windows"))]
        {
            // The root has ignored descendants so it's non-recursive; clean
            // subtrees are covered by one recursive watch each.
            let mode = |rel: &str| {
                targets
                    .iter()
                    .find(|t| t.path == root.join(rel))
                    .map(|t| t.recursive)
            };
            assert!(paths.contains(&root));
            assert!(matches!(mode("src"), Some(RecursiveMode::Recursive)));
            assert!(mode("src/a").is_none());
            assert!(matches!(mode("web"), Some(RecursiveMode::NonRecursive)));
        }
    }

    #[test]
    fn determine_watch_mode_matches_platform() {
        let (_d, root) = sample_tree();
        let gi = build_gitignore_set(&root).unwrap();
        let src = determine_watch_mode(&root.join("src"), &gi, &root);
        let web = determine_watch_mode(&root.join("web"), &gi, &root);
        if platform_supports_native_recursive() {
            assert!(matches!(src, RecursiveMode::Recursive));
            assert!(matches!(web, RecursiveMode::NonRecursive));
        } else {
            assert!(matches!(src, RecursiveMode::NonRecursive));
            assert!(matches!(web, RecursiveMode::NonRecursive));
        }
    }

    #[test]
    fn has_ignored_descendants_finds_deep_ignored_dirs() {
        let (_d, root) = sample_tree();
        let gi = build_gitignore_set(&root).unwrap();
        let allowed: HashSet<PathBuf> = collect_watch_directories(&root, &gi)
            .into_iter()
            .map(|t| t.path)
            .collect();
        let mut cache = HashMap::new();
        assert!(has_ignored_descendants(
            &root, &gi, &root, &allowed, &mut cache
        ));
        assert!(has_ignored_descendants(
            &root.join("web"),
            &gi,
            &root,
            &allowed,
            &mut cache
        ));
        assert!(!has_ignored_descendants(
            &root.join("src"),
            &gi,
            &root,
            &allowed,
            &mut cache
        ));
        assert_eq!(cache.get(&root.join("src")), Some(&false));
    }

    // --- the real watcher (inotify) -------------------------------------------

    const EVENT_TIMEOUT: Duration = Duration::from_secs(5);

    /// Collects forwarded event paths until one satisfies `pred`, or times out.
    /// Returns every path seen, and whether `pred` was met.
    async fn collect_until(
        rx: &mut Receiver<DebounceEventResult>,
        pred: impl Fn(&Path) -> bool,
    ) -> (Vec<PathBuf>, bool) {
        let deadline = tokio::time::Instant::now() + EVENT_TIMEOUT;
        let mut seen = Vec::new();
        loop {
            match tokio::time::timeout_at(deadline, rx.next()).await {
                Ok(Some(Ok(events))) => {
                    let paths: Vec<PathBuf> =
                        events.into_iter().flat_map(|e| e.event.paths).collect();
                    let hit = paths.iter().any(|p| pred(p));
                    seen.extend(paths);
                    if hit {
                        return (seen, true);
                    }
                }
                Ok(Some(Err(errs))) => panic!("watcher error: {errs:?}"),
                Ok(None) | Err(_) => return (seen, false),
            }
        }
    }

    async fn expect_event(rx: &mut Receiver<DebounceEventResult>, path: &Path) -> Vec<PathBuf> {
        let (seen, hit) = collect_until(rx, |p| p == path).await;
        assert!(hit, "no event for {path:?}; saw {seen:?}");
        seen
    }

    /// Writes `sentinel`, waits for its event, and asserts nothing under
    /// `forbidden` was forwarded on the way.
    async fn expect_nothing_under(
        rx: &mut Receiver<DebounceEventResult>,
        forbidden: &Path,
        sentinel: &Path,
    ) {
        write(sentinel, "sentinel");
        let seen = expect_event(rx, sentinel).await;
        assert!(
            !seen.iter().any(|p| p.starts_with(forbidden)),
            "unexpected event under {forbidden:?}: {seen:?}"
        );
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn watcher_reports_writes_with_canonical_root() {
        let (dir, root) = temp_root();
        fs::create_dir_all(root.join("src")).unwrap();
        let (_deb, mut rx, canonical) = async_watcher(dir.path().to_path_buf()).unwrap();
        assert_eq!(canonical, root);

        write(&root.join("src/main.rs"), "fn main() {}");
        let seen = expect_event(&mut rx, &root.join("src/main.rs")).await;
        // diff_stream strips the canonical root off every forwarded path.
        assert!(seen.iter().all(|p| p.starts_with(&canonical)), "{seen:?}");
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn watcher_drops_gitignored_and_git_dir_writes() {
        let (_d, root) = temp_root();
        write(&root.join(".gitignore"), "target/\n*.log\n");
        fs::create_dir_all(root.join("target/debug")).unwrap();
        fs::create_dir_all(root.join(".git/refs")).unwrap();
        let (_deb, mut rx, _) = async_watcher(root.clone()).unwrap();

        write(&root.join("target/debug/app"), "bin");
        write(&root.join(".git/refs/HEAD"), "x");
        write(&root.join("debug.log"), "x");

        expect_nothing_under(&mut rx, &root.join("target"), &root.join("sentinel1.txt")).await;
        expect_nothing_under(&mut rx, &root.join(".git"), &root.join("sentinel2.txt")).await;
        expect_nothing_under(
            &mut rx,
            &root.join("debug.log"),
            &root.join("sentinel3.txt"),
        )
        .await;
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn watcher_watches_directories_created_after_startup() {
        let (_d, root) = temp_root();
        let (_deb, mut rx, _) = async_watcher(root.clone()).unwrap();

        let newdir = root.join("newdir");
        fs::create_dir(&newdir).unwrap();
        expect_event(&mut rx, &newdir).await;

        // The watch is added before the create event is forwarded.
        write(&newdir.join("inner.txt"), "hi");
        expect_event(&mut rx, &newdir.join("inner.txt")).await;

        // And one level further down.
        let nested = newdir.join("nested");
        fs::create_dir(&nested).unwrap();
        expect_event(&mut rx, &nested).await;
        write(&nested.join("deep.txt"), "hi");
        expect_event(&mut rx, &nested.join("deep.txt")).await;
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn watcher_drops_events_in_new_ignored_directories() {
        let (_d, root) = temp_root();
        write(&root.join(".gitignore"), "out/\n");
        let (_deb, mut rx, _) = async_watcher(root.clone()).unwrap();

        fs::create_dir(root.join("out")).unwrap();
        fs::create_dir(root.join("node_modules")).unwrap();
        write(&root.join("out/a.txt"), "x");
        write(&root.join("node_modules/b.js"), "x");
        expect_nothing_under(&mut rx, &root.join("out"), &root.join("sentinel.txt")).await;
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn watcher_watches_directories_renamed_in() {
        let (_d, root) = temp_root();
        let (_o, outside) = temp_root();
        write(&outside.join("moved/existing.txt"), "x");
        fs::create_dir_all(root.join("sub")).unwrap();
        let (_deb, mut rx, _) = async_watcher(root.clone()).unwrap();

        let dest = root.join("sub/moved");
        fs::rename(outside.join("moved"), &dest).unwrap();
        expect_event(&mut rx, &dest).await;

        write(&dest.join("after.txt"), "y");
        expect_event(&mut rx, &dest.join("after.txt")).await;
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn watcher_unwatches_directories_renamed_out() {
        let (_d, root) = temp_root();
        let (_o, outside) = temp_root();
        fs::create_dir_all(root.join("leaving")).unwrap();
        let (_deb, mut rx, _) = async_watcher(root.clone()).unwrap();

        fs::rename(root.join("leaving"), outside.join("gone")).unwrap();
        expect_event(&mut rx, &root.join("leaving")).await;

        // Writing in the moved-away directory must not show up as a
        // (stale) path under the root. (notify/inotify already guarantees
        // this; the unwatch bookkeeping is exercised by the round-trip and
        // delete-and-recreate tests below.)
        write(&outside.join("gone/x.txt"), "x");
        expect_nothing_under(&mut rx, &root.join("leaving"), &root.join("sentinel.txt")).await;
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn watcher_rewatches_directory_renamed_out_and_back() {
        let (_d, root) = temp_root();
        let (_o, outside) = temp_root();
        fs::create_dir_all(root.join("trip")).unwrap();
        let (_deb, mut rx, _) = async_watcher(root.clone()).unwrap();

        fs::rename(root.join("trip"), outside.join("trip")).unwrap();
        expect_event(&mut rx, &root.join("trip")).await;
        fs::rename(outside.join("trip"), root.join("trip")).unwrap();
        expect_event(&mut rx, &root.join("trip")).await;

        write(&root.join("trip/back.txt"), "x");
        expect_event(&mut rx, &root.join("trip/back.txt")).await;
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn watcher_follows_directory_renamed_within_root() {
        let (_d, root) = temp_root();
        fs::create_dir_all(root.join("old")).unwrap();
        let (_deb, mut rx, _) = async_watcher(root.clone()).unwrap();

        fs::rename(root.join("old"), root.join("new")).unwrap();
        expect_event(&mut rx, &root.join("new")).await;

        write(&root.join("new/inside.txt"), "x");
        expect_event(&mut rx, &root.join("new/inside.txt")).await;

        // The old name is free again; reusing it must be watched too.
        fs::create_dir(root.join("old")).unwrap();
        expect_event(&mut rx, &root.join("old")).await;
        write(&root.join("old/reused.txt"), "x");
        expect_event(&mut rx, &root.join("old/reused.txt")).await;
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn watcher_survives_directory_deletion_and_recreation() {
        let (_d, root) = temp_root();
        write(&root.join("doomed/sub/f.txt"), "x");
        let (_deb, mut rx, _) = async_watcher(root.clone()).unwrap();

        fs::remove_dir_all(root.join("doomed")).unwrap();
        expect_event(&mut rx, &root.join("doomed")).await;

        write(&root.join("after.txt"), "still here");
        expect_event(&mut rx, &root.join("after.txt")).await;

        // Same name again: must be watched afresh.
        fs::create_dir(root.join("doomed")).unwrap();
        expect_event(&mut rx, &root.join("doomed")).await;
        write(&root.join("doomed/again.txt"), "x");
        expect_event(&mut rx, &root.join("doomed/again.txt")).await;
    }
}
