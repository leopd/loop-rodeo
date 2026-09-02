use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use ts_rs::TS;
use uuid::Uuid;

pub const APPROVAL_TIMEOUT_SECONDS: i64 = 36000; // 10 hours

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct ApprovalRequest {
    pub id: String,
    pub tool_name: String,
    pub tool_input: serde_json::Value,
    pub tool_call_id: String,
    pub execution_process_id: Uuid,
    pub created_at: DateTime<Utc>,
    pub timeout_at: DateTime<Utc>,
}

impl ApprovalRequest {
    pub fn from_create(request: CreateApprovalRequest, execution_process_id: Uuid) -> Self {
        let now = Utc::now();
        Self {
            id: Uuid::new_v4().to_string(),
            tool_name: request.tool_name,
            tool_input: request.tool_input,
            tool_call_id: request.tool_call_id,
            execution_process_id,
            created_at: now,
            timeout_at: now + Duration::seconds(APPROVAL_TIMEOUT_SECONDS),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CreateApprovalRequest {
    pub tool_name: String,
    pub tool_input: serde_json::Value,
    pub tool_call_id: String,
}

/// A single selectable option in a question posed to the user by an agent.
#[derive(Debug, Clone, Serialize, Deserialize, TS, PartialEq)]
#[ts(export)]
pub struct QuestionOption {
    pub label: String,
    #[ts(optional)]
    pub description: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ApprovalStatus {
    Pending,
    Approved,
    Denied {
        #[ts(optional)]
        reason: Option<String>,
    },
    /// The user answered a question posed by the agent (e.g. Claude's
    /// `AskUserQuestion`). `selected` holds the labels of chosen options;
    /// `free_text` holds a typed answer that may accompany or replace them.
    Answered {
        #[serde(default)]
        selected: Vec<String>,
        #[ts(optional)]
        free_text: Option<String>,
    },
    TimedOut,
}

impl ApprovalStatus {
    /// Renders an `Answered` status as the prose answer handed back to the agent.
    /// Returns `None` for every other status.
    pub fn answer_text(&self) -> Option<String> {
        let Self::Answered {
            selected,
            free_text,
        } = self
        else {
            return None;
        };
        let mut parts = Vec::new();
        if !selected.is_empty() {
            parts.push(selected.join(", "));
        }
        if let Some(text) = free_text
            .as_ref()
            .map(|t| t.trim())
            .filter(|t| !t.is_empty())
        {
            parts.push(text.to_string());
        }
        Some(if parts.is_empty() {
            "(no answer given)".to_string()
        } else {
            parts.join(" — ")
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ApprovalResponse {
    pub execution_process_id: Uuid,
    pub status: ApprovalStatus,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answered(selected: &[&str], free_text: Option<&str>) -> ApprovalStatus {
        ApprovalStatus::Answered {
            selected: selected.iter().map(|s| s.to_string()).collect(),
            free_text: free_text.map(|s| s.to_string()),
        }
    }

    #[test]
    fn answer_text_combines_selection_and_free_text() {
        assert_eq!(
            answered(&["JWT"], None).answer_text().as_deref(),
            Some("JWT")
        );
        assert_eq!(
            answered(&["JWT", "Session cookies"], None)
                .answer_text()
                .as_deref(),
            Some("JWT, Session cookies")
        );
        assert_eq!(
            answered(&[], Some("neither, use OAuth"))
                .answer_text()
                .as_deref(),
            Some("neither, use OAuth")
        );
        assert_eq!(
            answered(&["JWT"], Some("but short-lived"))
                .answer_text()
                .as_deref(),
            Some("JWT — but short-lived")
        );
    }

    #[test]
    fn answer_text_handles_empty_and_non_answers() {
        // Whitespace-only free text must not masquerade as an answer.
        assert_eq!(
            answered(&[], Some("   ")).answer_text().as_deref(),
            Some("(no answer given)")
        );
        assert_eq!(
            answered(&[], None).answer_text().as_deref(),
            Some("(no answer given)")
        );
        assert_eq!(ApprovalStatus::Approved.answer_text(), None);
        assert_eq!(ApprovalStatus::TimedOut.answer_text(), None);
        assert_eq!(ApprovalStatus::Denied { reason: None }.answer_text(), None);
    }
}
