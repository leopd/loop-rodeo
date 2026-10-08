//! Runtime model discovery.
//!
//! The bundled `default_profiles.json` enumerates one profile variant per
//! (model × effort) pair, which goes stale every time a provider ships a model.
//! This module asks the *installed* agents what they support and synthesizes the
//! same kind of variants at runtime, layered on top of the static list:
//!
//! ```text
//! bundled defaults  ⊕  discovered variants  ⊕  user overrides (always win)
//! ```
//!
//! Discovery is best-effort by construction: agents without a listing mechanism
//! (see `StandardCodingAgentExecutor::discover_models`) keep using the static
//! list, as do agents that are not installed, not logged in, or offline.

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{LazyLock, RwLock},
    time::Duration,
};

use serde::{Deserialize, Serialize};
use tokio::sync::mpsc::UnboundedSender;
use ts_rs::TS;

/// Real captured agent output, shared by the per-agent parser tests.
#[cfg(test)]
pub mod fixtures;

use crate::{
    executors::{BaseCodingAgent, CodingAgent, DiscoveredModel, StandardCodingAgentExecutor},
    profile::{ExecutorConfigs, ExecutorProfileId, canonical_variant_key},
};

/// Per-agent budget for a discovery probe. Agents are probed concurrently, so
/// this bounds the whole pass, not the sum. Generous because a cold `npx` fetch
/// of the pinned CLI can dominate the first run.
const PROBE_TIMEOUT: Duration = Duration::from_secs(45);

const CACHE_VERSION: u32 = 1;

/// A synthesized profile variant backed by a discovered model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiscoveredVariant {
    /// SCREAMING_SNAKE_CASE profile variant key, e.g. `GPT_5_2_CODEX_HIGH`.
    pub key: String,
    /// Display label for the UI. Set explicitly rather than derived from `key`,
    /// so agent-supplied names survive round-tripping.
    pub label: String,
    pub description: Option<String>,
    pub model_id: String,
    pub effort: Option<String>,
    pub is_default: bool,
    pub config: CodingAgent,
}

/// UI-facing view of a discovered variant (everything except the agent config).
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DiscoveredModelInfo {
    pub executor: BaseCodingAgent,
    pub variant: String,
    pub label: String,
    pub description: Option<String>,
    pub model_id: String,
    pub effort: Option<String>,
    pub is_default: bool,
}

impl DiscoveredVariant {
    fn info(&self, executor: BaseCodingAgent) -> DiscoveredModelInfo {
        DiscoveredModelInfo {
            executor,
            variant: self.key.clone(),
            label: self.label.clone(),
            description: self.description.clone(),
            model_id: self.model_id.clone(),
            effort: self.effort.clone(),
            is_default: self.is_default,
        }
    }
}

type DiscoveredMap = HashMap<BaseCodingAgent, Vec<DiscoveredVariant>>;

static DISCOVERED: LazyLock<RwLock<DiscoveredMap>> = LazyLock::new(|| RwLock::new(HashMap::new()));

// ---------------------------------------------------------------------------
// Manual discovery runs
// ---------------------------------------------------------------------------

/// Severity of a line in the live run log.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum DiscoveryLogLevel {
    Info,
    Warn,
    Error,
}

/// A message streamed to the UI while a manual discovery run is in flight.
///
/// Discovery spawns agent CLIs and can fail in many quiet ways, so the run is
/// narrated rather than summarised after the fact — the user watches it happen
/// and decides whether to keep the result.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DiscoveryEvent {
    Log {
        level: DiscoveryLogLevel,
        message: String,
    },
    /// Terminal message: the run finished and a result is pending confirmation.
    Summary(DiscoverySummary),
    /// Terminal message: the run itself broke, so there is nothing to confirm.
    Failed { message: String },
}

/// What applying a finished run would change, per agent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct AgentDiscoveryDiff {
    pub executor: BaseCodingAgent,
    /// Variant labels that would appear.
    pub added: Vec<String>,
    /// Variant labels that would disappear.
    pub removed: Vec<String>,
    /// Variants that would be left alone.
    pub unchanged: u32,
    /// False when the agent was skipped because it isn't installed. Its existing
    /// entry in the file is preserved rather than treated as "removed".
    pub probed: bool,
    /// Set when the probe ran and failed. The agent's existing entry is kept.
    pub error: Option<String>,
}

/// Result of a finished run, held pending the user's decision.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DiscoverySummary {
    /// Identifies this run when confirming or discarding it.
    pub run_id: String,
    pub agents: Vec<AgentDiscoveryDiff>,
    pub total_added: u32,
    pub total_removed: u32,
    pub total_unchanged: u32,
    /// True when applying would change nothing — the UI can say "already up to
    /// date" instead of asking a pointless question.
    pub is_noop: bool,
    /// Absolute path the current file would be renamed to on apply.
    pub backup_path: Option<String>,
}

/// A finished run awaiting confirmation. Only the most recent is kept.
#[derive(Debug, Clone)]
struct PendingRun {
    id: String,
    /// Full replacement contents for the models file.
    cache: CacheFile,
    /// Variants to merge into the in-memory profile cache on apply.
    variants: DiscoveredMap,
    summary: DiscoverySummary,
}

static PENDING: LazyLock<RwLock<Option<PendingRun>>> = LazyLock::new(|| RwLock::new(None));

