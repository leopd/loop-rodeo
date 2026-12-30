//! Parsing a looptag definition: a directory holding `LOOPTAG.md`, whose YAML
//! frontmatter is everything LR runs deterministically and whose Markdown
//! body is the prompt. Other files in the directory (gate scripts, extra
//! prompts) are referred to by relative path.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use ts_rs::TS;

/// The file every looptag directory must contain.
pub const DEFINITION_FILE: &str = "LOOPTAG.md";

/// Firings per attachment when the definition doesn't say.
pub const DEFAULT_MAX_FIRINGS: u32 = 10;

/// How long a gate script may run when the definition doesn't say.
pub const DEFAULT_GATE_TIMEOUT_SECS: u64 = 10 * 60;

/// The aliases a definition can name instead of a concrete model.
pub const MODEL_ALIASES: &[&str] = &["cheap", "normal", "strong"];

/// Where a hook's prompt goes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(rename_all = "snake_case")]
pub enum HookSession {
    /// A new looptag agent session in the card's workspace.
    #[default]
    Agent,
    /// A follow-up to the card's main agent.
    Main,
}

/// Whether a hook's looptag agent starts afresh at each firing or continues
/// one session.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(rename_all = "snake_case")]
pub enum AgentSession {
    /// A new session at every firing: independent, starts cold.
    #[default]
    Fresh,
    /// One session per attachment, resumed at each firing: remembers what it
    /// found before.
    Persistent,
}

/// How often a turn-end hook fires.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(rename_all = "snake_case")]
pub enum Repeat {
    /// After every main-agent turn that ends naturally, until detached.
    EveryTurn,
    /// Once, then not again until the operator sends the main agent a message.
    #[default]
    OncePerOperatorMessage,
}

/// When a timer hook may fire.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(rename_all = "snake_case")]
pub enum TimerWhen {
    /// Whether or not the main agent is running.
    #[default]
    Any,
    /// Only while the main agent is idle.
    Idle,
    /// Only while the main agent is running.
    Running,
}

/// One tool call in the frontmatter, written either as a bare name
/// (`- get_diff`) or as a one-key map (`- looptag_attach: {name: implement}`).
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
pub struct ToolCall {
    pub tool: String,
    #[ts(type = "Record<string, unknown>")]
    pub args: serde_json::Value,
}

impl<'de> Deserialize<'de> for ToolCall {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Raw {
            Name(String),
            Map(BTreeMap<String, serde_json::Value>),
        }
        match Raw::deserialize(d)? {
            Raw::Name(tool) => Ok(ToolCall {
                tool,
                args: serde_json::Value::Object(Default::default()),
            }),
            Raw::Map(map) => {
                if map.len() != 1 {
                    return Err(serde::de::Error::custom(
                        "a tool call is a name, or a map with exactly one key: the tool's name",
                    ));
                }
                let (tool, args) = map.into_iter().next().unwrap();
                let args = match args {
                    serde_json::Value::Null => serde_json::Value::Object(Default::default()),
                    serde_json::Value::Object(_) => args,
                    _ => {
                        return Err(serde::de::Error::custom(format!(
                            "the arguments of `{tool}` must be a map"
                        )));
                    }
                };
                Ok(ToolCall { tool, args })
            }
        }
    }
}

/// A hook that fires on an event (turn end) or a schedule (timer). The two
/// share one shape; `repeat` belongs to turn end, `every_minutes` and `when`
/// to the timer, and parsing rejects them in the wrong place.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct Hook {
    #[serde(default)]
    pub session: HookSession,
    /// With `session: agent`: a fresh looptag agent at each firing (the
    /// default), or one that persists across firings.
    #[serde(default)]
    pub agent_session: Option<AgentSession>,
    /// A shell command LR runs first, in the workspace. The hook fires only
    /// when it exits non-zero; its output goes into the prompt.
    #[serde(default)]
    pub gate: Option<String>,
    #[serde(default)]
    pub gate_timeout_secs: Option<u64>,
    /// Tool calls LR runs when the hook fires, before any agent starts. Their
    /// results go into the prompt's starting context.
    #[serde(default)]
    pub tools: Vec<ToolCall>,
    /// A Markdown file in the definition's directory to use as this hook's
    /// prompt instead of the body.
    #[serde(default)]
    pub prompt: Option<String>,
    /// Turn end only.
    #[serde(default)]
    pub repeat: Option<Repeat>,
    /// Timer only, required there.
    #[serde(default)]
    pub every_minutes: Option<u32>,
    /// Timer only.
    #[serde(default)]
    pub when: Option<TimerWhen>,
}

