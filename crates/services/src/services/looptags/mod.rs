//! Looptags: named, file-defined orchestration attached to a card
//! (`docs/design/looptags.md`). This module holds what doesn't need the
//! container: parsing definitions, finding them, and the pure decisions the
//! runtime makes (prompts, model choice, merged deliveries). The runtime that
//! starts agents lives in `local-deployment`.

pub mod catalog;
pub mod definition;

use std::collections::BTreeMap;

use executors::profile::{ExecutorConfigs, ExecutorProfileId};
use serde::Serialize;
use ts_rs::TS;

use self::definition::{MODEL_ALIASES, ModelChoice};

/// Why a looptag's model couldn't be resolved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[ts(tag = "kind", rename_all = "snake_case")]
pub enum ModelProblem {
    /// The alias has no mapping yet.
    Unmapped { alias: String },
    /// The alias maps to a profile that no longer exists.
    Broken {
        alias: String,
        profile: ExecutorProfileId,
    },
    /// The definition names a profile that doesn't exist.
    UnknownProfile { profile: String },
}

impl ModelProblem {
    /// The alias the operator has to map, if mapping one would fix this.
    pub fn alias(&self) -> Option<&str> {
        match self {
            Self::Unmapped { alias } | Self::Broken { alias, .. } => Some(alias),
            Self::UnknownProfile { .. } => None,
        }
    }
}

impl std::fmt::Display for ModelProblem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unmapped { alias } => write!(f, "model alias `{alias}` is not mapped"),
            Self::Broken { alias, profile } => write!(
                f,
                "model alias `{alias}` points at `{profile}`, which no longer exists"
            ),
            Self::UnknownProfile { profile } => write!(f, "profile `{profile}` doesn't exist"),
        }
    }
}

/// Parse `EXECUTOR` or `EXECUTOR:VARIANT`.
pub fn parse_profile(s: &str) -> Option<ExecutorProfileId> {
    let (executor, variant) = match s.split_once(':') {
        Some((e, v)) => (e, Some(v.to_string())),
        None => (s, None),
    };
    let executor = executor.trim().parse().ok()?;
    Some(ExecutorProfileId { executor, variant })
}

/// Whether a profile exists in the current executor configuration.
pub fn profile_exists(configs: &ExecutorConfigs, profile: &ExecutorProfileId) -> bool {
    match &profile.variant {
        None => configs.executors.contains_key(&profile.executor),
        Some(_) => configs.get_coding_agent(profile).is_some(),
    }
}

/// Decide which profile a looptag agent runs on.
pub fn resolve_model(
    choice: &ModelChoice,
    aliases: &BTreeMap<String, ExecutorProfileId>,
    card_profile: &ExecutorProfileId,
    exists: impl Fn(&ExecutorProfileId) -> bool,
) -> Result<ExecutorProfileId, ModelProblem> {
    match choice {
        ModelChoice::Same => Ok(card_profile.clone()),
        ModelChoice::Alias(alias) => match aliases.get(alias) {
            None => Err(ModelProblem::Unmapped {
                alias: alias.clone(),
            }),
            Some(profile) if !exists(profile) => Err(ModelProblem::Broken {
                alias: alias.clone(),
                profile: profile.clone(),
            }),
            Some(profile) => Ok(profile.clone()),
        },
        ModelChoice::Profile(s) => match parse_profile(s) {
            Some(p) if exists(&p) => Ok(p),
            _ => Err(ModelProblem::UnknownProfile { profile: s.clone() }),
        },
    }
}

/// The state of each alias, for settings: which are unmapped or broken.
#[derive(Debug, Clone, Serialize, TS)]
pub struct AliasStatus {
    pub alias: String,
    pub profile: Option<ExecutorProfileId>,
    /// Mapped to a profile that no longer exists.
    pub broken: bool,
}

pub fn alias_statuses(
    aliases: &BTreeMap<String, ExecutorProfileId>,
    exists: impl Fn(&ExecutorProfileId) -> bool,
) -> Vec<AliasStatus> {
    MODEL_ALIASES
        .iter()
        .map(|alias| {
            let profile = aliases.get(*alias).cloned();
            let broken = profile.as_ref().is_some_and(|p| !exists(p));
            AliasStatus {
                alias: alias.to_string(),
                profile,
                broken,
            }
        })
        .collect()
}

/// The values a looptag prompt's own `{{variables}}` take for one firing.
/// The standard prompt variables (`{{task_title}}` and so on) are filled in
/// afterwards by `agent_prompt::substitute_variables`.
#[derive(Debug, Clone, Default)]
pub struct FiringVars {
    pub looptag: String,
    pub firing: u32,
    pub max_firings: u32,
    pub trigger: String,
    pub gate_output: Option<String>,
    pub gate_exit_code: Option<i32>,
}

