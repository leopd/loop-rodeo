//! Finding looptag definitions. Three scopes, most specific first:
//!
//! | Scope    | Where                                                        |
//! |----------|--------------------------------------------------------------|
//! | user     | `~/.looprodeo/looptags/<name>/`                              |
//! | project  | `.looprodeo/looptags/<name>/` in each repo, at its base branch |
//! | built-in | `assets/looptags/<name>/`, compiled into LR                   |
//!
//! When two define the same name, user wins over project and project over
//! built-in; between repos, the first in the workspace's repo order wins. The
//! loser is still listed, as shadowed, and reachable by a qualified name:
//! `user:x`, `project:x`, `project:<repo>:x`, `builtin:x`.
//!
//! Project definitions are read from the repo's base branch with git, never
//! from the card's worktree, so an agent can't edit the definition that is
//! checking it.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use rust_embed::RustEmbed;
use serde::Serialize;
use ts_rs::TS;

#[cfg(test)]
use super::definition::DEFINITION_FILE;
use super::definition::{ParsedDefinition, is_valid_name, parse_definition};

/// Overrides the user scope's directory. Tests point it at a temporary
/// directory; when `LR_ASSET_DIR` is set (tests and the sandbox) and this
/// isn't, the user scope is `<asset dir>/looptags` so a sandbox never reads
/// the real home directory.
pub const USER_DIR_ENV: &str = "LR_LOOPTAGS_USER_DIR";

/// The path inside a repo that holds its looptags.
pub const PROJECT_DIR: &str = ".looprodeo/looptags";

/// Total size a definition directory may have.
const MAX_DEFINITION_BYTES: usize = 1024 * 1024;

#[derive(RustEmbed)]
#[folder = "../../assets/looptags"]
struct BuiltinLooptags;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[ts(tag = "kind", rename_all = "snake_case")]
pub enum LooptagScope {
    User,
    Project { repo: String },
    Builtin,
}

impl LooptagScope {
    fn rank(&self) -> u8 {
        match self {
            Self::User => 0,
            Self::Project { .. } => 1,
            Self::Builtin => 2,
        }
    }

    /// The prefix of this scope's qualified names.
    pub fn qualifier(&self) -> String {
        match self {
            Self::User => "user".into(),
            Self::Project { repo } => format!("project:{repo}"),
            Self::Builtin => "builtin".into(),
        }
    }
}

/// One definition as found on disk or in git: parsed, or the reason it
/// couldn't be.
#[derive(Debug, Clone)]
pub struct CatalogEntry {
    pub name: String,
    pub scope: LooptagScope,
    pub definition: Result<ParsedDefinition, String>,
}

/// A repo to read project looptags from, and the branch to read them at.
#[derive(Debug, Clone)]
pub struct CatalogRepo {
    pub name: String,
    pub path: PathBuf,
    /// The base branch (or any revision git can resolve).
    pub base_branch: String,
}

/// Every definition visible to one card, in precedence order.
#[derive(Debug, Clone, Default)]
pub struct Catalog {
    entries: Vec<CatalogEntry>,
}

/// A definition, as `looptag_list` and the UI show it.
#[derive(Debug, Clone, Serialize, TS)]
pub struct LooptagSummary {
    pub name: String,
    pub qualified_name: String,
    pub scope: LooptagScope,
    pub description: Option<String>,
    pub model: Option<String>,
    /// Set when a more specific scope defines the same name.
    pub shadowed_by: Option<String>,
    /// Why the definition can't be used, if it can't.
    pub error: Option<String>,
    pub hooks: Vec<String>,
}

impl Catalog {
    /// Load every scope. Errors reading a scope are logged and the scope
    /// skipped; errors in one definition are kept on its entry.
    pub fn load(repos: &[CatalogRepo]) -> Self {
        let mut entries = Vec::new();
        if let Some(dir) = user_dir() {
            entries.extend(load_dir(&dir, LooptagScope::User));
        }
        for repo in repos {
            match load_git(&repo.path, &repo.base_branch) {
                Ok(found) => entries.extend(found.into_iter().map(|(name, files)| {
                    let scope = LooptagScope::Project {
                        repo: repo.name.clone(),
                    };
                    match files {
                        Ok(files) => entry(name, scope, files),
                        Err(e) => CatalogEntry {
                            name,
                            scope,
                            definition: Err(e),
                        },
                    }
                })),
                Err(e) => tracing::debug!(
                    repo = %repo.name,
                    branch = %repo.base_branch,
                    "no project looptags: {e}"
                ),
            }
        }
        entries.extend(load_builtin());
        Self::from_entries(entries)
    }