/// Standing instructions added to every main-agent turn while attached.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct TurnStartHook {
    #[serde(default)]
    pub prompt: Option<String>,
}

/// The frontmatter of `LOOPTAG.md`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct Frontmatter {
    /// Must match the directory name when given.
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    /// `same` (the card's own agent profile, the default), an alias (`cheap`,
    /// `normal`, `strong`), or a profile as `EXECUTOR` or `EXECUTOR:VARIANT`.
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub max_firings: Option<u32>,
    #[serde(default)]
    pub turn_start: Option<TurnStartHook>,
    #[serde(default)]
    pub turn_end: Option<Hook>,
    #[serde(default)]
    pub timer: Option<Hook>,
}

/// What `model:` asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelChoice {
    /// The card's own executor profile.
    Same,
    Alias(String),
    /// A profile named directly, `EXECUTOR` or `EXECUTOR:VARIANT`.
    Profile(String),
}

impl Frontmatter {
    pub fn model_choice(&self) -> ModelChoice {
        match self.model.as_deref().map(str::trim) {
            None | Some("") | Some("same") => ModelChoice::Same,
            Some(m) if MODEL_ALIASES.contains(&m) => ModelChoice::Alias(m.to_string()),
            Some(m) => ModelChoice::Profile(m.to_string()),
        }
    }

    pub fn max_firings(&self) -> u32 {
        self.max_firings.unwrap_or(DEFAULT_MAX_FIRINGS)
    }
}

/// A parsed definition: frontmatter, body, and every file in its directory.
#[derive(Debug, Clone, PartialEq)]
pub struct ParsedDefinition {
    pub frontmatter: Frontmatter,
    pub body: String,
    /// Relative path → contents, including `LOOPTAG.md`.
    pub files: BTreeMap<String, Vec<u8>>,
    /// SHA-256 over every file, so a firing records exactly what ran.
    pub hash: String,
}

/// Split `---\n<yaml>\n---\n<body>`. A file without frontmatter is all body.
pub fn split_frontmatter(text: &str) -> Result<(&str, &str), String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let Some(rest) = text
        .strip_prefix("---\n")
        .or_else(|| text.strip_prefix("---\r\n"))
    else {
        return Ok(("", text));
    };
    let mut offset = 0;
    for line in rest.split_inclusive('\n') {
        if line.trim_end() == "---" {
            let yaml = &rest[..offset];
            let body = &rest[offset + line.len()..];
            return Ok((yaml, body));
        }
        offset += line.len();
    }
    Err("frontmatter starts with `---` but has no closing `---` line".into())
}

/// A looptag name: lowercase letters, digits, `-` and `_`.
pub fn is_valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