/// Fill in `{{looptag}}`, `{{firing}}`, `{{max_firings}}`, `{{trigger}}`,
/// `{{gate.output}}` and `{{gate.exit_code}}`. Other placeholders are left
/// for the next pass.
pub fn substitute_firing_vars(text: &str, vars: &FiringVars) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("{{") {
        let after = &rest[start + 2..];
        let Some(len) = after.find("}}") else { break };
        out.push_str(&rest[..start]);
        let value = match after[..len].trim() {
            "looptag" => Some(vars.looptag.clone()),
            "firing" => Some(vars.firing.to_string()),
            "max_firings" => Some(vars.max_firings.to_string()),
            "trigger" => Some(vars.trigger.clone()),
            "gate.output" => Some(vars.gate_output.clone().unwrap_or_default()),
            "gate.exit_code" => Some(
                vars.gate_exit_code
                    .map(|c| c.to_string())
                    .unwrap_or_default(),
            ),
            _ => None,
        };
        match value {
            Some(v) => out.push_str(&v),
            None => out.push_str(&rest[start..start + 2 + len + 2]),
        }
        rest = &after[len + 2..];
    }
    out.push_str(rest);
    out
}

/// One result in a firing's starting context.
#[derive(Debug, Clone, Serialize)]
pub struct ContextItem {
    pub tool: String,
    pub result: String,
}

/// Append the starting context (gate output not referenced by the prompt,
/// and tool results) under a heading.
pub fn append_starting_context(
    prompt: &str,
    gate: Option<(&str, i32)>,
    gate_used_in_prompt: bool,
    items: &[ContextItem],
) -> String {
    let mut sections = Vec::new();
    if let Some((output, code)) = gate
        && !gate_used_in_prompt
    {
        sections.push(format!(
            "### Gate script (exit code {code})\n\n```\n{}\n```",
            output.trim_end()
        ));
    }
    for item in items {
        sections.push(format!(
            "### `{}`\n\n```\n{}\n```",
            item.tool,
            item.result.trim_end()
        ));
    }
    if sections.is_empty() {
        return prompt.to_string();
    }
    format!(
        "{}\n\n## Starting context\n\nGathered by Loop Rodeo when this hook fired.\n\n{}",
        prompt.trim_end(),
        sections.join("\n\n")
    )
}

/// The preamble every looptag agent gets after the usual prompt layers.
pub fn looptag_agent_preamble(looptag: &str) -> String {
    format!(
        "You are a looptag agent, started by the looptag `{looptag}` on this card. \
You are not the card's main agent: that agent works in the same worktree, and may be running \
right now. Your instructions are the message below.\n\n\
- To send the main agent a message, call `tell_agent`. It is delivered when your run ends and \
the main agent is idle, labelled as coming from `{looptag}`. Ending your turn without calling it \
sends nothing.\n\
- You can stop the main agent with `stop_agent`; use it only when continuing would waste its work.\n\
- `looptag_list`, `looptag_attach`, `looptag_detach` and `looptag_move` change this card's looptags.\n\
- `get_session_log` reads the main agent's conversation.\n\
- You may edit the worktree, but the main agent may be editing it too."
    )
}

/// One message waiting for the main agent, with where it came from.
#[derive(Debug, Clone)]
pub struct PendingMessage {
    pub looptag: String,
    /// Position of the looptag on the card; `None` if it's no longer attached
    /// (its messages go last).
    pub position: Option<i64>,
    pub text: String,
}

/// Merge waiting messages into one follow-up for the main agent: in card
/// order, each under a heading naming its looptag, so the main agent knows
/// they don't come from the operator.
pub fn compose_delivery(messages: &[PendingMessage]) -> Option<String> {
    if messages.is_empty() {
        return None;
    }
    let mut sorted: Vec<(usize, &PendingMessage)> = messages.iter().enumerate().collect();
    sorted.sort_by_key(|(i, m)| (m.position.unwrap_or(i64::MAX), *i));
    let body = sorted
        .iter()
        .map(|(_, m)| format!("## From looptag `{}`\n\n{}", m.looptag, m.text.trim()))
        .collect::<Vec<_>>()
        .join("\n\n");
    Some(format!(
        "# Messages from this card's looptags\n\n\
These come from looptags attached to this card, not from the operator.\n\n{body}"
    ))
}

/// The standing instructions of the card's attached looptags, added to the
/// start of every main-agent turn, in card order.
pub fn compose_turn_start(texts: &[(String, String)]) -> Option<String> {
    if texts.is_empty() {
        return None;
    }
    let body = texts
        .iter()
        .map(|(name, text)| format!("## Looptag `{name}`\n\n{}", text.trim()))
        .collect::<Vec<_>>()
        .join("\n\n");
    Some(format!(
        "# Looptag instructions\n\nStanding instructions from the looptags attached to this card.\n\n{body}"
    ))
}

/// Shorten tool output for the prompt and the record.
pub fn truncate(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    let mut cut = max;
    while !text.is_char_boundary(cut) {
        cut -= 1;
    }
    format!("{}\n… [{} more bytes cut]", &text[..cut], text.len() - cut)
}

#[cfg(test)]
mod tests {
    use executors::executors::BaseCodingAgent;

    use super::*;

    fn profile(e: BaseCodingAgent, v: Option<&str>) -> ExecutorProfileId {
        ExecutorProfileId {
            executor: e,
            variant: v.map(String::from),
        }
    }

