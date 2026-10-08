use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use ts_rs::TS;
use uuid::Uuid;

pub const APPROVAL_TIMEOUT_SECONDS: i64 = 36000; // 10 hours

/// Far-future sentinel used when a question must not auto-timeout.
/// Tool-approval requests still use [`APPROVAL_TIMEOUT_SECONDS`].
pub const QUESTION_NO_TIMEOUT_SECONDS: i64 = 60 * 60 * 24 * 365; // 1 year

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

    /// Like [`Self::from_create`], but the request does not auto-timeout.
    /// Questions may sit unanswered for a long time; only the user dismissing
    /// or answering should resolve them.
    pub fn from_create_question(
        request: CreateApprovalRequest,
        execution_process_id: Uuid,
    ) -> Self {
        let now = Utc::now();
        Self {
            id: Uuid::new_v4().to_string(),
            tool_name: request.tool_name,
            tool_input: request.tool_input,
            tool_call_id: request.tool_call_id,
            execution_process_id,
            created_at: now,
            timeout_at: now + Duration::seconds(QUESTION_NO_TIMEOUT_SECONDS),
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

/// One question in a (possibly batched) request for user input.
#[derive(Debug, Clone, Serialize, Deserialize, TS, PartialEq)]
#[ts(export)]
pub struct QuestionSpec {
    /// Short label for the question, used as a heading.
    pub header: String,
    pub question: String,
    pub options: Vec<QuestionOption>,
    #[serde(default)]
    pub multi_select: bool,
}

/// The user's answer to a single question, identified by its `header`.
#[derive(Debug, Clone, Serialize, Deserialize, TS, PartialEq)]
#[ts(export)]
pub struct QuestionAnswer {
    /// Header of the question being answered, so batched answers stay attributable.
    pub header: String,
    /// Labels of the options the user picked.
    #[serde(default)]
    pub selected: Vec<String>,
    /// A typed answer, which may accompany or replace the selected options.
    #[ts(optional)]
    pub free_text: Option<String>,
}

impl QuestionAnswer {
    /// Whether the user actually supplied anything for this question.
    pub fn is_empty(&self) -> bool {
        self.selected.is_empty()
            && self
                .free_text
                .as_ref()
                .map(|t| t.trim().is_empty())
                .unwrap_or(true)
    }

    /// Renders just the answer, without the question's header.
    fn value_text(&self) -> String {
        let mut parts = Vec::new();
        if !self.selected.is_empty() {
            parts.push(self.selected.join(", "));
        }
        if let Some(text) = self
            .free_text
            .as_ref()
            .map(|t| t.trim())
            .filter(|t| !t.is_empty())
        {
            parts.push(text.to_string());
        }
        if parts.is_empty() {
            "(no answer given)".to_string()
        } else {
            parts.join(" — ")
        }
    }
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
    /// `AskUserQuestion`). A single call may batch several questions, so answers
    /// are kept per question rather than flattened into one list of labels.
    Answered {
        #[serde(default)]
        answers: Vec<QuestionAnswer>,
    },
    TimedOut,
}

impl ApprovalStatus {
    /// Whether this is an `Answered` status carrying at least one real answer.
    /// An `Answered` with nothing in it is not an answer, and reporting it as one
    /// would tell the agent it was both answered and unanswered.
    pub fn has_any_answer(&self) -> bool {
        matches!(self, Self::Answered { answers } if answers.iter().any(|a| !a.is_empty()))
    }

    /// Renders an `Answered` status as the prose answer handed back to the agent.
    /// Returns `None` for every other status.
    ///
    /// A single answer renders bare ("JWT"); batched answers are labelled by
    /// header ("Auth method: JWT; Database: Postgres") so the agent can tell
    /// which answer belongs to which question.
    pub fn answer_text(&self) -> Option<String> {
        let Self::Answered { answers } = self else {
            return None;
        };
        Some(match answers.as_slice() {
            [] => "(no answer given)".to_string(),
            [single] => single.value_text(),
            many => many
                .iter()
                .map(|a| format!("{}: {}", a.header, a.value_text()))
                .collect::<Vec<_>>()
                .join("; "),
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

    fn ans(header: &str, selected: &[&str], free_text: Option<&str>) -> QuestionAnswer {
        QuestionAnswer {
            header: header.to_string(),
            selected: selected.iter().map(|s| s.to_string()).collect(),
            free_text: free_text.map(|s| s.to_string()),
        }
    }

    fn answered(answers: Vec<QuestionAnswer>) -> ApprovalStatus {
        ApprovalStatus::Answered { answers }
    }

    #[test]
    fn single_answer_renders_bare() {
        assert_eq!(
            answered(vec![ans("Auth method", &["JWT"], None)])
                .answer_text()
                .as_deref(),
            Some("JWT")
        );
        assert_eq!(
            answered(vec![ans("Auth", &["JWT", "Cookies"], None)])
                .answer_text()
                .as_deref(),
            Some("JWT, Cookies")
        );
        assert_eq!(
            answered(vec![ans("Auth", &[], Some("neither, use OAuth"))])
                .answer_text()
                .as_deref(),
            Some("neither, use OAuth")
        );
        assert_eq!(
            answered(vec![ans("Auth", &["JWT"], Some("but short-lived"))])
                .answer_text()
                .as_deref(),
            Some("JWT — but short-lived")
        );
    }

    #[test]
    fn batched_answers_are_labelled_by_header() {
        let status = answered(vec![
            ans("Auth method", &["JWT"], None),
            ans("Database", &["Postgres"], Some("with PgBouncer")),
        ]);
        assert_eq!(
            status.answer_text().as_deref(),
            Some("Auth method: JWT; Database: Postgres — with PgBouncer")
        );
    }

    #[test]
    fn unanswered_questions_are_marked_within_a_batch() {
        // A question the user skipped must not silently vanish from the batch,
        // or the agent cannot tell which question went unanswered.
        let status = answered(vec![
            ans("Auth method", &["JWT"], None),
            ans("Database", &[], None),
        ]);
        assert_eq!(
            status.answer_text().as_deref(),
            Some("Auth method: JWT; Database: (no answer given)")
        );
    }

    #[test]
    fn deserializes_the_payload_the_frontend_posts() {
        // Exact body the browser sends when answering a two-question batch,
        // including the null free_text a skipped text box produces.
        let body = r#"{"status":"answered","answers":[
            {"header":"Auth method","selected":["JWT"],"free_text":null},
            {"header":"Storage","selected":["Postgres","Redis"],"free_text":"prefer managed"}
        ]}"#;
        let status: ApprovalStatus =
            serde_json::from_str(body).expect("answered payload should deserialize");
        assert_eq!(
            status.answer_text().as_deref(),
            Some("Auth method: JWT; Storage: Postgres, Redis — prefer managed")
        );
    }

    #[test]
    fn answer_text_handles_empty_and_non_answers() {
        // Whitespace-only free text must not masquerade as an answer.
        assert_eq!(
            answered(vec![ans("Auth", &[], Some("   "))])
                .answer_text()
                .as_deref(),
            Some("(no answer given)")
        );
        assert_eq!(
            answered(vec![]).answer_text().as_deref(),
            Some("(no answer given)")
        );
        assert_eq!(ApprovalStatus::Approved.answer_text(), None);
        assert_eq!(ApprovalStatus::TimedOut.answer_text(), None);
        assert_eq!(ApprovalStatus::Denied { reason: None }.answer_text(), None);
    }
}
