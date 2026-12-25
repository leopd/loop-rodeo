use std::path::{Path, PathBuf};

use thiserror::Error;

use super::codex_home;

#[derive(Debug, Error)]
pub enum SessionError {
    #[error("Session I/O error: {0}")]
    Io(String),

    #[error("Session not found: {0}")]
    NotFound(String),
}

/// Finds the rollout files Codex keeps under `$CODEX_HOME/sessions`. A
/// session's id (a Codex thread id) is part of its rollout file name:
/// `rollout-{timestamp}-{id}.jsonl`.
pub struct SessionHandler;

impl SessionHandler {
    /// Find the rollout file for a session.
    pub fn find_rollout_file_path(session_id: &str) -> Result<PathBuf, SessionError> {
        let sessions_dir = Self::sessions_root()?;
        Self::scan_directory(&sessions_dir, session_id)
    }

    fn sessions_root() -> Result<PathBuf, SessionError> {
        let codex_dir = codex_home().ok_or_else(|| {
            SessionError::Io("Could not determine Codex home directory".to_string())
        })?;
        Ok(codex_dir.join("sessions"))
    }

    fn scan_directory(dir: &Path, session_id: &str) -> Result<PathBuf, SessionError> {
        if !dir.exists() {
            return Err(SessionError::Io(format!(
                "Sessions directory does not exist: {}",
                dir.display()
            )));
        }

        let entries = std::fs::read_dir(dir).map_err(|e| {
            SessionError::Io(format!("Failed to read directory {}: {e}", dir.display()))
        })?;

        for entry in entries {
            let entry = entry
                .map_err(|e| SessionError::Io(format!("Failed to read directory entry: {e}")))?;
            let path = entry.path();

            if path.is_dir() {
                if let Ok(found) = Self::scan_directory(&path, session_id) {
                    return Ok(found);
                }
            } else if path.is_file()
                && path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|filename| {
                        filename.contains(session_id)
                            && filename.starts_with("rollout-")
                            && filename.ends_with(".jsonl")
                    })
            {
                return Ok(path);
            }
        }

        Err(SessionError::NotFound(format!(
            "Could not find rollout file for session_id: {session_id}"
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_a_rollout_file_by_session_id_in_nested_dirs() {
        let root = std::env::temp_dir().join(format!("vk-codex-sessions-{}", std::process::id()));
        let day = root.join("2026/12/25");
        std::fs::create_dir_all(&day).unwrap();
        let id = "01a2aeed-fcae-7d70-9701-384da4ff6b84";
        let file = day.join(format!("rollout-2026-12-25T12-39-22-{id}.jsonl"));
        std::fs::write(&file, "{}\n").unwrap();
        std::fs::write(day.join("rollout-other.jsonl"), "{}\n").unwrap();

        let found = SessionHandler::scan_directory(&root, id);
        let missing = SessionHandler::scan_directory(&root, "nope");
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(found.unwrap(), file);
        assert!(matches!(missing, Err(SessionError::NotFound(_))));
    }
}
