//! Standing instructions LR gives coding agents on top of the task prompt.
//!
//! Three layers, each optional and each user-editable: the LR system prompt
//! (global, with a built-in default), the project prompt, and the agent prompt
//! (one per agent, shared by all of its variants). They are combined, in that
//! order, under headings so the agent can tell them apart, and `{{variables}}`
//! are filled in for the run. How the result reaches the agent is up to the
//! executor: see `StandardCodingAgentExecutor::delivers_system_prompt`
//! and `ExecutionEnv::first_message`.

use std::{collections::HashMap, path::Path, str::FromStr};

use executors::executors::BaseCodingAgent;
use serde::Serialize;
use serde_json::Value;
use ts_rs::TS;

/// The LR system prompt used until the user edits it. Describes LR's own
/// tools, so it changes along with them; a user who has edited the prompt
/// keeps their text and stops receiving changes to this default.
pub const DEFAULT_LR_SYSTEM_PROMPT: &str = "\
You are working on a task in Loop Rodeo, a kanban board where each card is a task worked on by a coding agent. The user follows many tasks at once from the board.

If you have the vibe_kanban MCP tools:
- Keep this task's card current with `set_status_summary`; otherwise the card only shows the original prompt. Set it once you understand the task, whenever the state of the work changes materially (blocked, PR opened, waiting on review), and before you finish. Write a line or two for someone scanning the board: where the work stands and anything it needs from them. Link any pull request you open, e.g. `PR open: [#123](https://github.com/org/repo/pull/123), CI green, awaiting review`.
- When you need a decision only the user can make, ask with `ask_user_question` rather than guessing.

To point the user at a file worth reading in a browser (a Markdown write-up, an HTML report, an image), link it by its path, e.g. `[the report](docs/report.md)`: Loop Rodeo opens it from your working copy in a new tab, with Markdown rendered.";

/// A `{{name}}` placeholder that can be used in any of the prompts.
#[derive(Debug, Clone, Copy, Serialize, TS)]
pub struct PromptVariable {
    pub name: &'static str,
    pub description: &'static str,
}

/// Every variable, in the order the settings UI documents them.
pub const PROMPT_VARIABLES: &[PromptVariable] = &[
    PromptVariable {
        name: "project_name",
        description: "Name of the Loop Rodeo project",
    },
    PromptVariable {
        name: "project_id",
        description: "ID of the Loop Rodeo project",
    },
    PromptVariable {
        name: "task_title",
        description: "Title of the task",
    },
    PromptVariable {
        name: "task_id",
        description: "ID of the task",
    },
    PromptVariable {
        name: "attempt_id",
        description: "ID of this attempt at the task",
    },
    PromptVariable {
        name: "project_branch",
        description: "The git branch this attempt works on",
    },
    PromptVariable {
        name: "target_branch",
        description: "The branch the work will merge into. If repos differ, each is listed in project order, e.g. \"main (frontend), develop (backend)\"",
    },
    PromptVariable {
        name: "repos",
        description: "Names of the repositories in this attempt, comma-separated, in project order",
    },
];

/// One repository of the attempt, with the branch its work merges into.
#[derive(Debug, Clone)]
pub struct PromptRepo {
    pub name: String,
    pub target_branch: String,
}

/// The values `{{variables}}` are filled in with for one run.
#[derive(Debug, Clone)]
pub struct PromptContext {
    pub project_name: String,
    pub project_id: String,
    pub task_title: String,
    pub task_id: String,
    pub attempt_id: String,
    pub project_branch: String,
    pub repos: Vec<PromptRepo>,
}

impl PromptContext {
    fn value(&self, name: &str) -> Option<String> {
        Some(match name {
            "project_name" => self.project_name.clone(),
            "project_id" => self.project_id.clone(),
            "task_title" => self.task_title.clone(),
            "task_id" => self.task_id.clone(),
            "attempt_id" => self.attempt_id.clone(),
            "project_branch" => self.project_branch.clone(),
            "target_branch" => self.target_branch(),
            "repos" => self
                .repos
                .iter()
                .map(|r| r.name.as_str())
                .collect::<Vec<_>>()
                .join(", "),
            _ => return None,
        })
    }

