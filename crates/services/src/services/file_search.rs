use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use dashmap::DashMap;
use db::models::{
    project::{Project, SearchMatchType, SearchResult},
    project_repo::ProjectRepo,
};
use fst::{Map, MapBuilder};
use git::GitService;
use ignore::WalkBuilder;
use moka::future::Cache;
use notify::{RecommendedWatcher, RecursiveMode};
use notify_debouncer_full::{DebounceEventResult, Debouncer, RecommendedCache, new_debouncer};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use thiserror::Error;
use tokio::sync::mpsc;
use tracing::{error, info, warn};
use ts_rs::TS;

use super::file_ranker::{FileRanker, FileStats};

/// Search mode for different use cases
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[derive(Default)]
pub enum SearchMode {
    #[default]
    TaskForm, // Default: exclude ignored files (clean results)
    Settings, // Include ignored files (for project config like .env)
}

/// Search query parameters for typed Axum extraction
#[derive(Debug, Clone, Deserialize)]
pub struct SearchQuery {
    pub q: String,
    #[serde(default)]
    pub mode: SearchMode,
}

/// FST-indexed file search result
#[derive(Clone, Debug)]
pub struct IndexedFile {
    pub path: String,
    pub is_file: bool,
    pub path_lowercase: Arc<str>,
    pub is_ignored: bool, // Track if file is gitignored
}

/// File index build result containing indexed files and FST map
#[derive(Debug)]
pub struct FileIndex {
    pub files: Vec<IndexedFile>,
    pub map: Map<Vec<u8>>,
}