    /// Build from entries in any order; they are sorted by precedence,
    /// keeping repo order within the project scope.
    pub fn from_entries(mut entries: Vec<CatalogEntry>) -> Self {
        entries.sort_by_key(|e| e.scope.rank());
        Self { entries }
    }

    pub fn entries(&self) -> &[CatalogEntry] {
        &self.entries
    }

    /// Resolve a name as attached to a card: plain (`review`, the winning
    /// definition) or qualified (`user:review`, `project:review`,
    /// `project:<repo>:review`, `builtin:review`).
    pub fn resolve(&self, name: &str) -> Option<&CatalogEntry> {
        let parts: Vec<&str> = name.split(':').collect();
        match parts.as_slice() {
            [plain] => self.entries.iter().find(|e| e.name == *plain),
            ["user", n] => self
                .entries
                .iter()
                .find(|e| e.name == *n && e.scope == LooptagScope::User),
            ["builtin", n] => self
                .entries
                .iter()
                .find(|e| e.name == *n && e.scope == LooptagScope::Builtin),
            ["project", n] => self
                .entries
                .iter()
                .find(|e| e.name == *n && matches!(e.scope, LooptagScope::Project { .. })),
            ["project", repo, n] => self.entries.iter().find(|e| {
                e.name == *n && matches!(&e.scope, LooptagScope::Project { repo: r } if r == repo)
            }),
            _ => None,
        }
    }

    /// Every definition, winners first within each name.
    pub fn summaries(&self) -> Vec<LooptagSummary> {
        let mut winner: BTreeMap<&str, &CatalogEntry> = BTreeMap::new();
        for e in &self.entries {
            winner.entry(e.name.as_str()).or_insert(e);
        }
        self.entries
            .iter()
            .map(|e| {
                let win = winner[e.name.as_str()];
                let shadowed_by = (!std::ptr::eq(win, e)).then(|| win.scope.qualifier());
                let (description, model, error, hooks) = match &e.definition {
                    Ok(d) => {
                        let fm = &d.frontmatter;
                        let mut hooks = Vec::new();
                        if fm.turn_start.is_some() {
                            hooks.push("turn_start".to_string());
                        }
                        if fm.turn_end.is_some() {
                            hooks.push("turn_end".to_string());
                        }
                        if fm.timer.is_some() {
                            hooks.push("timer".to_string());
                        }
                        (fm.description.clone(), fm.model.clone(), None, hooks)
                    }
                    Err(err) => (None, None, Some(err.clone()), Vec::new()),
                };
                LooptagSummary {
                    name: e.name.clone(),
                    qualified_name: format!("{}:{}", e.scope.qualifier(), e.name),
                    scope: e.scope.clone(),
                    description,
                    model,
                    shadowed_by,
                    error,
                    hooks,
                }
            })
            .collect()
    }

    /// The names an agent can attach, for error messages.
    pub fn valid_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.entries.iter().map(|e| e.name.clone()).collect();
        names.dedup();
        names.sort();
        names.dedup();
        names
    }
}

fn entry(name: String, scope: LooptagScope, files: BTreeMap<String, Vec<u8>>) -> CatalogEntry {
    let definition = parse_definition(&name, files);
    CatalogEntry {
        name,
        scope,
        definition,
    }
}

/// The user scope's directory, if there is a home directory.
pub fn user_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os(USER_DIR_ENV).filter(|d| !d.is_empty()) {
        return Some(PathBuf::from(dir));
    }
    if let Some(asset) = std::env::var_os(utils::assets::ASSET_DIR_ENV).filter(|d| !d.is_empty()) {
        return Some(PathBuf::from(asset).join("looptags"));
    }
    dirs::home_dir().map(|h| h.join(".looprodeo").join("looptags"))
}

/// Load `<dir>/<name>/...` for every subdirectory with a valid name.
pub fn load_dir(dir: &Path, scope: LooptagScope) -> Vec<CatalogEntry> {
    let Ok(read) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names: Vec<(String, PathBuf)> = read
        .filter_map(Result::ok)
        .filter(|e| e.path().is_dir())
        .filter_map(|e| Some((e.file_name().to_str()?.to_string(), e.path())))
        .filter(|(n, _)| is_valid_name(n))
        .collect();
    names.sort();
    names
        .into_iter()
        .map(|(name, path)| match read_tree(&path) {
            Ok(files) => entry(name, scope.clone(), files),
            Err(e) => CatalogEntry {
                name,
                scope: scope.clone(),
                definition: Err(e),
            },
        })
        .collect()
}