#[derive(Debug, thiserror::Error)]
pub enum DiscoveryApplyError {
    #[error("no discovery run is awaiting confirmation")]
    NothingPending,
    #[error("that discovery run is no longer current; re-run discovery")]
    StaleRun,
    #[error("failed to back up the existing models file: {0}")]
    Backup(std::io::Error),
    #[error("failed to write the models file: {0}")]
    Write(std::io::Error),
}

/// Build the profile variant key for a (model, effort) pair.
///
/// The result is run through `canonical_variant_key` so it is a fixed point of
/// the normalisation `ExecutorConfigs::canonicalise` applies on load — otherwise
/// a discovered key could be silently rewritten and stop matching.
pub fn variant_key(model_id: &str, effort: Option<&str>) -> String {
    let base = match effort {
        Some(effort) => format!("{model_id}_{effort}"),
        None => model_id.to_string(),
    };
    // Model ids carry `.`, `-` and `/` (e.g. `anthropic/claude-sonnet-4.6`);
    // variant keys may not, so flatten separators before canonicalising.
    let flattened: String = base
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    let collapsed = flattened
        .split('_')
        .filter(|segment| !segment.is_empty())
        .collect::<Vec<_>>()
        .join("_");
    canonical_variant_key(collapsed)
}

/// Human label for a (model, effort) pair, e.g. `gpt-5.2-codex` + `high`.
pub fn variant_label(model: &DiscoveredModel, effort: Option<&str>) -> String {
    match effort {
        Some(effort) => format!("{} {}", model.label(), title_case(effort)),
        None => model.label().to_string(),
    }
}

fn title_case(value: &str) -> String {
    let mut chars = value.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

/// Ceiling on variants synthesized for one agent.
///
/// This is a blast radius limit, not a real product constraint: the biggest
/// honest response seen is ~30 variants, and a provider that starts returning
/// thousands (or a parser that misreads prose as model ids) should degrade to a
/// truncated list with a loud log rather than flood the selector and the file.
const MAX_VARIANTS_PER_AGENT: usize = 500;

/// Expand discovered models into profile variants via the agent's own
/// `config_for_model` mapping.
///
/// Models that expose effort levels produce one variant per level; models that
/// don't produce a single variant. Combinations the agent rejects are skipped.
///
/// Hostile to malformed input on purpose — this is the choke point every agent's
/// parser feeds into, so the invariants that protect the rest of VK (non-empty
/// keys, no `DEFAULT` shadowing, no duplicates, a bounded count) are enforced
/// here once rather than in each parser.
pub fn expand_variants(agent: &CodingAgent, models: &[DiscoveredModel]) -> Vec<DiscoveredVariant> {
    let mut variants = Vec::new();
    let mut seen = HashSet::new();
    let mut collisions = 0usize;
    let mut blank_ids = 0usize;

    for model in models {
        // A blank or punctuation-only id normalises to an empty variant key,
        // which would be unselectable and would collide with the next one.
        if variant_key(&model.id, None).is_empty() {
            blank_ids += 1;
            continue;
        }

        let efforts: Vec<Option<&str>> = if model.effort_levels.is_empty() {
            vec![None]
        } else {
            model
                .effort_levels
                .iter()
                .map(|effort| effort.trim())
                .filter(|effort| !effort.is_empty())
                .map(Some)
                .collect()
        };
        // Every reported effort was blank; fall back to the no-effort variant
        // rather than dropping the model.
        let efforts = if efforts.is_empty() {
            vec![None]
        } else {
            efforts
        };

        for effort in efforts {
            if variants.len() >= MAX_VARIANTS_PER_AGENT {
                tracing::warn!(
                    "Truncating discovered variants at {MAX_VARIANTS_PER_AGENT}; \
                     the agent reported more models than VK will synthesize"
                );
                return variants;
            }
            let Some(config) = agent.config_for_model(model, effort) else {
                continue;
            };
            let key = variant_key(&model.id, effort);
            // A discovered key must never shadow DEFAULT or a duplicate.
            if key == "DEFAULT" {
                continue;
            }
            if !seen.insert(key.clone()) {
                // Two distinct ids can normalise to one key (`foo.bar` and
                // `foo-bar`). First wins; say so rather than losing it silently.
                collisions += 1;
                continue;
            }
            let is_default = model.is_default
                && match (&effort, &model.default_effort) {
                    (Some(effort), Some(default)) => *effort == default.as_str(),
                    (None, _) => true,
                    _ => false,
                };
            variants.push(DiscoveredVariant {
                key,
                label: variant_label(model, effort),
                description: model.description.clone(),
                model_id: model.id.clone(),
                effort: effort.map(str::to_string),
                is_default,
                config,
            });
        }
    }

    if blank_ids > 0 {
        tracing::warn!("Skipped {blank_ids} discovered model(s) with an unusable id");
    }
    if collisions > 0 {
        tracing::warn!(
            "Skipped {collisions} discovered variant(s) whose key collided with an earlier one"
        );
    }

    variants
}

/// Look up the config a discovered variant would contribute, if any.
///
/// `ExecutorConfigs::compute_overrides` uses this to avoid persisting
/// discovered variants into the user's `profiles.json`.
pub fn discovered_config(executor: BaseCodingAgent, variant: &str) -> Option<CodingAgent> {
    let map = DISCOVERED.read().ok()?;
    map.get(&executor)?
        .iter()
        .find(|candidate| candidate.key == variant)
        .map(|candidate| candidate.config.clone())
}

/// Every discovered variant, for the UI.
pub fn discovered_info() -> Vec<DiscoveredModelInfo> {
    let Ok(map) = DISCOVERED.read() else {
        return Vec::new();
    };
    let mut infos: Vec<DiscoveredModelInfo> = map
        .iter()
        .flat_map(|(executor, variants)| {
            variants.iter().map(move |variant| variant.info(*executor))
        })
        .collect();
    infos.sort_by(|a, b| {
        (a.executor.to_string(), a.label.clone()).cmp(&(b.executor.to_string(), b.label.clone()))
    });
    infos
}

/// Seed the discovered set directly. Test-only: the real path goes through
/// `refresh_all`, which needs live agents.
#[cfg(test)]
pub fn set_discovered_for_test(executor: BaseCodingAgent, variants: Vec<DiscoveredVariant>) {
    store(executor, variants);
}

fn store(executor: BaseCodingAgent, variants: Vec<DiscoveredVariant>) {
    if let Ok(mut map) = DISCOVERED.write() {
        map.insert(executor, variants);
    }
}

/// Remove ANSI CSI escape sequences from CLI output.
///
/// `capture_listing` sets `NO_COLOR`, but that is a request, not a guarantee —
/// and a model id carrying escape bytes would be handed straight to `--model`,
/// failing in a way that reads like "the model doesn't exist". Line parsers run
/// their input through this first.
pub fn strip_ansi(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            out.push(c);
            continue;
        }
        // ESC [ params... final-byte  (also tolerate a bare ESC x form)
        if chars.peek() == Some(&'[') {
            chars.next();
            // Parameter and intermediate bytes, then a final byte in @..~.
            for c in chars.by_ref() {
                if ('\u{40}'..='\u{7e}').contains(&c) {
                    break;
                }
            }
        } else {
            chars.next();
        }
    }
    out
}

