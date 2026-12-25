use std::borrow::Cow;

use git2::{DiffOptions, Patch};
use serde::{Deserialize, Serialize};
use similar::TextDiff;
use ts_rs::TS;
use uuid::Uuid;

// Structs compatible with props: https://github.com/MrWangJustToDo/git-diff-view

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct FileDiffDetails {
    pub file_name: Option<String>,
    pub content: Option<String>,
}

// Worktree diffs for the diffs tab: minimal, no hunks, optional full contents
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct Diff {
    pub change: DiffChangeKind,
    pub old_path: Option<String>,
    pub new_path: Option<String>,
    pub old_content: Option<String>,
    pub new_content: Option<String>,
    /// True when file contents are intentionally omitted (e.g., too large)
    pub content_omitted: bool,
    /// Optional precomputed stats for omitted content
    pub additions: Option<usize>,
    pub deletions: Option<usize>,
    pub repo_id: Option<Uuid>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub enum DiffChangeKind {
    Added,
    Deleted,
    Modified,
    Renamed,
    Copied,
    PermissionChange,
}

// ==============================
// Unified diff utility functions
// ==============================

/// Converts a replace diff to a list of unified diff hunks.
/// Uses a context limit of 3 lines.
fn create_unified_diff_hunks(old: &str, new: &str) -> Vec<String> {
    let old = ensure_newline(old);
    let new = ensure_newline(new);

    let diff = TextDiff::from_lines(&old, &new);

    // Generate unified diff with context
    let unified_diff = diff
        .unified_diff()
        .context_radius(3)
        .header("a", "b")
        .to_string();

    extract_unified_diff_hunks(&unified_diff)
}

/// Creates a full unified diff with the file path in the header.
pub fn create_unified_diff(file_path: &str, old: &str, new: &str) -> String {
    let hunks = create_unified_diff_hunks(old, new);
    concatenate_diff_hunks(file_path, &hunks)
}

/// A `git diff`-style patch between two file snapshots, for showing a diff as
/// text. Unlike `create_unified_diff`, an empty side means the file did not
/// exist (`/dev/null`) rather than a file holding one blank line.
pub fn create_file_patch(old_path: &str, new_path: &str, old: &str, new: &str) -> String {
    let old_header = if old.is_empty() {
        "/dev/null".to_string()
    } else {
        format!("a/{old_path}")
    };
    let new_header = if new.is_empty() {
        "/dev/null".to_string()
    } else {
        format!("b/{new_path}")
    };
    TextDiff::from_lines(old, new)
        .unified_diff()
        .context_radius(3)
        .missing_newline_hint(true)
        .header(&old_header, &new_header)
        .to_string()
}

/// Compute addition/deletion counts between two text snapshots.
pub fn compute_line_change_counts(old: &str, new: &str) -> (usize, usize) {
    let old = ensure_newline(old);
    let new = ensure_newline(new);

    let mut opts = DiffOptions::new();
    opts.context_lines(0);

    match Patch::from_buffers(old.as_bytes(), None, new.as_bytes(), None, Some(&mut opts))
        .and_then(|patch| patch.line_stats())
    {
        Ok((_, adds, dels)) => (adds, dels),
        Err(e) => {
            tracing::error!("git2 diff failed: {}", e);
            (0, 0)
        }
    }
}

// ensure a line ends with a newline character. Empty text is zero lines and
// stays empty: padding it to "\n" made an added file count one deleted line,
// and a file emptied out count one added line.
fn ensure_newline(line: &str) -> Cow<'_, str> {
    if line.is_empty() || line.ends_with('\n') {
        Cow::Borrowed(line)
    } else {
        let mut owned = line.to_owned();
        owned.push('\n');
        Cow::Owned(owned)
    }
}

/// Extracts unified diff hunks from a string containing a full unified diff.
/// Tolerates non-diff lines and missing `@@`` hunk headers.
pub fn extract_unified_diff_hunks(unified_diff: &str) -> Vec<String> {
    let lines = unified_diff.split_inclusive('\n').collect::<Vec<_>>();

    if !lines.iter().any(|l| l.starts_with("@@")) {
        // No @@ hunk headers: treat as a single hunk
        let hunk = lines
            .iter()
            .copied()
            .filter(|line| line.starts_with([' ', '+', '-']))
            .collect::<String>();

        let old_count = lines
            .iter()
            .filter(|line| line.starts_with(['-', ' ']))
            .count();
        let new_count = lines
            .iter()
            .filter(|line| line.starts_with(['+', ' ']))
            .count();

        return if hunk.is_empty() {
            vec![]
        } else {
            vec![format!("@@ -1,{old_count} +1,{new_count} @@\n{hunk}")]
        };
    }

    let mut hunks = vec![];
    let mut current_hunk: Option<String> = None;

    // Collect hunks starting with @@ headers
    for line in lines {
        if line.starts_with("@@") {
            // new hunk starts
            if let Some(hunk) = current_hunk.take() {
                // flush current hunk
                if !hunk.is_empty() {
                    hunks.push(hunk);
                }
            }
            current_hunk = Some(line.to_string());
        } else if let Some(ref mut hunk) = current_hunk {
            if line.starts_with([' ', '+', '-']) {
                // hunk content
                hunk.push_str(line);
            } else {
                // unknown line, flush current hunk
                if !hunk.is_empty() {
                    hunks.push(hunk.clone());
                }
                current_hunk = None;
            }
        }
    }
    // we have reached the end. flush the last hunk if it exists
    if let Some(hunk) = current_hunk
        && !hunk.is_empty()
    {
        hunks.push(hunk);
    }

    // Fix hunk headers if they are empty @@\n
    hunks = fix_hunk_headers(hunks);

    hunks
}