fn read_tree(root: &Path) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let mut files = BTreeMap::new();
    let mut total = 0usize;
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let read = std::fs::read_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        for item in read.filter_map(Result::ok) {
            let path = item.path();
            let ft = item.file_type().map_err(|e| e.to_string())?;
            if ft.is_dir() {
                stack.push(path);
            } else if ft.is_file() {
                let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
                total += bytes.len();
                if total > MAX_DEFINITION_BYTES {
                    return Err("the looptag's directory is larger than 1 MB".into());
                }
                let rel = path
                    .strip_prefix(root)
                    .map_err(|e| e.to_string())?
                    .to_string_lossy()
                    .replace('\\', "/");
                files.insert(rel, bytes);
            }
        }
    }
    Ok(files)
}

/// The files of one definition directory, or why they couldn't be read.
pub type DefinitionFiles = Result<BTreeMap<String, Vec<u8>>, String>;

/// Read `.looprodeo/looptags/*` from `branch` in the repo at `repo_path`.
pub fn load_git(repo_path: &Path, branch: &str) -> Result<Vec<(String, DefinitionFiles)>, String> {
    let repo = git2::Repository::open(repo_path).map_err(|e| e.to_string())?;
    let commit = repo
        .revparse_single(branch)
        .or_else(|_| repo.revparse_single(&format!("origin/{branch}")))
        .and_then(|o| o.peel_to_commit())
        .map_err(|e| format!("branch `{branch}`: {e}"))?;
    let tree = commit.tree().map_err(|e| e.to_string())?;
    let Ok(entry) = tree.get_path(Path::new(PROJECT_DIR)) else {
        return Ok(Vec::new());
    };
    let looptags = repo
        .find_tree(entry.id())
        .map_err(|_| format!("{PROJECT_DIR} is not a directory"))?;
    let mut out = Vec::new();
    for item in looptags.iter() {
        let Ok(name) = item.name() else { continue };
        if !is_valid_name(name) || item.kind() != Some(git2::ObjectType::Tree) {
            continue;
        }
        let sub = repo.find_tree(item.id()).map_err(|e| e.to_string())?;
        let mut files = BTreeMap::new();
        let mut total = 0usize;
        let mut failed = None;
        sub.walk(git2::TreeWalkMode::PreOrder, |dir, e| {
            if e.kind() == Some(git2::ObjectType::Blob)
                && let Ok(blob) = repo.find_blob(e.id())
            {
                total += blob.content().len();
                if total > MAX_DEFINITION_BYTES {
                    failed = Some("the looptag's directory is larger than 1 MB".to_string());
                    return git2::TreeWalkResult::Abort;
                }
                files.insert(
                    format!("{dir}{}", e.name().unwrap_or_default()),
                    blob.content().to_vec(),
                );
            }
            git2::TreeWalkResult::Ok
        })
        .ok();
        out.push((name.to_string(), failed.map_or(Ok(files), Err)));
    }
    Ok(out)
}

fn load_builtin() -> Vec<CatalogEntry> {
    let mut by_name: BTreeMap<String, BTreeMap<String, Vec<u8>>> = BTreeMap::new();
    for path in BuiltinLooptags::iter() {
        let Some((name, rel)) = path.split_once('/') else {
            continue;
        };
        if !is_valid_name(name) {
            continue;
        }
        if let Some(file) = BuiltinLooptags::get(&path) {
            by_name
                .entry(name.to_string())
                .or_default()
                .insert(rel.to_string(), file.data.into_owned());
        }
    }
    by_name
        .into_iter()
        .map(|(name, files)| entry(name, LooptagScope::Builtin, files))
        .collect()
}

/// Write a definition's files to a fresh temporary directory, for running
/// its gate script. The directory is removed when the returned guard drops.
pub fn materialize(def: &ParsedDefinition) -> std::io::Result<tempfile::TempDir> {
    let dir = tempfile::Builder::new().prefix("looptag-").tempdir()?;
    for (rel, bytes) in &def.files {
        if rel.is_empty() || rel.split('/').any(|p| p == "..") {
            continue;
        }
        let path = dir.path().join(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&path, bytes)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            // Scripts committed without the executable bit should still run.
            if rel.ends_with(".sh") {
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))?;
            }
        }
    }
    Ok(dir)
}

/// A definition's name and source, for messages and the record.
pub fn describe(entry: &CatalogEntry) -> String {
    format!("{}:{}", entry.scope.qualifier(), entry.name)
}

#[cfg(test)]
mod tests {
    use std::process::Command;

    use super::*;

    fn write(dir: &Path, rel: &str, text: &str) {
        let p = dir.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    fn git(dir: &Path, args: &[&str]) {
        let ok = Command::new("git")
            .args(args)
            .current_dir(dir)
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@t")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@t")
            .status()
            .unwrap()
            .success();
        assert!(ok, "git {args:?}");
    }