    fn target_branch(&self) -> String {
        let first = self.repos.first().map(|r| r.target_branch.as_str());
        if self
            .repos
            .iter()
            .all(|r| Some(r.target_branch.as_str()) == first)
        {
            return first.unwrap_or_default().to_string();
        }
        self.repos
            .iter()
            .map(|r| format!("{} ({})", r.target_branch, r.name))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// Replace each known `{{name}}` (spaces inside the braces allowed) with its
/// value. Unknown names are left as written, so a typo is visible to the
/// agent rather than silently dropped.
pub fn substitute_variables(text: &str, ctx: &PromptContext) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("{{") {
        let after_open = &rest[start + 2..];
        let Some(len) = after_open.find("}}") else {
            break;
        };
        out.push_str(&rest[..start]);
        match ctx.value(after_open[..len].trim()) {
            Some(value) => out.push_str(&value),
            None => out.push_str(&rest[start..start + 2 + len + 2]),
        }
        rest = &after_open[len + 2..];
    }
    out.push_str(rest);
    out
}

/// The user's settings for one run, before variables are filled in.
#[derive(Debug, Clone, Copy, Default)]
pub struct PromptLayers<'a> {
    /// The LR system prompt as configured: `None` means the default.
    pub lr_system_prompt: Option<&'a str>,
    pub project_prompt: Option<&'a str>,
    pub agent_prompt: Option<&'a str>,
}

/// Combine the layers into the text given to the agent, or `None` if every
/// layer is empty.
pub fn compose_system_prompt(layers: PromptLayers<'_>, ctx: &PromptContext) -> Option<String> {
    let lr = layers.lr_system_prompt.unwrap_or(DEFAULT_LR_SYSTEM_PROMPT);
    let sections: Vec<String> = [
        ("Loop Rodeo instructions", Some(lr)),
        ("Project instructions", layers.project_prompt),
        ("Agent instructions", layers.agent_prompt),
    ]
    .into_iter()
    .filter_map(|(heading, text)| {
        let text = text?.trim();
        (!text.is_empty()).then(|| format!("# {heading}\n\n{}", substitute_variables(text, ctx)))
    })
    .collect();
    (!sections.is_empty()).then(|| sections.join("\n\n"))
}

/// A per-variant prompt taken out of `profiles.json`, with the variants that
/// had it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TakenPrompt {
    pub text: String,
    pub variants: Vec<String>,
}

/// Remove every `append_prompt` from the variants in a `profiles.json`
/// document and return them per agent: the default variant's first, then the
/// rest alphabetically, with duplicates (after trimming) dropped.
///
/// Agent prompts used to be set per variant; they are now one per agent. Most
/// installations that set one at all set the same text everywhere, which
/// collapses to that text; where variants differed, nothing is lost.
pub fn take_variant_prompts(profiles: &mut Value) -> HashMap<BaseCodingAgent, Vec<TakenPrompt>> {
    let mut taken = HashMap::new();
    let Some(executors) = profiles.get_mut("executors").and_then(Value::as_object_mut) else {
        return taken;
    };
    for (executor_key, variants) in executors.iter_mut() {
        let Ok(agent) = BaseCodingAgent::from_str(executor_key) else {
            continue;
        };
        let Some(variants) = variants.as_object_mut() else {
            continue;
        };
        let mut names: Vec<String> = variants.keys().cloned().collect();
        names.sort_by_key(|name| (name != "DEFAULT", name.clone()));

        let mut texts: Vec<TakenPrompt> = Vec::new();
        for name in names {
            // A variant is `{ "<EXECUTOR>": { ...settings } }`.
            let Some(settings) = variants.get_mut(&name).and_then(Value::as_object_mut) else {
                continue;
            };
            for config in settings.values_mut().filter_map(Value::as_object_mut) {
                if let Some(Value::String(text)) = config.remove("append_prompt") {
                    let text = text.trim();
                    if text.is_empty() {
                        continue;
                    }
                    match texts.iter_mut().find(|t| t.text == text) {
                        Some(taken) => taken.variants.push(name.clone()),
                        None => texts.push(TakenPrompt {
                            text: text.to_string(),
                            variants: vec![name.clone()],
                        }),
                    }
                }
            }
        }
        if !texts.is_empty() {
            taken.insert(agent, texts);
        }
    }
    taken
}