/// Parse a definition directory, given its name and files.
pub fn parse_definition(
    name: &str,
    files: BTreeMap<String, Vec<u8>>,
) -> Result<ParsedDefinition, String> {
    let raw = files
        .get(DEFINITION_FILE)
        .ok_or_else(|| format!("{DEFINITION_FILE} is missing"))?;
    let text = std::str::from_utf8(raw).map_err(|_| format!("{DEFINITION_FILE} is not UTF-8"))?;
    let (yaml, body) = split_frontmatter(text)?;
    let frontmatter: Frontmatter = if yaml.trim().is_empty() {
        Frontmatter::default()
    } else {
        serde_norway::from_str(yaml).map_err(|e| format!("frontmatter: {e}"))?
    };
    if let Some(declared) = &frontmatter.name
        && declared != name
    {
        return Err(format!(
            "frontmatter says `name: {declared}` but the directory is `{name}`"
        ));
    }
    for (label, prompt) in [
        (
            "turn_start.prompt",
            frontmatter
                .turn_start
                .as_ref()
                .and_then(|h| h.prompt.as_ref()),
        ),
        (
            "turn_end.prompt",
            frontmatter
                .turn_end
                .as_ref()
                .and_then(|h| h.prompt.as_ref()),
        ),
        (
            "timer.prompt",
            frontmatter.timer.as_ref().and_then(|h| h.prompt.as_ref()),
        ),
    ] {
        if let Some(path) = prompt
            && !files.contains_key(path.trim_start_matches("./"))
        {
            return Err(format!(
                "{label}: `{path}` is not in the looptag's directory"
            ));
        }
    }
    for (label, hook) in [
        ("turn_end", frontmatter.turn_end.as_ref()),
        ("timer", frontmatter.timer.as_ref()),
    ] {
        if let Some(hook) = hook
            && hook.session == HookSession::Main
            && hook.agent_session.is_some()
        {
            return Err(format!(
                "{label}: `agent_session` applies to `session: agent`, not `session: main`"
            ));
        }
    }
    if let Some(turn_end) = &frontmatter.turn_end
        && (turn_end.every_minutes.is_some() || turn_end.when.is_some())
    {
        return Err("turn_end: `every_minutes` and `when` belong to `timer`".into());
    }
    if let Some(timer) = &frontmatter.timer {
        if timer.repeat.is_some() {
            return Err("timer: `repeat` belongs to `turn_end`".into());
        }
        match timer.every_minutes {
            None => return Err("timer.every_minutes is required".into()),
            Some(0) => return Err("timer.every_minutes must be at least 1".into()),
            Some(_) => {}
        }
    }
    let mut hasher = Sha256::new();
    for (path, contents) in &files {
        hasher.update(path.as_bytes());
        hasher.update([0]);
        hasher.update((contents.len() as u64).to_le_bytes());
        hasher.update(contents);
    }
    let hash = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    Ok(ParsedDefinition {
        frontmatter,
        body: body.trim().to_string(),
        files,
        hash,
    })
}

impl ParsedDefinition {
    /// The prompt text of a hook: its `prompt:` file, or else the body.
    pub fn prompt_text(&self, file: Option<&String>) -> String {
        match file {
            Some(path) => self
                .files
                .get(path.trim_start_matches("./"))
                .map(|b| String::from_utf8_lossy(b).trim().to_string())
                .unwrap_or_default(),
            None => self.body.clone(),
        }
    }