/// Run a listing command and capture its stdout.
///
/// Shared by the agents whose discovery is "run a subcommand and parse lines".
/// stderr is folded in because some CLIs report auth failures there while still
/// exiting zero, and callers need to see that text to tell "not logged in" apart
/// from "no models".
pub async fn capture_listing(
    parts: crate::command::CommandParts,
    env: Option<&HashMap<String, String>>,
) -> Result<String, crate::executors::ExecutorError> {
    use crate::executors::ExecutorError;

    let (program_path, args) = parts.into_resolved().await?;
    let mut command = tokio::process::Command::new(program_path);
    command
        .kill_on_drop(true)
        .stdin(std::process::Stdio::null())
        .env("NPM_CONFIG_LOGLEVEL", "error")
        .env("NODE_NO_WARNINGS", "1")
        .env("NO_COLOR", "1")
        .args(&args);
    for (key, value) in env.into_iter().flatten() {
        command.env(key, value);
    }

    let output = command.output().await.map_err(ExecutorError::Io)?;
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !stderr.trim().is_empty() {
        text.push('\n');
        text.push_str(&stderr);
    }
    Ok(text)
}

// ---------------------------------------------------------------------------
// Disk cache
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CacheEntry {
    /// Config-derived key; a different agent config can mean different models.
    config_key: String,
    /// Unix seconds.
    fetched_at: u64,
    authenticated: bool,
    models: Vec<DiscoveredModel>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct CacheFile {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    entries: HashMap<String, CacheEntry>,
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn load_cache() -> CacheFile {
    let path = workspace_utils::assets::models_cache_path();
    let Ok(content) = std::fs::read_to_string(&path) else {
        return CacheFile::default();
    };
    match serde_json::from_str::<CacheFile>(&content) {
        Ok(cache) if cache.version == CACHE_VERSION => cache,
        Ok(_) => {
            tracing::info!("Discarding model cache from an older format version");
            CacheFile::default()
        }
        Err(e) => {
            tracing::warn!("Failed to parse model discovery cache: {e}");
            CacheFile::default()
        }
    }
}

// ---------------------------------------------------------------------------
// Discovery pass
// ---------------------------------------------------------------------------

fn config_key(agent: &CodingAgent) -> String {
    serde_json::to_string(agent).unwrap_or_default()
}

/// Outcome of probing a single agent.
enum ProbeOutcome {
    /// Fresh model list.
    Models(Vec<DiscoveredModel>, bool),
    /// The agent has no discovery mechanism, or reported nothing usable.
    Nothing,
    /// The probe ran and failed. The existing file entry is preserved.
    Failed(String),
}

async fn probe_one(executor: BaseCodingAgent, agent: &CodingAgent) -> ProbeOutcome {
    match tokio::time::timeout(PROBE_TIMEOUT, agent.discover_models()).await {
        Ok(Ok(Some(discovery))) => ProbeOutcome::Models(discovery.models, discovery.authenticated),
        Ok(Ok(None)) => ProbeOutcome::Nothing,
        Ok(Err(e)) => {
            tracing::warn!("Model discovery failed for {executor}: {e}");
            ProbeOutcome::Failed(e.to_string())
        }
        Err(_) => {
            tracing::warn!("Model discovery timed out for {executor}");
            ProbeOutcome::Failed(format!("timed out after {}s", PROBE_TIMEOUT.as_secs()))
        }
    }
}

/// Probe every installed agent and stage the result for confirmation.
///
/// Nothing is written to disk and nothing becomes selectable until
/// [`apply_pending`] is called with the returned `run_id`. Progress is narrated
/// through `events` so the user can watch the probes happen.
///
/// Agents reporting `AvailabilityInfo::NotFound` are skipped — we never pay a
/// cold `npx` fetch for an agent the user doesn't have — and their existing file
/// entries are carried over untouched rather than counted as removals.
pub async fn run_discovery(events: &UnboundedSender<DiscoveryEvent>) -> DiscoverySummary {
    let emit = |level: DiscoveryLogLevel, message: String| {
        // A closed receiver just means the UI navigated away; keep probing so the
        // result is still staged for when they come back.
        let _ = events.send(DiscoveryEvent::Log { level, message });
    };

    let profiles = ExecutorConfigs::get_cached();
    // Start from what's on disk so skipped agents keep their models.
    let mut cache = load_cache();
    let previous = snapshot_discovered();

    let mut skipped: Vec<AgentDiscoveryDiff> = Vec::new();
    let mut probes = Vec::new();

    for &executor in profiles.executors.keys() {
        let Some(agent) = profiles.get_coding_agent(&ExecutorProfileId::new(executor)) else {
            continue;
        };
        if !agent.get_availability_info().is_available() {
            emit(
                DiscoveryLogLevel::Info,
                format!("{executor}: not installed — skipping, existing entry kept"),
            );
            skipped.push(AgentDiscoveryDiff {
                executor,
                added: Vec::new(),
                removed: Vec::new(),
                unchanged: previous.get(&executor).map_or(0, |v| v.len() as u32),
                probed: false,
                error: None,
            });
            continue;
        }
        emit(
            DiscoveryLogLevel::Info,
            format!("{executor}: probing for available models…"),
        );
        probes.push(async move {
            let outcome = probe_one(executor, &agent).await;
            (executor, agent, outcome)
        });
    }

    if probes.is_empty() && skipped.is_empty() {
        emit(
            DiscoveryLogLevel::Warn,
            "No coding agents configured — nothing to probe".to_string(),
        );
    }

    let results = futures::future::join_all(probes).await;

    let mut agents: Vec<AgentDiscoveryDiff> = Vec::new();
    for (executor, agent, outcome) in results {
        match outcome {
            ProbeOutcome::Models(models, authenticated) => {
                if !authenticated {
                    emit(
                        DiscoveryLogLevel::Warn,
                        format!(
                            "{executor}: answered but reports it is not logged in — the list may \
                             be the CLI's built-in fallback rather than your real entitlements"
                        ),
                    );
                }
                let variants = expand_variants(&agent, &models);
                emit(
                    DiscoveryLogLevel::Info,
                    format!(
                        "{executor}: {} model(s) → {} selectable variant(s)",
                        models.len(),
                        variants.len()
                    ),
                );
                if variants.is_empty() {
                    emit(
                        DiscoveryLogLevel::Warn,
                        format!("{executor}: no usable variants — existing entry kept"),
                    );
                    agents.push(AgentDiscoveryDiff {
                        executor,
                        added: Vec::new(),
                        removed: Vec::new(),
                        unchanged: previous.get(&executor).map_or(0, |v| v.len() as u32),
                        probed: true,
                        error: Some("probe returned no usable variants".to_string()),
                    });
                    continue;
                }
                agents.push(diff_variants(
                    executor,
                    previous.get(&executor).map(Vec::as_slice).unwrap_or(&[]),
                    &variants,
                ));
                cache.entries.insert(
                    executor.to_string(),
                    CacheEntry {
                        config_key: config_key(&agent),
                        fetched_at: now_secs(),
                        authenticated,
                        models,
                    },
                );
            }
            ProbeOutcome::Nothing => {
                emit(
                    DiscoveryLogLevel::Info,
                    // Deliberately not "no discovery support": `Ok(None)` also
                    // means "asked, got nothing usable" — e.g. cursor-agent when
                    // logged out — and claiming the agent can't be probed sends
                    // the user looking in the wrong place.
                    format!(
                        "{executor}: reported no usable models (not supported, or not logged in) \
                         — static list stands"
                    ),
                );
                agents.push(AgentDiscoveryDiff {
                    executor,
                    added: Vec::new(),
                    removed: Vec::new(),
                    unchanged: previous.get(&executor).map_or(0, |v| v.len() as u32),
                    probed: true,
                    error: None,
                });
            }
            ProbeOutcome::Failed(error) => {
                emit(
                    DiscoveryLogLevel::Error,
                    format!("{executor}: {error} — existing entry kept"),
                );
                agents.push(AgentDiscoveryDiff {
                    executor,
                    added: Vec::new(),
                    removed: Vec::new(),
                    unchanged: previous.get(&executor).map_or(0, |v| v.len() as u32),
                    probed: true,
                    error: Some(error),
                });
            }
        }
    }

    agents.extend(skipped);
    agents.sort_by_key(|diff| diff.executor.to_string());

    cache.version = CACHE_VERSION;

    // Rebuild the variant map that applying would install, including carried-over
    // entries, so apply is a straight assignment rather than a second merge.
    let mut variants: DiscoveredMap = HashMap::new();
    for (executor_key, entry) in &cache.entries {
        let Ok(executor) = executor_key.parse::<BaseCodingAgent>() else {
            continue;
        };
        let Some(agent) = profiles.get_coding_agent(&ExecutorProfileId::new(executor)) else {
            continue;
        };
        let expanded = expand_variants(&agent, &entry.models);
        if !expanded.is_empty() {
            variants.insert(executor, expanded);
        }
    }

    let summary = build_summary(agents, backup_path_for_now());
    emit(
        DiscoveryLogLevel::Info,
        if summary.is_noop {
            "Done — no changes.".to_string()
        } else {
            format!(
                "Done — {} added, {} removed.",
                summary.total_added, summary.total_removed
            )
        },
    );

    if let Ok(mut pending) = PENDING.write() {
        *pending = Some(PendingRun {
            id: summary.run_id.clone(),
            cache,
            variants,
            summary: summary.clone(),
        });
    }

    let _ = events.send(DiscoveryEvent::Summary(summary.clone()));
    summary
}

/// Totals and the no-op verdict, derived from per-agent diffs.
fn build_summary(agents: Vec<AgentDiscoveryDiff>, backup_path: Option<String>) -> DiscoverySummary {
    let total_added: u32 = agents.iter().map(|a| a.added.len() as u32).sum();
    let total_removed: u32 = agents.iter().map(|a| a.removed.len() as u32).sum();
    let total_unchanged: u32 = agents.iter().map(|a| a.unchanged).sum();
    DiscoverySummary {
        run_id: uuid::Uuid::new_v4().to_string(),
        agents,
        total_added,
        total_removed,
        total_unchanged,
        is_noop: total_added == 0 && total_removed == 0,
        backup_path,
    }
}

/// Compare the variants a probe produced against those currently in effect.
///
/// Keyed on the variant key, since that is what a saved config refers to; the
/// label is carried for display because it is what the user recognises.
fn diff_variants(
    executor: BaseCodingAgent,
    previous: &[DiscoveredVariant],
    next: &[DiscoveredVariant],
) -> AgentDiscoveryDiff {
    let before: HashMap<&str, &DiscoveredVariant> =
        previous.iter().map(|v| (v.key.as_str(), v)).collect();
    let after: HashMap<&str, &DiscoveredVariant> =
        next.iter().map(|v| (v.key.as_str(), v)).collect();

    let mut added: Vec<String> = next
        .iter()
        .filter(|v| !before.contains_key(v.key.as_str()))
        .map(|v| v.label.clone())
        .collect();
    let mut removed: Vec<String> = previous
        .iter()
        .filter(|v| !after.contains_key(v.key.as_str()))
        .map(|v| v.label.clone())
        .collect();
    added.sort();
    removed.sort();

    let unchanged = next
        .iter()
        .filter(|v| before.contains_key(v.key.as_str()))
        .count() as u32;

    AgentDiscoveryDiff {
        executor,
        added,
        removed,
        unchanged,
        probed: true,
        error: None,
    }
}

fn snapshot_discovered() -> DiscoveredMap {
    DISCOVERED.read().map(|map| map.clone()).unwrap_or_default()
}

/// The summary awaiting confirmation, if any.
pub fn pending_summary() -> Option<DiscoverySummary> {
    PENDING
        .read()
        .ok()
        .and_then(|pending| pending.as_ref().map(|run| run.summary.clone()))
}

/// Accept a finished run: back up the current models file, write the new one,
/// and make the variants selectable.
///
/// The old file is renamed rather than copied, so reverting is a matter of
/// renaming it back — no bespoke restore path to get wrong.
pub fn apply_pending(run_id: &str) -> Result<DiscoverySummary, DiscoveryApplyError> {
    let run = {
        let mut pending = PENDING
            .write()
            .map_err(|_| DiscoveryApplyError::NothingPending)?;
        let matches = pending
            .as_ref()
            .map(|run| run.id == run_id)
            .ok_or(DiscoveryApplyError::NothingPending)?;
        if !matches {
            return Err(DiscoveryApplyError::StaleRun);
        }
        pending.take().ok_or(DiscoveryApplyError::NothingPending)?
    };

    let backup = backup_existing_models_file().map_err(DiscoveryApplyError::Backup)?;
    if let Some(path) = &backup {
        tracing::info!("Previous model list moved to {}", tidy_for_display(path));
    }

    let content = serde_json::to_string_pretty(&run.cache)
        .map_err(|e| DiscoveryApplyError::Write(e.into()))?;
    std::fs::write(models_file_path(), content).map_err(DiscoveryApplyError::Write)?;

    for (executor, variants) in &run.variants {
        store(*executor, variants.clone());
        ExecutorConfigs::apply_discovered(*executor, variants);
    }
    tracing::info!(
        "Applied discovered models for {} agent(s)",
        run.variants.len()
    );

    let mut summary = run.summary;
    summary.backup_path = backup.as_deref().map(tidy_for_display);
    Ok(summary)
}

/// Throw away a finished run without touching disk or the live config.
pub fn discard_pending(run_id: &str) -> bool {
    let Ok(mut pending) = PENDING.write() else {
        return false;
    };
    if pending.as_ref().is_some_and(|run| run.id == run_id) {
        *pending = None;
        return true;
    }
    false
}

fn models_file_path() -> PathBuf {
    workspace_utils::assets::models_cache_path()
}

/// Tidy a path for display.
///
/// In dev builds the asset dir is reached via `crates/utils/../../dev_assets`,
/// which is correct but unreadable — and this string is what we tell the user to
/// rename in order to revert, so it needs to be copy-pasteable. Resolving the
/// parent (which exists even when the file itself does not yet) collapses the
/// traversal without requiring the target to exist.
fn tidy_for_display(path: &std::path::Path) -> String {
    let Some(parent) = path.parent() else {
        return path.display().to_string();
    };
    let Some(name) = path.file_name() else {
        return path.display().to_string();
    };
    match parent.canonicalize() {
        Ok(resolved) => resolved.join(name).display().to_string(),
        Err(_) => path.display().to_string(),
    }
}

/// `models_cache.json` -> `models_cache.20261007T031451Z.json`.
///
/// Colons are illegal in Windows filenames, so the timestamp is compact rather
/// than RFC 3339.
fn backup_path_for(path: &std::path::Path, now: chrono::DateTime<chrono::Utc>) -> PathBuf {
    let stamp = now.format("%Y%m%dT%H%M%SZ").to_string();
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "models_cache".to_string());
    let extension = path
        .extension()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "json".to_string());
    path.with_file_name(format!("{stem}.{stamp}.{extension}"))
}