    #[test]
    fn model_resolution() {
        let card = profile(BaseCodingAgent::ClaudeCode, None);
        let opus = profile(BaseCodingAgent::ClaudeCode, Some("OPUS"));
        let gone = profile(BaseCodingAgent::ClaudeCode, Some("GONE"));
        let aliases = BTreeMap::from([
            ("strong".to_string(), opus.clone()),
            ("cheap".to_string(), gone.clone()),
        ]);
        let exists = |p: &ExecutorProfileId| p.variant.as_deref() != Some("GONE");

        assert_eq!(
            resolve_model(&ModelChoice::Same, &aliases, &card, exists),
            Ok(card.clone())
        );
        assert_eq!(
            resolve_model(
                &ModelChoice::Alias("strong".into()),
                &aliases,
                &card,
                exists
            ),
            Ok(opus.clone())
        );
        assert_eq!(
            resolve_model(
                &ModelChoice::Alias("normal".into()),
                &aliases,
                &card,
                exists
            ),
            Err(ModelProblem::Unmapped {
                alias: "normal".into()
            })
        );
        assert_eq!(
            resolve_model(&ModelChoice::Alias("cheap".into()), &aliases, &card, exists),
            Err(ModelProblem::Broken {
                alias: "cheap".into(),
                profile: gone
            })
        );
        assert_eq!(
            resolve_model(
                &ModelChoice::Profile("CLAUDE_CODE:OPUS".into()),
                &aliases,
                &card,
                exists
            ),
            Ok(opus)
        );
        assert!(matches!(
            resolve_model(
                &ModelChoice::Profile("NOPE".into()),
                &aliases,
                &card,
                exists
            ),
            Err(ModelProblem::UnknownProfile { .. })
        ));

        let statuses = alias_statuses(&aliases, exists);
        assert_eq!(
            statuses
                .iter()
                .map(|s| (s.alias.as_str(), s.profile.is_some(), s.broken))
                .collect::<Vec<_>>(),
            [
                ("cheap", true, true),
                ("normal", false, false),
                ("strong", true, false)
            ]
        );
    }

    #[test]
    fn firing_vars_fill_known_names_and_leave_the_rest() {
        let vars = FiringVars {
            looptag: "tests-pass".into(),
            firing: 2,
            max_firings: 5,
            trigger: "turn_end".into(),
            gate_output: Some("FAIL x".into()),
            gate_exit_code: Some(1),
        };
        assert_eq!(
            substitute_firing_vars(
                "{{looptag}} {{ firing }}/{{max_firings}} {{gate.exit_code}}: {{gate.output}} {{task_title}}",
                &vars
            ),
            "tests-pass 2/5 1: FAIL x {{task_title}}"
        );
    }

    #[test]
    fn starting_context_lists_gate_and_tools() {
        let items = [ContextItem {
            tool: "get_diff".into(),
            result: "{}".into(),
        }];
        let p = append_starting_context("Review.", Some(("boom", 2)), false, &items);
        assert!(p.starts_with("Review.\n\n## Starting context"));
        assert!(p.contains("exit code 2"));
        assert!(p.contains("### `get_diff`"));
        // A prompt that already quotes the gate output doesn't get it twice.
        let p = append_starting_context("Review.", Some(("boom", 2)), true, &[]);
        assert_eq!(p, "Review.");
    }

    #[test]
    fn deliveries_are_in_card_order_with_detached_looptags_last() {
        let m = |looptag: &str, position: Option<i64>, text: &str| PendingMessage {
            looptag: looptag.into(),
            position,
            text: text.into(),
        };
        assert_eq!(compose_delivery(&[]), None);
        let text = compose_delivery(&[
            m("gone", None, "late"),
            m("review", Some(1), "bug"),
            m("tests", Some(0), "red"),
            m("review", Some(1), "second"),
        ])
        .unwrap();
        let order: Vec<usize> = ["`tests`", "bug", "second", "`gone`"]
            .iter()
            .map(|s| text.find(s).unwrap())
            .collect();
        assert!(order.windows(2).all(|w| w[0] < w[1]), "{text}");
        assert!(text.contains("not from the operator"));
    }

    #[test]
    fn turn_start_text_in_order() {
        assert_eq!(compose_turn_start(&[]), None);
        let t = compose_turn_start(&[("plan".into(), "Plan only.".into())]).unwrap();
        assert!(t.contains("## Looptag `plan`\n\nPlan only."));
    }

    #[test]
    fn truncate_respects_char_boundaries() {
        assert_eq!(truncate("abc", 5), "abc");
        let t = truncate("ééé", 3);
        assert!(t.starts_with("é\n"), "{t}");
    }

    #[test]
    fn profiles_parse() {
        assert_eq!(
            parse_profile("CLAUDE_CODE:OPUS"),
            Some(profile(BaseCodingAgent::ClaudeCode, Some("OPUS")))
        );
        assert_eq!(
            parse_profile("CLAUDE_CODE"),
            Some(profile(BaseCodingAgent::ClaudeCode, None))
        );
        assert_eq!(parse_profile("NOT_AN_AGENT"), None);
    }
}