    /// The text added to every main-agent turn, if this looptag has any.
    pub fn turn_start_text(&self) -> Option<String> {
        let hook = self.frontmatter.turn_start.as_ref()?;
        let text = self.prompt_text(hook.prompt.as_ref());
        (!text.is_empty()).then_some(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(md: &str) -> BTreeMap<String, Vec<u8>> {
        BTreeMap::from([(DEFINITION_FILE.to_string(), md.as_bytes().to_vec())])
    }

    #[test]
    fn parses_frontmatter_hooks_and_body() {
        let md = "---\nname: tests-pass\nmodel: cheap\nmax_firings: 5\nturn_end:\n  session: main\n  gate: ./run-tests.sh\n  repeat: every_turn\n  tools:\n    - get_diff\n    - looptag_attach: {name: review}\n---\nFix the tests.\n\n{{gate.output}}\n";
        let def = parse_definition("tests-pass", files(md)).unwrap();
        let fm = &def.frontmatter;
        assert_eq!(fm.model_choice(), ModelChoice::Alias("cheap".into()));
        assert_eq!(fm.max_firings(), 5);
        let te = fm.turn_end.as_ref().unwrap();
        assert_eq!(te.session, HookSession::Main);
        assert_eq!(te.repeat, Some(Repeat::EveryTurn));
        assert_eq!(te.gate.as_deref(), Some("./run-tests.sh"));
        assert_eq!(te.tools[0].tool, "get_diff");
        assert_eq!(te.tools[1].tool, "looptag_attach");
        assert_eq!(te.tools[1].args["name"], "review");
        assert_eq!(def.body, "Fix the tests.\n\n{{gate.output}}");
        assert_eq!(def.hash.len(), 64);
    }

    #[test]
    fn defaults_when_frontmatter_is_absent() {
        let def = parse_definition("x", files("Just a prompt.")).unwrap();
        assert_eq!(def.frontmatter, Frontmatter::default());
        assert_eq!(def.frontmatter.model_choice(), ModelChoice::Same);
        assert_eq!(def.frontmatter.max_firings(), DEFAULT_MAX_FIRINGS);
        assert_eq!(def.body, "Just a prompt.");
    }

    #[test]
    fn a_concrete_profile_is_not_an_alias() {
        let def = parse_definition("x", files("---\nmodel: CLAUDE_CODE:OPUS\n---\nhi")).unwrap();
        assert_eq!(
            def.frontmatter.model_choice(),
            ModelChoice::Profile("CLAUDE_CODE:OPUS".into())
        );
    }

    #[test]
    fn rejects_mismatched_names_unknown_keys_and_missing_prompt_files() {
        let err = parse_definition("a", files("---\nname: b\n---\n")).unwrap_err();
        assert!(err.contains("directory is `a`"), "{err}");

        let err = parse_definition("a", files("---\nturn_end:\n  gaet: x\n---\n")).unwrap_err();
        assert!(err.contains("gaet"), "{err}");

        let err =
            parse_definition("a", files("---\nturn_end:\n  prompt: end.md\n---\n")).unwrap_err();
        assert!(err.contains("end.md"), "{err}");

        let err =
            parse_definition("a", files("---\ntimer:\n  repeat: every_turn\n---\n")).unwrap_err();
        assert!(err.contains("belongs to `turn_end`"), "{err}");

        let err = parse_definition("a", files("---\ntimer: {}\n---\n")).unwrap_err();
        assert!(err.contains("required"), "{err}");

        let err = parse_definition("a", files("---\nmodel: x\nbody")).unwrap_err();
        assert!(err.contains("closing"), "{err}");

        let err = parse_definition(
            "a",
            files("---\nturn_end:\n  tools:\n    - {a: {}, b: {}}\n---\n"),
        )
        .unwrap_err();
        assert!(err.contains("exactly one key"), "{err}");
    }

    #[test]
    fn hook_prompt_files_and_turn_start_text() {
        let mut f = files(
            "---\nturn_start: {}\ntimer:\n  every_minutes: 5\n  prompt: ./tick.md\n---\nAlways plan first.",
        );
        f.insert("tick.md".into(), b"Check progress.\n".to_vec());
        let def = parse_definition("p", f).unwrap();
        assert_eq!(def.turn_start_text().as_deref(), Some("Always plan first."));
        let timer = def.frontmatter.timer.as_ref().unwrap();
        assert_eq!(def.prompt_text(timer.prompt.as_ref()), "Check progress.");
        assert_eq!(timer.every_minutes, Some(5));
    }

    #[test]
    fn the_hash_covers_every_file() {
        let a = parse_definition("p", files("hi")).unwrap();
        let mut f = files("hi");
        f.insert("gate.sh".into(), b"exit 1".to_vec());
        let b = parse_definition("p", f).unwrap();
        assert_ne!(a.hash, b.hash);
    }

    #[test]
    fn agent_sessions_are_fresh_unless_persistent() {
        let def = parse_definition(
            "r",
            files("---\nturn_end:\n  agent_session: persistent\n---\nReview."),
        )
        .unwrap();
        let hook = def.frontmatter.turn_end.as_ref().unwrap();
        assert_eq!(hook.agent_session, Some(AgentSession::Persistent));
        let def = parse_definition("r", files("---\nturn_end: {}\n---\nReview.")).unwrap();
        assert_eq!(
            def.frontmatter
                .turn_end
                .unwrap()
                .agent_session
                .unwrap_or_default(),
            AgentSession::Fresh
        );
        let err = parse_definition(
            "r",
            files("---\ntimer:\n  every_minutes: 1\n  session: main\n  agent_session: persistent\n---\nx"),
        )
        .unwrap_err();
        assert!(err.contains("agent_session"), "{err}");
    }

    #[test]
    fn names() {
        assert!(is_valid_name("tests-pass_2"));
        assert!(!is_valid_name("Tests"));
        assert!(!is_valid_name("a/b"));
        assert!(!is_valid_name(""));
    }
}
