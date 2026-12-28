//! Operations that take a commit id as a string, on a SHA-256 repository
//! (`git init --object-format=sha256`), whose ids are 64 hex characters.

use std::{
    fs,
    path::{Path, PathBuf},
};

use git::{DiffTarget, GitService, GitServiceError};
use git2::{ObjectFormat, Repository, RepositoryInitOptions};
use tempfile::TempDir;
use utils::diff::DiffChangeKind;

fn init_repo(td: &TempDir, format: ObjectFormat) -> PathBuf {
    let path = td.path().join("repo");
    let repo = Repository::init_opts(
        &path,
        RepositoryInitOptions::new()
            .initial_head("main")
            .unwrap()
            .mkdir(true)
            .object_format(format),
    )
    .unwrap();
    assert_eq!(repo.object_format(), format);
    let mut cfg = repo.config().unwrap();
    cfg.set_str("user.name", "Test User").unwrap();
    cfg.set_str("user.email", "test@example.com").unwrap();
    GitService::new().create_initial_commit(&repo).unwrap();
    path
}

/// Commit `file` on the checked-out branch and return the full commit id.
fn commit_file(repo_path: &Path, file: &str, content: &str, message: &str) -> String {
    fs::write(repo_path.join(file), content).unwrap();
    let s = GitService::new();
    assert!(s.commit(repo_path, message).unwrap());
    s.get_head_info(repo_path).unwrap().oid
}

fn commit_diffs(repo_path: &Path, commit_sha: &str) -> Vec<utils::diff::Diff> {
    GitService::new()
        .get_diffs(
            DiffTarget::Commit {
                repo_path,
                commit_sha,
            },
            None,
        )
        .unwrap()
}

#[test]
fn commit_diff_in_sha256_repo() {
    let td = TempDir::new().unwrap();
    let repo_path = init_repo(&td, ObjectFormat::Sha256);
    commit_file(&repo_path, "a.txt", "one\n", "add a");
    let sha = commit_file(&repo_path, "a.txt", "two\n", "change a");
    assert_eq!(sha.len(), 64);

    let diffs = commit_diffs(&repo_path, &sha);
    assert_eq!(diffs.len(), 1);
    assert_eq!(diffs[0].new_path.as_deref(), Some("a.txt"));
    assert!(matches!(diffs[0].change, DiffChangeKind::Modified));
    assert_eq!(diffs[0].old_content.as_deref(), Some("one\n"));
    assert_eq!(diffs[0].new_content.as_deref(), Some("two\n"));
}

#[test]
fn commit_subject_in_sha256_repo() {
    let td = TempDir::new().unwrap();
    let repo_path = init_repo(&td, ObjectFormat::Sha256);
    let sha = commit_file(&repo_path, "a.txt", "one\n", "the subject\n\nthe body");
    assert_eq!(sha.len(), 64);

    let subject = GitService::new()
        .get_commit_subject(&repo_path, &sha)
        .unwrap();
    assert_eq!(subject, "the subject");
}

#[test]
fn ahead_behind_by_oid_in_sha256_repo() {
    let td = TempDir::new().unwrap();
    let repo_path = init_repo(&td, ObjectFormat::Sha256);
    let s = GitService::new();
    let base = s.get_head_info(&repo_path).unwrap().oid;
    commit_file(&repo_path, "a.txt", "one\n", "first");
    let tip = commit_file(&repo_path, "b.txt", "two\n", "second");
    assert_eq!((base.len(), tip.len()), (64, 64));

    let compare = |from: &str, to: &str| s.ahead_behind_commits_by_oid(&repo_path, from, to);
    assert_eq!(compare(&tip, &base).unwrap(), (2, 0));
    assert_eq!(compare(&base, &tip).unwrap(), (0, 2));
}

#[test]
fn squash_merge_in_sha256_repo_can_be_diffed() {
    let td = TempDir::new().unwrap();
    let repo_path = init_repo(&td, ObjectFormat::Sha256);
    let worktree_path = td.path().join("wt");
    let s = GitService::new();
    {
        let repo = Repository::open(&repo_path).unwrap();
        let head = repo.head().unwrap().peel_to_commit().unwrap();
        repo.branch("feature", &head, false).unwrap();
    }
    s.add_worktree(&repo_path, &worktree_path, "feature", false)
        .unwrap();
    commit_file(&worktree_path, "f.txt", "feat\n", "work");

    let merge_sha = s
        .merge_changes(&repo_path, &worktree_path, "feature", "main", "squash it")
        .unwrap();
    assert_eq!(merge_sha.len(), 64);
    assert_eq!(
        s.get_commit_subject(&repo_path, &merge_sha).unwrap(),
        "squash it"
    );
    let diffs = commit_diffs(&repo_path, &merge_sha);
    assert_eq!(diffs.len(), 1);
    assert_eq!(diffs[0].new_path.as_deref(), Some("f.txt"));
}

/// An id longer than the repository's format allows is an error, not a
/// lookup of some other commit, whichever format the repository uses.
#[test]
fn malformed_ids_are_rejected_in_both_formats() {
    for (format, len) in [(ObjectFormat::Sha1, 40), (ObjectFormat::Sha256, 64)] {
        let td = TempDir::new().unwrap();
        let repo_path = init_repo(&td, format);
        let s = GitService::new();
        let head = s.get_head_info(&repo_path).unwrap().oid;
        assert_eq!(head.len(), len);
        assert_eq!(
            s.get_commit_subject(&repo_path, &head).unwrap(),
            "Initial commit"
        );

        for bad in [format!("{head}0"), "not-a-commit".to_string()] {
            assert!(matches!(
                s.get_commit_subject(&repo_path, &bad),
                Err(GitServiceError::InvalidRepository(_))
            ));
            assert!(matches!(
                s.ahead_behind_commits_by_oid(&repo_path, &head, &bad),
                Err(GitServiceError::InvalidRepository(_))
            ));
        }
    }
}