/// Where a backup taken right now would land, for display before the user commits.
fn backup_path_for_now() -> Option<String> {
    let path = models_file_path();
    path.exists()
        .then(|| tidy_for_display(&backup_path_for(&path, chrono::Utc::now())))
}

fn backup_existing_models_file() -> std::io::Result<Option<PathBuf>> {
    let path = models_file_path();
    if !path.exists() {
        return Ok(None);
    }
    let backup = backup_path_for(&path, chrono::Utc::now());
    std::fs::rename(&path, &backup)?;
    Ok(Some(backup))
}

/// Apply whatever is already on disk, without probing.
///
/// This is the whole of startup: discovery is a manual action, so the file is the
/// source of truth for which models exist. Variants are re-derived from the
/// stored model lists on every launch, which means a hand-edited file takes
/// effect immediately and changes to key synthesis apply without invalidation.
pub fn init_on_startup() {
    let cache = load_cache();
    if cache.entries.is_empty() {
        tracing::info!(
            "No discovered models on file ({}); using the bundled model list. \
             Use Settings → Agents → Check for new models to probe.",
            tidy_for_display(&models_file_path())
        );
        return;
    }

    let profiles = ExecutorConfigs::get_cached();
    let mut applied = 0usize;
    for (executor_key, entry) in &cache.entries {
        let Ok(executor) = executor_key.parse::<BaseCodingAgent>() else {
            tracing::warn!("Ignoring unknown executor {executor_key:?} in the models file");
            continue;
        };
        let Some(agent) = profiles.get_coding_agent(&ExecutorProfileId::new(executor)) else {
            continue;
        };
        let variants = expand_variants(&agent, &entry.models);
        if variants.is_empty() {
            continue;
        }
        applied += variants.len();
        store(executor, variants.clone());
        ExecutorConfigs::apply_discovered(executor, &variants);
    }

    tracing::info!(
        "Loaded {applied} model variant(s) for {} agent(s) from {}",
        cache.entries.len(),
        tidy_for_display(&models_file_path())
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variant_key_flattens_separators_and_is_a_fixed_point() {
        let key = variant_key("gpt-5.2-codex", Some("high"));
        assert_eq!(key, "GPT_5_2_CODEX_HIGH");
        // Must survive ExecutorConfigs::canonicalise unchanged.
        assert_eq!(canonical_variant_key(&key), key);
    }

    #[test]
    fn variant_key_handles_claude_context_window_suffixes() {
        // Claude Code's catalogue uses bracketed context-window aliases, which must
        // not collide with the plain alias of the same model. `canonical_variant_key`
        // splits the digit/letter boundary in `1m`, hence `1_M` — ugly but harmless,
        // because `DiscoveredVariant::label` carries the display name separately
        // rather than deriving it from the key.
        let windowed = variant_key("opus[1m]", Some("high"));
        assert_eq!(windowed, "OPUS_1_M_HIGH");
        assert_eq!(canonical_variant_key(&windowed), windowed);
        assert_ne!(windowed, variant_key("opus", Some("high")));
    }

    #[test]
    fn variant_key_handles_provider_prefixed_ids() {
        let key = variant_key("anthropic/claude-sonnet-4.6", None);
        assert_eq!(key, "ANTHROPIC_CLAUDE_SONNET_4_6");
        assert_eq!(canonical_variant_key(&key), key);
    }

    #[test]
    fn variant_key_without_effort_omits_suffix() {
        assert_eq!(variant_key("composer-2", None), "COMPOSER_2");
    }

    #[test]
    fn variant_label_appends_title_cased_effort() {
        let model = DiscoveredModel {
            display_name: Some("GPT-5.2 Codex".to_string()),
            ..DiscoveredModel::from_id("gpt-5.2-codex")
        };
        assert_eq!(variant_label(&model, Some("xhigh")), "GPT-5.2 Codex Xhigh");
        assert_eq!(variant_label(&model, None), "GPT-5.2 Codex");
    }

    #[test]
    fn variant_label_falls_back_to_id() {
        let model = DiscoveredModel::from_id("grok-4.5");
        assert_eq!(variant_label(&model, None), "grok-4.5");
    }

    fn sample_agent() -> CodingAgent {
        ExecutorConfigs::from_defaults()
            .get_coding_agent(&ExecutorProfileId::new(BaseCodingAgent::ClaudeCode))
            .expect("bundled default profile for CLAUDE_CODE")
    }

    fn variant(key: &str, label: &str) -> DiscoveredVariant {
        DiscoveredVariant {
            key: key.to_string(),
            label: label.to_string(),
            description: None,
            model_id: key.to_lowercase(),
            effort: None,
            is_default: false,
            config: sample_agent(),
        }
    }

    fn model(id: &str, efforts: &[&str]) -> DiscoveredModel {
        DiscoveredModel {
            id: id.to_string(),
            display_name: None,
            description: None,
            effort_levels: efforts.iter().map(|e| e.to_string()).collect(),
            default_effort: None,
            is_default: false,
        }
    }

    // -----------------------------------------------------------------------
    // expand_variants is the choke point every agent's parser feeds into, so
    // it enforces the invariants that protect the rest of VK.
    // -----------------------------------------------------------------------

    #[test]
    fn expands_the_effort_cross_product() {
        let agent = sample_agent();
        let variants = expand_variants(&agent, &[model("opus", &["low", "high"])]);
        assert_eq!(
            variants.iter().map(|v| v.key.as_str()).collect::<Vec<_>>(),
            ["OPUS_LOW", "OPUS_HIGH"]
        );
    }

    #[test]
    fn models_with_unusable_ids_are_skipped_not_expanded() {
        // A blank or punctuation-only id normalises to an empty variant key,
        // which would be unselectable and would collide with the next one. Only
        // reachable if an agent's parser regresses, which is exactly when the
        // guard matters.
        let agent = sample_agent();
        let variants = expand_variants(
            &agent,
            &[
                model("", &["high"]),
                model("   ", &[]),
                model("---", &[]),
                model("///", &[]),
                model("opus", &["high"]),
            ],
        );
        assert_eq!(
            variants.iter().map(|v| v.key.as_str()).collect::<Vec<_>>(),
            ["OPUS_HIGH"]
        );
        assert!(
            variants.iter().all(|v| !v.key.is_empty()),
            "an empty key would be an unselectable variant"
        );
    }

    #[test]
    fn a_model_that_normalises_to_default_cannot_shadow_it() {
        // DEFAULT is the one key VK's profile layer requires to exist. A
        // discovered variant taking it over would hijack the fallback config.
        let agent = sample_agent();
        let variants = expand_variants(&agent, &[model("default", &[])]);
        assert!(
            variants.iter().all(|v| v.key != "DEFAULT"),
            "got {:?}",
            variants.iter().map(|v| &v.key).collect::<Vec<_>>()
        );
    }

    #[test]
    fn keys_that_collide_after_normalisation_keep_the_first() {
        // `foo.bar` and `foo-bar` both normalise to FOO_BAR. Silently emitting
        // two variants with one key would make selection ambiguous.
        let agent = sample_agent();
        let variants = expand_variants(&agent, &[model("foo.bar", &[]), model("foo-bar", &[])]);
        assert_eq!(variants.len(), 1);
        assert_eq!(variants[0].model_id, "foo.bar", "first one wins");
    }

    #[test]
    fn duplicate_ids_produce_one_variant() {
        let agent = sample_agent();
        let variants = expand_variants(
            &agent,
            &[model("opus", &["high"]), model("opus", &["high"])],
        );
        assert_eq!(variants.len(), 1);
    }

    #[test]
    fn blank_effort_levels_degrade_to_a_single_variant() {
        // An agent that starts emitting `["", " "]` must still yield a usable
        // model rather than variants keyed `OPUS_` or no variants at all.
        let agent = sample_agent();
        let variants = expand_variants(&agent, &[model("opus", &["", "  "])]);
        assert_eq!(variants.len(), 1);
        assert_eq!(variants[0].key, "OPUS");
        assert_eq!(variants[0].effort, None);
    }

    #[test]
    fn effort_levels_are_trimmed_rather_than_baked_into_the_key() {
        let agent = sample_agent();
        let variants = expand_variants(&agent, &[model("opus", &[" high "])]);
        assert_eq!(variants[0].key, "OPUS_HIGH");
        assert_eq!(variants[0].effort.as_deref(), Some("high"));
    }

    #[test]
    fn a_pathological_response_is_truncated_rather_than_flooding_the_ui() {
        // Guards against a provider returning thousands of models, or a parser
        // misreading prose as ids. Bounded degradation beats an unusable
        // selector and a megabyte of JSON on disk.
        let agent = sample_agent();
        let many: Vec<DiscoveredModel> = (0..MAX_VARIANTS_PER_AGENT + 50)
            .map(|i| model(&format!("model-{i}"), &[]))
            .collect();
        let variants = expand_variants(&agent, &many);
        assert_eq!(variants.len(), MAX_VARIANTS_PER_AGENT);
    }

    #[test]
    fn the_cap_counts_variants_not_models() {
        // 5 efforts each means the cap is reached well before the model count.
        let agent = sample_agent();
        let many: Vec<DiscoveredModel> = (0..MAX_VARIANTS_PER_AGENT)
            .map(|i| {
                model(
                    &format!("model-{i}"),
                    &["low", "medium", "high", "xhigh", "max"],
                )
            })
            .collect();
        let variants = expand_variants(&agent, &many);
        assert_eq!(variants.len(), MAX_VARIANTS_PER_AGENT);
    }

    #[test]
    fn a_very_long_id_still_produces_a_usable_key() {
        let agent = sample_agent();
        let long = "a-".repeat(300);
        let variants = expand_variants(&agent, &[model(&long, &[])]);
        assert_eq!(variants.len(), 1);
        assert_eq!(variants[0].key, canonical_variant_key(&variants[0].key));
    }

    #[test]
    fn non_ascii_ids_survive_normalisation_as_a_fixed_point() {
        // Model names have already picked up brackets and dots; assume anything.
        let agent = sample_agent();
        let variants = expand_variants(&agent, &[model("modèle-é", &[]), model("模型-1", &[])]);
        for variant in &variants {
            assert!(!variant.key.is_empty());
            assert_eq!(variant.key, canonical_variant_key(&variant.key));
        }
    }

    #[test]
    fn strip_ansi_removes_colour_without_touching_text() {
        assert_eq!(
            strip_ansi("\u{1b}[32manthropic/claude-sonnet-5\u{1b}[0m"),
            "anthropic/claude-sonnet-5"
        );
        // Multi-parameter and cursor-movement sequences.
        assert_eq!(strip_ansi("\u{1b}[1;31;40mred\u{1b}[2K"), "red");
        // Text containing a literal '[' must be left alone.
        assert_eq!(strip_ansi("opus[1m]"), "opus[1m]");
        assert_eq!(strip_ansi("plain"), "plain");
    }

    #[test]
    fn diff_reports_added_removed_and_unchanged_by_key() {
        let previous = [variant("OPUS_HIGH", "Opus High"), variant("HAIKU", "Haiku")];
        let next = [
            variant("OPUS_HIGH", "Opus High"),
            variant("FABLE_HIGH", "Fable High"),
        ];

        let diff = diff_variants(BaseCodingAgent::ClaudeCode, &previous, &next);
        assert_eq!(diff.added, ["Fable High"]);
        assert_eq!(diff.removed, ["Haiku"]);
        assert_eq!(diff.unchanged, 1);
        assert!(diff.probed);
        assert_eq!(diff.error, None);
    }

    #[test]
    fn diff_keys_on_the_variant_key_not_the_label() {
        // A relabelled model is not a new one: saved configs refer to the key, so
        // reporting it as added+removed would scare the user into thinking their
        // selection broke.
        let previous = [variant("OPUS_HIGH", "Opus High")];
        let next = [variant("OPUS_HIGH", "Opus (1M context) High")];

        let diff = diff_variants(BaseCodingAgent::ClaudeCode, &previous, &next);
        assert!(diff.added.is_empty());
        assert!(diff.removed.is_empty());
        assert_eq!(diff.unchanged, 1);
    }

    #[test]
    fn first_run_against_an_empty_previous_set_is_all_additions() {
        let next = [variant("OPUS_HIGH", "Opus High"), variant("HAIKU", "Haiku")];
        let diff = diff_variants(BaseCodingAgent::ClaudeCode, &[], &next);
        assert_eq!(diff.added, ["Haiku", "Opus High"], "labels are sorted");
        assert!(diff.removed.is_empty());
        assert_eq!(diff.unchanged, 0);
    }

    #[test]
    fn summary_totals_sum_across_agents_and_detect_a_noop() {
        let unchanged_only = build_summary(
            vec![AgentDiscoveryDiff {
                executor: BaseCodingAgent::ClaudeCode,
                added: Vec::new(),
                removed: Vec::new(),
                unchanged: 26,
                probed: true,
                error: None,
            }],
            None,
        );
        assert!(unchanged_only.is_noop);
        assert_eq!(unchanged_only.total_unchanged, 26);

        let changed = build_summary(
            vec![
                AgentDiscoveryDiff {
                    executor: BaseCodingAgent::ClaudeCode,
                    added: vec!["Fable High".to_string()],
                    removed: Vec::new(),
                    unchanged: 25,
                    probed: true,
                    error: None,
                },
                AgentDiscoveryDiff {
                    executor: BaseCodingAgent::Codex,
                    added: Vec::new(),
                    removed: vec!["GPT-5 Low".to_string()],
                    unchanged: 3,
                    probed: true,
                    error: None,
                },
            ],
            None,
        );
        assert!(!changed.is_noop);
        assert_eq!(changed.total_added, 1);
        assert_eq!(changed.total_removed, 1);
        assert_eq!(changed.total_unchanged, 28);
    }

    #[test]
    fn a_failed_probe_is_not_a_noop_free_pass() {
        // An agent that errored contributes no adds or removes, so a run where
        // every agent failed must still read as "nothing changed" rather than
        // claiming success.
        let summary = build_summary(
            vec![AgentDiscoveryDiff {
                executor: BaseCodingAgent::ClaudeCode,
                added: Vec::new(),
                removed: Vec::new(),
                unchanged: 0,
                probed: true,
                error: Some("timed out after 45s".to_string()),
            }],
            None,
        );
        assert!(summary.is_noop);
        assert!(summary.agents[0].error.is_some());
    }

    #[test]
    fn backup_filename_carries_a_sortable_timestamp_and_no_colons() {
        let when = chrono::DateTime::parse_from_rfc3339("2026-10-07T03:14:51Z")
            .unwrap()
            .with_timezone(&chrono::Utc);
        let backup = backup_path_for(std::path::Path::new("/data/vk/models_cache.json"), when);

        assert_eq!(
            backup,
            std::path::PathBuf::from("/data/vk/models_cache.20261007T031451Z.json")
        );
        // Colons are illegal in Windows filenames.
        assert!(!backup.to_string_lossy().contains(':'));
        // Stays beside the original, so reverting is a rename in place.
        assert_eq!(backup.parent(), Some(std::path::Path::new("/data/vk")));
    }

    #[test]
    fn applying_an_unknown_run_is_rejected_without_touching_disk() {
        // Serialised through one test because PENDING is process-wide.
        assert!(!discard_pending("nonexistent"), "nothing is pending yet");

        let summary = build_summary(Vec::new(), None);
        let run_id = summary.run_id.clone();
        *PENDING.write().unwrap() = Some(PendingRun {
            id: run_id.clone(),
            cache: CacheFile::default(),
            variants: HashMap::new(),
            summary,
        });

        assert!(matches!(
            apply_pending("some-other-run"),
            Err(DiscoveryApplyError::StaleRun)
        ));
        assert!(
            pending_summary().is_some(),
            "a rejected apply must leave the pending run intact"
        );

        assert!(discard_pending(&run_id));
        assert!(pending_summary().is_none());
        assert!(matches!(
            apply_pending(&run_id),
            Err(DiscoveryApplyError::NothingPending)
        ));
    }
}