// Helper function to ensure valid hunk headers
fn fix_hunk_headers(hunks: Vec<String>) -> Vec<String> {
    if hunks.is_empty() {
        return hunks;
    }

    let mut new_hunks = Vec::new();
    // if hunk header is empty @@\n, ten we need to replace it with a valid header
    for hunk in hunks {
        let mut lines = hunk
            .split_inclusive('\n')
            .map(str::to_string)
            .collect::<Vec<_>>();
        if lines.len() < 2 {
            // empty hunk, skip
            continue;
        }

        let header = &lines[0];
        if !header.starts_with("@@") {
            // no header, skip
            continue;
        }

        if header.trim() == "@@" {
            // empty header, replace with a valid one
            lines.remove(0);
            let old_count = lines
                .iter()
                .filter(|line| line.starts_with(['-', ' ']))
                .count();
            let new_count = lines
                .iter()
                .filter(|line| line.starts_with(['+', ' ']))
                .count();
            let new_header = format!("@@ -1,{old_count} +1,{new_count} @@");
            lines.insert(0, new_header);
            new_hunks.push(lines.join(""));
        } else {
            // valid header, keep as is
            new_hunks.push(hunk);
        }
    }

    new_hunks
}

/// Creates a full unified diff with the file path in the header,
pub fn concatenate_diff_hunks(file_path: &str, hunks: &[String]) -> String {
    let mut unified_diff = String::new();

    let header = format!("--- a/{file_path}\n+++ b/{file_path}\n");

    unified_diff.push_str(&header);

    if !hunks.is_empty() {
        let lines = hunks
            .iter()
            .flat_map(|hunk| hunk.lines())
            .filter(|line| line.starts_with("@@ ") || line.starts_with([' ', '+', '-']))
            .collect::<Vec<_>>();
        unified_diff.push_str(lines.join("\n").as_str());
        if !unified_diff.ends_with('\n') {
            unified_diff.push('\n');
        }
    }

    unified_diff
}

/// Normalizes a unified diff the format supported by the diff viewer,
pub fn normalize_unified_diff(file_path: &str, unified_diff: &str) -> String {
    let hunks = extract_unified_diff_hunks(unified_diff);
    concatenate_diff_hunks(file_path, &hunks)
}

#[cfg(test)]
mod tests {
    use super::{compute_line_change_counts, create_file_patch};

    #[test]
    fn line_counts_treat_empty_text_as_no_lines() {
        // Added file: nothing deleted.
        assert_eq!(compute_line_change_counts("", "a\nb\n"), (2, 0));
        // Emptied file: nothing added.
        assert_eq!(compute_line_change_counts("a\nb\n", ""), (0, 2));
        assert_eq!(compute_line_change_counts("", ""), (0, 0));
        // A missing final newline still counts as a line.
        assert_eq!(compute_line_change_counts("a", "a\nb"), (1, 0));
        assert_eq!(compute_line_change_counts("a\n", "b\n"), (1, 1));
    }

    #[test]
    fn added_file_has_no_phantom_removed_line() {
        let patch = create_file_patch("c.txt", "c.txt", "", "new\n");
        assert_eq!(patch, "--- /dev/null\n+++ b/c.txt\n@@ -0,0 +1 @@\n+new\n");
    }

    #[test]
    fn deleted_file_diffs_against_dev_null() {
        let patch = create_file_patch("c.txt", "c.txt", "old\n", "");
        assert_eq!(patch, "--- a/c.txt\n+++ /dev/null\n@@ -1 +0,0 @@\n-old\n");
    }

    #[test]
    fn modified_file_uses_both_paths() {
        let patch = create_file_patch("old.rs", "new.rs", "a\nb\n", "a\nc\n");
        assert_eq!(
            patch,
            "--- a/old.rs\n+++ b/new.rs\n@@ -1,2 +1,2 @@\n a\n-b\n+c\n"
        );
    }
}