    #[test]
    fn user_wins_over_project_over_builtin_and_losers_stay_reachable() {
        let user = tempfile::tempdir().unwrap();
        write(
            user.path(),
            "review/LOOPTAG.md",
            "---\ndescription: mine\n---\nUser review.",
        );
        let mut entries = load_dir(user.path(), LooptagScope::User);
        let project = parse_definition(
            "review",
            BTreeMap::from([(DEFINITION_FILE.into(), b"Project review.".to_vec())]),
        );
        entries.push(CatalogEntry {
            name: "review".into(),
            scope: LooptagScope::Project { repo: "app".into() },
            definition: project,
        });
        entries.push(CatalogEntry {
            name: "review".into(),
            scope: LooptagScope::Builtin,
            definition: parse_definition(
                "review",
                BTreeMap::from([(DEFINITION_FILE.into(), b"Builtin review.".to_vec())]),
            ),
        });
        // Order given doesn't matter.
        entries.reverse();
        let cat = Catalog::from_entries(entries);

        let body = |name: &str| {
            cat.resolve(name)
                .unwrap()
                .definition
                .as_ref()
                .unwrap()
                .body
                .clone()
        };
        assert_eq!(body("review"), "User review.");
        assert_eq!(body("project:review"), "Project review.");
        assert_eq!(body("project:app:review"), "Project review.");
        assert_eq!(body("builtin:review"), "Builtin review.");
        assert!(cat.resolve("project:other:review").is_none());
        assert!(cat.resolve("nope").is_none());

        let summaries = cat.summaries();
        assert_eq!(summaries.len(), 3);
        assert_eq!(summaries[0].shadowed_by, None);
        assert_eq!(summaries[0].description.as_deref(), Some("mine"));
        assert_eq!(summaries[1].shadowed_by.as_deref(), Some("user"));
        assert_eq!(summaries[2].qualified_name, "builtin:review");
        assert_eq!(cat.valid_names(), ["review"]);
    }

    #[test]
    fn project_looptags_come_from_the_base_branch_not_the_worktree() {
        let repo = tempfile::tempdir().unwrap();
        let r = repo.path();
        git(r, &["init", "-q", "-b", "main"]);
        write(r, ".looprodeo/looptags/gate/LOOPTAG.md", "On main.");
        write(r, ".looprodeo/looptags/gate/check.sh", "exit 1");
        git(r, &["add", "."]);
        git(r, &["commit", "-qm", "looptags"]);
        // An uncommitted edit in the checkout is not what LR reads.
        write(
            r,
            ".looprodeo/looptags/gate/LOOPTAG.md",
            "Edited in the worktree.",
        );

        let found = load_git(r, "main").unwrap();
        assert_eq!(found.len(), 1);
        let (name, files) = &found[0];
        let files = files.as_ref().unwrap();
        assert_eq!(name, "gate");
        assert_eq!(files[DEFINITION_FILE], b"On main.");
        assert_eq!(files["check.sh"], b"exit 1");

        // A branch without the directory has no project looptags.
        git(r, &["checkout", "-qb", "bare", "HEAD~0"]);
        git(r, &["rm", "-rqf", ".looprodeo"]);
        git(r, &["commit", "-qm", "rm"]);
        assert!(load_git(r, "bare").unwrap().is_empty());
        assert!(load_git(r, "no-such-branch").is_err());
    }

    #[test]
    fn invalid_definitions_are_listed_with_their_error() {
        let user = tempfile::tempdir().unwrap();
        write(user.path(), "broken/LOOPTAG.md", "---\nturn_end: [\n---\n");
        write(user.path(), "Not-Valid/LOOPTAG.md", "ignored");
        let cat = Catalog::from_entries(load_dir(user.path(), LooptagScope::User));
        let s = cat.summaries();
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].name, "broken");
        assert!(s[0].error.is_some());
    }

    #[test]
    fn builtins_parse() {
        for e in load_builtin() {
            assert!(e.definition.is_ok(), "{}: {:?}", e.name, e.definition.err());
        }
        assert!(!load_builtin().is_empty());
    }

    #[test]
    fn materialize_writes_every_file() {
        let def = parse_definition(
            "g",
            BTreeMap::from([
                (DEFINITION_FILE.into(), b"x".to_vec()),
                ("bin/check.sh".into(), b"exit 0".to_vec()),
            ]),
        )
        .unwrap();
        let dir = materialize(&def).unwrap();
        assert_eq!(
            std::fs::read(dir.path().join("bin/check.sh")).unwrap(),
            b"exit 0"
        );
    }
}