/// Errors that can occur during file index building
#[derive(Error, Debug)]
pub enum FileIndexError {
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Fst(#[from] fst::Error),
    #[error(transparent)]
    Walk(#[from] ignore::Error),
    #[error(transparent)]
    StripPrefix(#[from] std::path::StripPrefixError),
}

/// Cached repository data with FST index and git stats
#[derive(Clone)]
pub struct CachedRepo {
    pub head_sha: String,
    pub fst_index: Map<Vec<u8>>,
    pub indexed_files: Vec<IndexedFile>,
    pub stats: Arc<FileStats>,
    pub build_ts: Instant,
}

/// Cache miss error
#[derive(Debug)]
pub enum CacheError {
    Miss,
    BuildError(String),
}

/// File search cache with FST indexing
pub struct FileSearchCache {
    cache: Cache<PathBuf, CachedRepo>,
    git_service: GitService,
    file_ranker: FileRanker,
    build_queue: mpsc::UnboundedSender<PathBuf>,
    /// One HEAD watcher per repository, kept for the life of the cache;
    /// dropping a debouncer stops it.
    watchers: DashMap<PathBuf, Debouncer<RecommendedWatcher, RecommendedCache>>,
}

impl FileSearchCache {
    pub fn new() -> Self {
        let (build_sender, build_receiver) = mpsc::unbounded_channel();

        // Create cache with 100MB limit and 1 hour TTL
        let cache = Cache::builder()
            .max_capacity(50) // Max 50 repos
            .time_to_live(Duration::from_secs(3600)) // 1 hour TTL
            .build();

        let cache_for_worker = cache.clone();
        let git_service = GitService::new();
        let file_ranker = FileRanker::new();

        // Spawn background worker
        let worker_git_service = git_service.clone();
        let worker_file_ranker = file_ranker.clone();
        tokio::spawn(async move {
            Self::background_worker(
                build_receiver,
                cache_for_worker,
                worker_git_service,
                worker_file_ranker,
            )
            .await;
        });

        Self {
            cache,
            git_service,
            file_ranker,
            build_queue: build_sender,
            watchers: DashMap::new(),
        }
    }

    /// Search files in repository using cache
    pub async fn search(
        &self,
        repo_path: &Path,
        query: &str,
        mode: SearchMode,
    ) -> Result<Vec<SearchResult>, CacheError> {
        let repo_path_buf = repo_path.to_path_buf();

        // Check if we have a valid cache entry
        if let Some(cached) = self.cache.get(&repo_path_buf).await
            && let Ok(head_info) = self.git_service.get_head_info(&repo_path_buf)
            && head_info.oid == cached.head_sha
        {
            // Cache hit - perform fast search with mode-based filtering
            return Ok(self.search_in_cache(&cached, query, mode).await);
        }

        // Cache miss - trigger background refresh and return error
        if let Err(e) = self.build_queue.send(repo_path_buf) {
            warn!("Failed to enqueue cache build: {}", e);
        }

        Err(CacheError::Miss)
    }

    /// Pre-warm cache for given repositories
    pub async fn warm_repos(&self, repo_paths: Vec<PathBuf>) -> Result<(), String> {
        for repo_path in repo_paths {
            if let Err(e) = self.build_queue.send(repo_path.clone()) {
                error!(
                    "Failed to enqueue repo for warming: {:?} - {}",
                    repo_path, e
                );
            }
        }
        Ok(())
    }

    /// Pre-warm cache for most active projects
    pub async fn warm_most_active(&self, db_pool: &SqlitePool, limit: i32) -> Result<(), String> {
        info!("Starting file search cache warming...");

        // Get most active projects
        let active_projects = Project::find_most_active(db_pool, limit)
            .await
            .map_err(|e| format!("Failed to fetch active projects: {e}"))?;

        if active_projects.is_empty() {
            info!("No active projects found, skipping cache warming");
            return Ok(());
        }

        // Collect all repository paths from active projects
        let mut repo_paths: Vec<PathBuf> = Vec::new();
        for project in &active_projects {
            let repos = ProjectRepo::find_repos_for_project(db_pool, project.id)
                .await
                .map_err(|e| format!("Failed to fetch repositories for project: {e}"))?;
            for repo in repos {
                repo_paths.push(repo.path);
            }
        }

        if repo_paths.is_empty() {
            info!("No repositories found for active projects, skipping cache warming");
            return Ok(());
        }

        info!(
            "Warming cache for {} repositories: {:?}",
            repo_paths.len(),
            repo_paths
        );

        // Warm the cache
        self.warm_repos(repo_paths.clone())
            .await
            .map_err(|e| format!("Failed to warm cache: {e}"))?;

        // Setup watchers for active projects
        for repo_path in &repo_paths {
            if let Err(e) = self.setup_watcher(repo_path).await {
                warn!("Failed to setup watcher for {:?}: {}", repo_path, e);
            }
        }

        info!("File search cache warming completed");
        Ok(())
    }

    /// Search within cached index with mode-based filtering
    async fn search_in_cache(
        &self,
        cached: &CachedRepo,
        query: &str,
        mode: SearchMode,
    ) -> Vec<SearchResult> {
        let query_lower = query.to_lowercase();
        let mut results = Vec::new();

        // Search through indexed files with mode-based filtering
        for indexed_file in &cached.indexed_files {
            if let Some(match_type) = match_type_for(&indexed_file.path_lowercase, &query_lower) {
                // Apply mode-based filtering
                match mode {
                    SearchMode::TaskForm => {
                        // Exclude ignored files for task forms
                        if indexed_file.is_ignored {
                            continue;
                        }
                    }
                    SearchMode::Settings => {
                        // Include all files (including ignored) for project settings
                        // No filtering needed
                    }
                }

                results.push(SearchResult {
                    path: indexed_file.path.clone(),
                    is_file: indexed_file.is_file,
                    match_type,
                    score: 0,
                });
            }
        }

        // Apply git history-based ranking
        self.file_ranker.rerank(&mut results, &cached.stats);

        // Populate scores for sorted results
        for result in &mut results {
            result.score = self.file_ranker.calculate_score(result, &cached.stats);
        }

        // Limit to top 10 results
        results.truncate(10);
        results
    }

    /// Search files in a single repository with cache + fallback
    pub async fn search_repo(
        &self,
        repo_path: &Path,
        query: &str,
        mode: SearchMode,
    ) -> Result<Vec<SearchResult>, String> {
        let query = query.trim();
        if query.is_empty() {
            return Ok(vec![]);
        }

        // Try cache first
        match self.search(repo_path, query, mode.clone()).await {
            Ok(results) => Ok(results),
            Err(CacheError::Miss) | Err(CacheError::BuildError(_)) => {
                // Fall back to filesystem search
                self.search_files_no_cache(repo_path, query, mode).await
            }
        }
    }

    /// Fallback filesystem search when cache is not available
    async fn search_files_no_cache(
        &self,
        repo_path: &Path,
        query: &str,
        mode: SearchMode,
    ) -> Result<Vec<SearchResult>, String> {
        if !repo_path.exists() {
            return Err(format!("Path not found: {:?}", repo_path));
        }

        let mut results = Vec::new();
        let query_lower = query.to_lowercase();

        let walker = match mode {
            SearchMode::Settings => {
                // Settings mode: Include ignored files but exclude performance killers
                WalkBuilder::new(repo_path)
                    .git_ignore(false)
                    .git_global(false)
                    .git_exclude(false)
                    .hidden(false)
                    .filter_entry(|entry| {
                        let name = entry.file_name().to_string_lossy();
                        name != ".git"
                            && name != "node_modules"
                            && name != "target"
                            && name != "dist"
                            && name != "build"
                    })
                    .build()
            }
            SearchMode::TaskForm => WalkBuilder::new(repo_path)
                .git_ignore(true)
                .git_global(true)
                .git_exclude(true)
                .hidden(false)
                .filter_entry(|entry| {
                    let name = entry.file_name().to_string_lossy();
                    name != ".git"
                })
                .build(),
        };

        for result in walker {
            let entry = match result {
                Ok(e) => e,
                Err(_) => continue,
            };
            let path = entry.path();

            // Skip the root directory itself
            if path == repo_path {
                continue;
            }

            let relative_path = match path.strip_prefix(repo_path) {
                Ok(p) => p,
                Err(_) => continue,
            };
            let relative_path_str = relative_path.to_string_lossy().to_lowercase();

            if let Some(match_type) = match_type_for(&relative_path_str, &query_lower) {
                results.push(SearchResult {
                    path: relative_path.to_string_lossy().to_string(),
                    is_file: path.is_file(),
                    match_type,
                    score: 0,
                });
            }
        }

        // Apply git history-based ranking
        match self.file_ranker.get_stats(repo_path).await {
            Ok(stats) => {
                self.file_ranker.rerank(&mut results, &stats);
                // Populate scores for sorted results
                for result in &mut results {
                    result.score = self.file_ranker.calculate_score(result, &stats);
                }
            }
            Err(_) => {
                // Fallback to basic priority sorting
                results.sort_by(|a, b| {
                    let priority = |match_type: &SearchMatchType| match match_type {
                        SearchMatchType::FileName => 0,
                        SearchMatchType::DirectoryName => 1,
                        SearchMatchType::FullPath => 2,
                    };

                    priority(&a.match_type)
                        .cmp(&priority(&b.match_type))
                        .then_with(|| a.path.cmp(&b.path))
                });
            }
        }

        results.truncate(10);
        Ok(results)
    }

    /// Build cache entry for a repository
    async fn build_repo_cache(&self, repo_path: &Path) -> Result<CachedRepo, String> {
        let repo_path_buf = repo_path.to_path_buf();

        info!("Building cache for repo: {:?}", repo_path);

        // Get current HEAD
        let head_info = self
            .git_service
            .get_head_info(&repo_path_buf)
            .map_err(|e| format!("Failed to get HEAD info: {e}"))?;

        // Get git stats
        let stats = self
            .file_ranker
            .get_stats(repo_path)
            .await
            .map_err(|e| format!("Failed to get git stats: {e}"))?;

        // Build file index
        let file_index = Self::build_file_index(repo_path)
            .map_err(|e| format!("Failed to build file index: {e}"))?;

        Ok(CachedRepo {
            head_sha: head_info.oid,
            fst_index: file_index.map,
            indexed_files: file_index.files,
            stats,
            build_ts: Instant::now(),
        })
    }

    /// Build FST index from filesystem traversal using superset approach
    fn build_file_index(repo_path: &Path) -> Result<FileIndex, FileIndexError> {
        let mut indexed_files = Vec::new();
        let mut fst_keys = Vec::new();

        // Build superset walker - include ignored files but exclude .git and performance killers
        let mut builder = WalkBuilder::new(repo_path);
        builder
            .git_ignore(false) // Include all files initially
            .git_global(false)
            .git_exclude(false)
            .hidden(false) // Show hidden files like .env
            .filter_entry(|entry| {
                let name = entry.file_name().to_string_lossy();
                // Always exclude .git directories
                if name == ".git" {
                    return false;
                }
                // Exclude performance killers even when including ignored files
                if name == "node_modules" || name == "target" || name == "dist" || name == "build" {
                    return false;
                }
                true
            });

        let walker = builder.build();

        // Create a second walker for checking ignore status
        let ignore_walker = WalkBuilder::new(repo_path)
            .git_ignore(true) // This will tell us what's ignored
            .git_global(true)
            .git_exclude(true)
            .hidden(false)
            .filter_entry(|entry| {
                let name = entry.file_name().to_string_lossy();
                name != ".git"
            })
            .build();

        // Collect paths from ignore-aware walker to know what's NOT ignored
        let mut non_ignored_paths = std::collections::HashSet::new();
        for result in ignore_walker {
            if let Ok(entry) = result
                && let Ok(relative_path) = entry.path().strip_prefix(repo_path)
            {
                non_ignored_paths.insert(relative_path.to_path_buf());
            }
        }

        // Now walk all files and determine their ignore status
        for result in walker {
            let entry = result?;
            let path = entry.path();

            if path == repo_path {
                continue;
            }

            let relative_path = path.strip_prefix(repo_path)?;
            let relative_path_str = relative_path.to_string_lossy().to_string();
            let relative_path_lower = relative_path_str.to_lowercase();

            // Skip empty paths
            if relative_path_lower.is_empty() {
                continue;
            }

            // Determine if this file is ignored
            let is_ignored = !non_ignored_paths.contains(relative_path);

            let indexed_file = IndexedFile {
                path: relative_path_str,
                is_file: path.is_file(),
                path_lowercase: Arc::from(relative_path_lower.as_str()),
                is_ignored,
            };

            // Store the key for FST along with file index
            let file_index = indexed_files.len() as u64;
            fst_keys.push((relative_path_lower, file_index));
            indexed_files.push(indexed_file);
        }

        // Sort keys for FST (required for building)
        fst_keys.sort_by(|a, b| a.0.cmp(&b.0));

        // Remove duplicates (keep first occurrence)
        fst_keys.dedup_by(|a, b| a.0 == b.0);

        // Build FST
        let mut fst_builder = MapBuilder::memory();
        for (key, value) in fst_keys {
            fst_builder.insert(&key, value)?;
        }

        let fst_map = fst_builder.into_map();
        Ok(FileIndex {
            files: indexed_files,
            map: fst_map,
        })
    }

    /// Background worker for cache building
    async fn background_worker(
        mut build_receiver: mpsc::UnboundedReceiver<PathBuf>,
        cache: Cache<PathBuf, CachedRepo>,
        git_service: GitService,
        file_ranker: FileRanker,
    ) {
        while let Some(repo_path) = build_receiver.recv().await {
            let cache_builder = FileSearchCache {
                cache: cache.clone(),
                git_service: git_service.clone(),
                file_ranker: file_ranker.clone(),
                build_queue: mpsc::unbounded_channel().0, // Dummy sender
                watchers: DashMap::new(),
            };

            match cache_builder.build_repo_cache(&repo_path).await {
                Ok(cached_repo) => {
                    cache.insert(repo_path.clone(), cached_repo).await;
                    info!("Successfully cached repo: {:?}", repo_path);
                }
                Err(e) => {
                    error!("Failed to cache repo {:?}: {}", repo_path, e);
                }
            }
        }
    }

    /// Setup file watcher for repository
    pub async fn setup_watcher(&self, repo_path: &Path) -> Result<(), String> {
        let repo_path_buf = repo_path.to_path_buf();

        if self.watchers.contains_key(&repo_path_buf) {
            return Ok(()); // Already watching
        }

        let git_dir = repo_path.join(".git");
        if !git_dir.exists() {
            return Err("Not a git repository".to_string());
        }

        let build_queue = self.build_queue.clone();
        let watched_path = repo_path_buf.clone();

        let (tx, mut rx) = mpsc::unbounded_channel();

        let mut debouncer = new_debouncer(
            Duration::from_millis(500),
            None,
            move |res: DebounceEventResult| {
                if let Ok(events) = res {
                    for event in events {
                        // Check if any path contains HEAD file
                        for path in &event.event.paths {
                            if path.file_name().is_some_and(|name| name == "HEAD") {
                                if let Err(e) = tx.send(()) {
                                    error!("Failed to send HEAD change event: {}", e);
                                }
                                break;
                            }
                        }
                    }
                }
            },
        )
        .map_err(|e| format!("Failed to create file watcher: {e}"))?;

        // Watch the directory, not the HEAD file: git replaces HEAD by renaming
        // HEAD.lock over it, which ends a watch on the file itself after the
        // first change. The callback filters for HEAD.
        debouncer
            .watch(&git_dir, RecursiveMode::NonRecursive)
            .map_err(|e| format!("Failed to watch HEAD file: {e}"))?;

        self.watchers.insert(repo_path_buf, debouncer);

        // Spawn task to handle HEAD changes. It ends when the debouncer (and
        // with it `tx`) is dropped.
        tokio::spawn(async move {
            while rx.recv().await.is_some() {
                info!("HEAD changed for repo: {:?}", watched_path);
                if let Err(e) = build_queue.send(watched_path.clone()) {
                    error!("Failed to enqueue cache refresh: {}", e);
                }
            }
        });

        info!("Setup file watcher for repo: {:?}", repo_path);
        Ok(())
    }
}

/// How `query_lower` matches a repo-relative, lowercased path, if at all: in
/// the entry's own name, in its parent directory's name, or elsewhere in the
/// path. The query is not known when the index is built, so both the cached
/// and the uncached search classify matches here, at query time.
fn match_type_for(relative_path_lower: &str, query_lower: &str) -> Option<SearchMatchType> {
    if !relative_path_lower.contains(query_lower) {
        return None;
    }
    let path = Path::new(relative_path_lower);
    let name_contains = |p: Option<&Path>| {
        p.and_then(Path::file_name)
            .is_some_and(|name| name.to_string_lossy().contains(query_lower))
    };
    Some(if name_contains(Some(path)) {
        SearchMatchType::FileName
    } else if name_contains(path.parent()) {
        SearchMatchType::DirectoryName
    } else {
        SearchMatchType::FullPath
    })
}

impl Default for FileSearchCache {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use std::{collections::BTreeSet, fs};

    use db::models::{
        project::CreateProject,
        repo::Repo,
        task::{CreateTask, Task},
        workspace::{CreateWorkspace, Workspace},
    };
    use tempfile::TempDir;
    use uuid::Uuid;

    use super::*;

    struct TestRepo {
        _dir: TempDir,
        path: PathBuf,
        git: GitService,
    }

    fn write(repo: &Path, rel: &str, content: &str) {
        let path = repo.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    /// A committed repo with sources, a gitignored `.env` and `logs/`, and the
    /// directories the index always skips (`node_modules`, `target`).
    fn test_repo() -> TestRepo {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("repo");
        let git = GitService::new();
        git.initialize_repo_with_main_branch(&path).unwrap();
        {
            let r = git2::Repository::open(&path).unwrap();
            let mut cfg = r.config().unwrap();
            cfg.set_str("user.name", "Test").unwrap();
            cfg.set_str("user.email", "test@example.com").unwrap();
        }
        write(&path, ".gitignore", ".env\nlogs/\n");
        write(&path, "README.md", "hi\n");
        write(&path, "src/main.rs", "fn main() {}\n");
        write(&path, "src/components/Button.tsx", "export {}\n");
        git.commit(&path, "initial").unwrap();
        write(&path, ".env", "SECRET=1\n");
        write(&path, "logs/app.log", "log\n");
        write(&path, "node_modules/pkg/env.js", "x\n");
        write(&path, "target/debug/env-out", "x\n");
        TestRepo {
            _dir: dir,
            path,
            git,
        }
    }

    fn paths(results: &[SearchResult]) -> BTreeSet<String> {
        results.iter().map(|r| r.path.clone()).collect()
    }

    fn find<'a>(results: &'a [SearchResult], path: &str) -> &'a SearchResult {
        results
            .iter()
            .find(|r| r.path == path)
            .unwrap_or_else(|| panic!("{path} not in {:?}", paths(results)))
    }

    /// `SearchMatchType` has no `PartialEq`.
    fn kind(result: &SearchResult) -> String {
        format!("{:?}", result.match_type)
    }

    /// Wait for the background worker to cache `repo`, then search it.
    async fn cached_search(
        cache: &FileSearchCache,
        repo: &Path,
        query: &str,
        mode: SearchMode,
    ) -> Vec<SearchResult> {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Ok(results) = cache.search(repo, query, mode.clone()).await {
                return results;
            }
            assert!(Instant::now() < deadline, "cache never built for {repo:?}");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    #[test]
    fn index_covers_ignored_files_but_skips_heavy_directories() {
        let repo = test_repo();
        let index = FileSearchCache::build_file_index(&repo.path).unwrap();
        let by_path: std::collections::HashMap<&str, &IndexedFile> =
            index.files.iter().map(|f| (f.path.as_str(), f)).collect();

        for path in [
            ".gitignore",
            "README.md",
            "src",
            "src/main.rs",
            "src/components",
            "src/components/Button.tsx",
        ] {
            assert!(!by_path[path].is_ignored, "{path}");
        }
        assert!(by_path[".env"].is_ignored);
        assert!(by_path["logs"].is_ignored);
        assert!(by_path["logs/app.log"].is_ignored);
        assert!(by_path["src/main.rs"].is_file);
        assert!(!by_path["src"].is_file);
        assert_eq!(
            &*by_path["src/components/Button.tsx"].path_lowercase,
            "src/components/button.tsx"
        );
        for skipped in [".git", "node_modules", "target"] {
            assert!(
                index
                    .files
                    .iter()
                    .all(|f| f.path != skipped && !f.path.starts_with(&format!("{skipped}/"))),
                "{skipped} should not be indexed"
            );
        }

        // The FST maps each lowercased path to its position in `files`.
        let idx = index.map.get("src/components/button.tsx").unwrap() as usize;
        assert_eq!(index.files[idx].path, "src/components/Button.tsx");
        assert_eq!(index.map.len(), index.files.len());
    }

    #[tokio::test]
    async fn blank_queries_and_missing_paths() {
        let cache = FileSearchCache::new();
        assert!(
            cache
                .search_repo(Path::new("/nope"), "   ", SearchMode::TaskForm)
                .await
                .unwrap()
                .is_empty()
        );
        let err = cache
            .search_repo(Path::new("/definitely/not/here"), "x", SearchMode::TaskForm)
            .await
            .unwrap_err();
        assert!(err.starts_with("Path not found"), "{err}");
    }

    #[tokio::test]
    async fn uncached_search_walks_the_tree_by_mode() {
        let repo = test_repo();
        // A cache that has never seen the repo falls back to walking it.
        let cache = FileSearchCache::new();

        let task_form = cache
            .search_repo(&repo.path, "env", SearchMode::TaskForm)
            .await
            .unwrap();
        // Gitignored files are hidden from task forms. node_modules and
        // target are not gitignored in this repo, so this mode walks them.
        assert_eq!(
            paths(&task_form),
            BTreeSet::from([
                "node_modules/pkg/env.js".to_string(),
                "target/debug/env-out".to_string()
            ])
        );

        let settings = cache
            .search_repo(&repo.path, "ENV", SearchMode::Settings)
            .await
            .unwrap();
        // Settings sees ignored files (.env) but never node_modules / target.
        assert_eq!(paths(&settings), BTreeSet::from([".env".to_string()]));
    }

    #[tokio::test]
    async fn uncached_search_classifies_and_ranks_matches() {
        let repo = test_repo();
        let cache = FileSearchCache::new();

        let results = cache
            .search_repo(&repo.path, "components", SearchMode::TaskForm)
            .await
            .unwrap();
        assert_eq!(kind(find(&results, "src/components")), "FileName");
        assert_eq!(
            kind(find(&results, "src/components/Button.tsx")),
            "DirectoryName"
        );
        // File-name matches rank first and carry their score.
        assert_eq!(results[0].path, "src/components");
        assert!(results[0].score > results[1].score);

        let results = cache
            .search_repo(&repo.path, "src/main", SearchMode::TaskForm)
            .await
            .unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(kind(&results[0]), "FullPath");
    }

    #[tokio::test]
    async fn results_are_capped_at_ten() {
        let repo = test_repo();
        for i in 0..15 {
            write(&repo.path, &format!("many/file{i:02}.txt"), "x");
        }
        let cache = FileSearchCache::new();
        let uncached = cache
            .search_repo(&repo.path, "file", SearchMode::TaskForm)
            .await
            .unwrap();
        assert_eq!(uncached.len(), 10);
        let cached = cached_search(&cache, &repo.path, "file", SearchMode::TaskForm).await;
        assert_eq!(cached.len(), 10);
    }

    #[tokio::test]
    async fn a_miss_builds_the_cache_in_the_background() {
        let repo = test_repo();
        let cache = FileSearchCache::new();
        assert!(matches!(
            cache.search(&repo.path, "main", SearchMode::TaskForm).await,
            Err(CacheError::Miss)
        ));

        let results = cached_search(&cache, &repo.path, "main", SearchMode::TaskForm).await;
        assert_eq!(paths(&results), BTreeSet::from(["src/main.rs".to_string()]));
        // Committed files carry a git-history bonus on top of the base score.
        assert!(results[0].score > 100 * 1000, "{}", results[0].score);

        // Mode filtering applies to cached results too.
        let hidden = cached_search(&cache, &repo.path, "env", SearchMode::TaskForm).await;
        assert!(paths(&hidden).is_empty(), "{:?}", paths(&hidden));
        let shown = cached_search(&cache, &repo.path, "env", SearchMode::Settings).await;
        assert_eq!(paths(&shown), BTreeSet::from([".env".to_string()]));
    }

    #[tokio::test]
    async fn a_new_head_invalidates_the_cache() {
        let repo = test_repo();
        let cache = FileSearchCache::new();
        cache.warm_repos(vec![repo.path.clone()]).await.unwrap();
        assert!(
            cached_search(&cache, &repo.path, "added", SearchMode::TaskForm)
                .await
                .is_empty()
        );

        write(&repo.path, "src/added.rs", "x\n");
        repo.git.commit(&repo.path, "add a file").unwrap();
        // Stale HEAD: a miss, not stale results...
        assert!(matches!(
            cache
                .search(&repo.path, "added", SearchMode::TaskForm)
                .await,
            Err(CacheError::Miss)
        ));
        // ...and the rebuild picks the new file up.
        let results = cached_search(&cache, &repo.path, "added", SearchMode::TaskForm).await;
        assert_eq!(
            paths(&results),
            BTreeSet::from(["src/added.rs".to_string()])
        );
    }

    #[tokio::test]
    async fn non_repositories_cannot_be_cached_or_watched() {
        let dir = TempDir::new().unwrap();
        write(dir.path(), "plain.txt", "x");
        let cache = FileSearchCache::new();

        let err = cache.build_repo_cache(dir.path()).await.err().unwrap();
        assert!(err.starts_with("Failed to get HEAD info"), "{err}");
        assert_eq!(
            cache.setup_watcher(dir.path()).await.unwrap_err(),
            "Not a git repository"
        );
        // The walk fallback still works there.
        let results = cache
            .search_repo(dir.path(), "plain", SearchMode::TaskForm)
            .await
            .unwrap();
        assert_eq!(paths(&results), BTreeSet::from(["plain.txt".to_string()]));
    }

    #[tokio::test]
    async fn watching_a_repository_succeeds() {
        let repo = test_repo();
        let cache = FileSearchCache::new();
        cache.setup_watcher(&repo.path).await.unwrap();
    }

    /// The debouncer must be kept in `watchers`: dropping it stops watching,
    /// and the "already watching" check relies on it being there.
    #[tokio::test]
    async fn the_head_watcher_outlives_setup() {
        let repo = test_repo();
        let cache = FileSearchCache::new();
        cache.setup_watcher(&repo.path).await.unwrap();
        assert!(cache.watchers.contains_key(&repo.path));
    }

    /// A HEAD change (here a branch switch) queues a rebuild by itself, with
    /// no search to notice it, and keeps doing so after the first one.
    #[tokio::test]
    async fn a_head_change_rebuilds_the_cache() {
        let repo = test_repo();
        let cache = FileSearchCache::new();
        cache.setup_watcher(&repo.path).await.unwrap();
        let r = git2::Repository::open(&repo.path).unwrap();
        let head = r.head().unwrap().peel_to_commit().unwrap();
        for branch in ["one", "two"] {
            cache.cache.invalidate(&repo.path).await;
            r.branch(branch, &head, false).unwrap();
            r.set_head(&format!("refs/heads/{branch}")).unwrap();
            let deadline = Instant::now() + Duration::from_secs(10);
            while cache.cache.get(&repo.path).await.is_none() {
                assert!(
                    Instant::now() < deadline,
                    "no rebuild after switching to {branch}"
                );
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }
    }

    /// The match type depends on the query, so the cached search must work it
    /// out at query time exactly as the uncached walk does; otherwise ranking
    /// changes once the cache is warm.
    #[tokio::test]
    async fn cached_and_uncached_searches_agree_on_match_type() {
        let repo = test_repo();
        let cache = FileSearchCache::new();
        let uncached = cache
            .search_repo(&repo.path, "components", SearchMode::TaskForm)
            .await
            .unwrap();
        let cached = cached_search(&cache, &repo.path, "components", SearchMode::TaskForm).await;
        for path in ["src/components", "src/components/Button.tsx"] {
            assert_eq!(
                kind(find(&cached, path)),
                kind(find(&uncached, path)),
                "{path}"
            );
        }
    }

    #[tokio::test]
    async fn warming_most_active_projects() {
        let pool = db::test_support::migrated_pool().await;
        let cache = FileSearchCache::new();
        // Nothing active yet.
        cache.warm_most_active(&pool, 5).await.unwrap();

        let repo = test_repo();
        let project_id = Uuid::new_v4();
        Project::create(
            &pool,
            &CreateProject {
                name: "p".into(),
                repositories: vec![],
            },
            project_id,
        )
        .await
        .unwrap();
        let task_id = Uuid::new_v4();
        Task::create(
            &pool,
            &CreateTask::from_title_description(project_id, "t".into(), None),
            task_id,
        )
        .await
        .unwrap();
        Workspace::create(
            &pool,
            &CreateWorkspace {
                branch: "main".into(),
                agent_working_dir: None,
            },
            Uuid::new_v4(),
            task_id,
        )
        .await
        .unwrap();
        // Active, but no repositories.
        cache.warm_most_active(&pool, 5).await.unwrap();

        let db_repo = Repo::find_or_create(&pool, &repo.path, "repo")
            .await
            .unwrap();
        ProjectRepo::create(&pool, project_id, db_repo.id)
            .await
            .unwrap();
        cache.warm_most_active(&pool, 5).await.unwrap();
        // Only `cache.get` here: a `search` miss would queue the build itself.
        let deadline = Instant::now() + Duration::from_secs(10);
        while cache.cache.get(&repo.path).await.is_none() {
            assert!(Instant::now() < deadline, "warming never built the cache");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let results = cached_search(&cache, &repo.path, "main", SearchMode::TaskForm).await;
        assert_eq!(paths(&results), BTreeSet::from(["src/main.rs".to_string()]));
    }
}