/// Add migrated prompts to an agent's existing one, skipping any it already
/// contains, so running the migration twice changes nothing.
pub fn merge_agent_prompt(existing: Option<&str>, taken: &[TakenPrompt]) -> String {
    let mut parts: Vec<&str> = existing
        .map(str::trim)
        .filter(|e| !e.is_empty())
        .into_iter()
        .collect();
    for taken in taken {
        if !parts.iter().any(|p| p.contains(taken.text.as_str())) {
            parts.push(&taken.text);
        }
    }
    parts.join("\n\n")
}

/// What [`migrate_variant_prompts`] found.
pub struct VariantPromptMigration {
    /// The prompts taken, per agent.
    pub taken: HashMap<BaseCodingAgent, Vec<TakenPrompt>>,
    /// `profiles.json` without them, to be written once the prompts are safe
    /// in the config.
    pub stripped_profiles: String,
}

/// Read `profiles.json` and take its per-variant prompts, after copying the
/// file to `<name>.pre-agent-prompt` (unless that backup already exists).
/// `Ok(None)` when there is no file or nothing to migrate.
pub fn migrate_variant_prompts(
    profiles_path: &Path,
) -> std::io::Result<Option<VariantPromptMigration>> {
    let Ok(content) = std::fs::read_to_string(profiles_path) else {
        return Ok(None);
    };
    let Ok(mut profiles) = serde_json::from_str::<Value>(&content) else {
        return Ok(None);
    };
    let taken = take_variant_prompts(&mut profiles);
    if taken.is_empty() {
        return Ok(None);
    }
    let backup = profiles_path.with_extension("json.pre-agent-prompt");
    if !backup.exists() {
        std::fs::write(&backup, &content)?;
    }
    Ok(Some(VariantPromptMigration {
        taken,
        stripped_profiles: serde_json::to_string_pretty(&profiles)?,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx() -> PromptContext {
        PromptContext {
            project_name: "LR".into(),
            project_id: "p-1".into(),
            task_title: "Fix it".into(),
            task_id: "t-1".into(),
            attempt_id: "a-1".into(),
            project_branch: "lr/fix-it".into(),
            repos: vec![
                PromptRepo {
                    name: "frontend".into(),
                    target_branch: "main".into(),
                },
                PromptRepo {
                    name: "backend".into(),
                    target_branch: "main".into(),
                },
            ],
        }
    }

    #[test]
    fn every_documented_variable_has_a_value() {
        for var in PROMPT_VARIABLES {
            assert!(ctx().value(var.name).is_some(), "{}", var.name);
        }
    }

    #[test]
    fn substitutes_known_variables_and_keeps_unknown_ones() {
        assert_eq!(
            substitute_variables(
                "{{task_title}} on {{ project_branch }} into {{target_branch}} \
                 for {{repos}}; {{nope}} {{",
                &ctx()
            ),
            "Fix it on lr/fix-it into main for frontend, backend; {{nope}} {{"
        );
    }

    #[test]
    fn target_branch_lists_repos_when_they_differ() {
        let mut ctx = ctx();
        ctx.repos[1].target_branch = "develop".into();
        assert_eq!(
            substitute_variables("{{target_branch}}", &ctx),
            "main (frontend), develop (backend)"
        );
    }

    #[test]
    fn composes_layers_in_order_under_headings() {
        let composed = compose_system_prompt(
            PromptLayers {
                lr_system_prompt: Some("Global for {{project_name}}"),
                project_prompt: Some("  Use pnpm  "),
                agent_prompt: Some("Be brief"),
            },
            &ctx(),
        );
        assert_eq!(
            composed.as_deref(),
            Some(
                "# Loop Rodeo instructions\n\nGlobal for LR\n\n\
                 # Project instructions\n\nUse pnpm\n\n\
                 # Agent instructions\n\nBe brief"
            )
        );
    }

    #[test]
    fn unset_lr_prompt_means_the_default_and_empty_means_none() {
        let default = compose_system_prompt(PromptLayers::default(), &ctx()).unwrap();
        assert!(default.contains("set_status_summary"));

        let cleared = PromptLayers {
            lr_system_prompt: Some(" \n"),
            project_prompt: Some(""),
            agent_prompt: None,
        };
        assert_eq!(compose_system_prompt(cleared, &ctx()), None);
    }

    #[test]
    fn takes_variant_prompts_default_first_without_duplicates() {
        let mut profiles = serde_json::json!({
            "executors": {
                "CLAUDE_CODE": {
                    "SONNET_HIGH": { "CLAUDE_CODE": { "append_prompt": "Shared", "model": "s" } },
                    "PLAN": { "CLAUDE_CODE": { "append_prompt": "Plan only", "plan": true } },
                    "DEFAULT": { "CLAUDE_CODE": { "append_prompt": " Shared\n" } },
                    "OPUS": { "CLAUDE_CODE": { "append_prompt": null } }
                },
                "CURSOR": { "DEFAULT": { "CURSOR_AGENT": { "append_prompt": "Cursor" } } },
                "AMP": { "DEFAULT": { "AMP": { "append_prompt": "" } } },
                "NOT_AN_AGENT": { "DEFAULT": { "X": { "append_prompt": "kept" } } }
            }
        });

        let taken = take_variant_prompts(&mut profiles);
        let prompt = |text: &str, variants: &[&str]| TakenPrompt {
            text: text.to_string(),
            variants: variants.iter().map(|v| v.to_string()).collect(),
        };

        assert_eq!(
            taken[&BaseCodingAgent::ClaudeCode],
            vec![
                prompt("Shared", &["DEFAULT", "SONNET_HIGH"]),
                prompt("Plan only", &["PLAN"])
            ]
        );
        // The legacy "CURSOR" key still names the Cursor agent.
        assert_eq!(
            taken[&BaseCodingAgent::CursorAgent],
            vec![prompt("Cursor", &["DEFAULT"])]
        );
        assert_eq!(taken.len(), 2);

        let claude = &profiles["executors"]["CLAUDE_CODE"];
        assert!(
            claude["DEFAULT"]["CLAUDE_CODE"]
                .get("append_prompt")
                .is_none()
        );
        assert_eq!(claude["SONNET_HIGH"]["CLAUDE_CODE"]["model"], "s");
        assert_eq!(claude["PLAN"]["CLAUDE_CODE"]["plan"], true);
        assert_eq!(
            profiles["executors"]["NOT_AN_AGENT"]["DEFAULT"]["X"]["append_prompt"],
            "kept"
        );
    }

    #[test]
    fn merging_keeps_the_existing_prompt_and_is_idempotent() {
        let taken: Vec<TakenPrompt> = ["A", "B"]
            .map(|text| TakenPrompt {
                text: text.to_string(),
                variants: vec!["DEFAULT".to_string()],
            })
            .to_vec();
        assert_eq!(merge_agent_prompt(None, &taken), "A\n\nB");
        assert_eq!(merge_agent_prompt(Some("Mine"), &taken), "Mine\n\nA\n\nB");
        let once = merge_agent_prompt(Some("Mine"), &taken);
        assert_eq!(merge_agent_prompt(Some(&once), &taken), once);
    }

    #[test]
    fn migration_backs_up_profiles_and_returns_them_stripped() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("profiles.json");
        let original = r#"{"executors":{"AMP":{"DEFAULT":{"AMP":{"append_prompt":"Hi"}}}}}"#;
        std::fs::write(&path, original).unwrap();

        let migration = migrate_variant_prompts(&path).unwrap().unwrap();

        assert_eq!(migration.taken[&BaseCodingAgent::Amp][0].text, "Hi");
        assert!(!migration.stripped_profiles.contains("append_prompt"));
        let backup = dir.path().join("profiles.json.pre-agent-prompt");
        assert_eq!(std::fs::read_to_string(backup).unwrap(), original);
        // Nothing to do without a file.
        assert!(
            migrate_variant_prompts(&dir.path().join("none.json"))
                .unwrap()
                .is_none()
        );
    }
}
