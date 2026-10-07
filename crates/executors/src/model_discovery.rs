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
    sync::{LazyLock, RwLock},
    time::Duration,
};

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::{
    executors::{BaseCodingAgent, CodingAgent, DiscoveredModel, StandardCodingAgentExecutor},
    profile::{ExecutorConfigs, ExecutorProfileId, canonical_variant_key},
};

/// Per-agent budget for a discovery probe. Agents are probed concurrently, so
/// this bounds the whole pass, not the sum. Generous because a cold `npx` fetch
/// of the pinned CLI can dominate the first run.
const PROBE_TIMEOUT: Duration = Duration::from_secs(45);

/// How long a cached discovery result is trusted before re-probing.
const CACHE_TTL: Duration = Duration::from_secs(24 * 60 * 60);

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

/// Expand discovered models into profile variants via the agent's own
/// `config_for_model` mapping.
///
/// Models that expose effort levels produce one variant per level; models that
/// don't produce a single variant. Combinations the agent rejects are skipped.
pub fn expand_variants(agent: &CodingAgent, models: &[DiscoveredModel]) -> Vec<DiscoveredVariant> {
    let mut variants = Vec::new();
    let mut seen = HashSet::new();

    for model in models {
        let efforts: Vec<Option<&str>> = if model.effort_levels.is_empty() {
            vec![None]
        } else {
            model
                .effort_levels
                .iter()
                .map(|effort| Some(effort.as_str()))
                .collect()
        };

        for effort in efforts {
            let Some(config) = agent.config_for_model(model, effort) else {
                continue;
            };
            let key = variant_key(&model.id, effort);
            // A discovered key must never shadow DEFAULT or a duplicate.
            if key == "DEFAULT" || !seen.insert(key.clone()) {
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

#[derive(Debug, Default, Serialize, Deserialize)]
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

fn save_cache(cache: &CacheFile) {
    let path = workspace_utils::assets::models_cache_path();
    match serde_json::to_string_pretty(cache) {
        Ok(content) => {
            if let Err(e) = std::fs::write(&path, content) {
                tracing::warn!("Failed to write model discovery cache: {e}");
            }
        }
        Err(e) => tracing::warn!("Failed to serialize model discovery cache: {e}"),
    }
}

/// A cache entry is reusable when it matches the current agent config, is within
/// the TTL, and was produced while authenticated.
///
/// The authentication condition matters: Codex's `model/list` answers when
/// logged out, but serves the CLI's baked-in fallback rather than the live list.
/// Caching that for a day would leave a user staring at a stale list right after
/// logging in.
fn entry_is_fresh(entry: &CacheEntry, config_key: &str) -> bool {
    entry.config_key == config_key
        && entry.authenticated
        && now_secs().saturating_sub(entry.fetched_at) < CACHE_TTL.as_secs()
}

// ---------------------------------------------------------------------------
// Discovery pass
// ---------------------------------------------------------------------------

fn config_key(agent: &CodingAgent) -> String {
    serde_json::to_string(agent).unwrap_or_default()
}

/// Probe one agent, preferring a fresh cache entry unless `force` is set.
async fn discover_one(
    executor: BaseCodingAgent,
    agent: &CodingAgent,
    cache: &CacheFile,
    force: bool,
) -> Option<(Vec<DiscoveredModel>, bool, bool)> {
    let key = config_key(agent);
    let cache_key = executor.to_string();

    if !force
        && let Some(entry) = cache.entries.get(&cache_key)
        && entry_is_fresh(entry, &key)
    {
        tracing::debug!("Using cached model list for {executor}");
        // `false` = nothing new to persist.
        return Some((entry.models.clone(), entry.authenticated, false));
    }

    match tokio::time::timeout(PROBE_TIMEOUT, agent.discover_models()).await {
        Ok(Ok(Some(discovery))) => {
            tracing::info!(
                "Discovered {} models for {executor} (authenticated: {})",
                discovery.models.len(),
                discovery.authenticated
            );
            Some((discovery.models, discovery.authenticated, true))
        }
        Ok(Ok(None)) => {
            tracing::debug!("{executor} does not support model discovery");
            None
        }
        Ok(Err(e)) => {
            tracing::warn!("Model discovery failed for {executor}: {e}");
            // Fall back to a stale cache entry rather than losing the list.
            cache
                .entries
                .get(&cache_key)
                .map(|entry| (entry.models.clone(), entry.authenticated, false))
        }
        Err(_) => {
            tracing::warn!("Model discovery timed out for {executor}");
            cache
                .entries
                .get(&cache_key)
                .map(|entry| (entry.models.clone(), entry.authenticated, false))
        }
    }
}

/// Run discovery across every installed agent and merge the results into the
/// profile cache.
///
/// Agents reporting `AvailabilityInfo::NotFound` are skipped so we never pay a
/// cold `npx` fetch for an agent the user doesn't have.
pub async fn refresh_all(force: bool) {
    let profiles = ExecutorConfigs::get_cached();
    let cache = load_cache();

    let mut probes = Vec::new();
    for &executor in profiles.executors.keys() {
        let Some(agent) = profiles.get_coding_agent(&ExecutorProfileId::new(executor)) else {
            continue;
        };
        if !agent.get_availability_info().is_available() {
            tracing::debug!("Skipping model discovery for unavailable agent {executor}");
            continue;
        }
        let cache = &cache;
        probes.push(async move {
            let result = discover_one(executor, &agent, cache, force).await;
            (executor, agent, result)
        });
    }

    let results = futures::future::join_all(probes).await;

    let mut updated_cache = cache;
    let mut cache_dirty = false;

    for (executor, agent, result) in results {
        let Some((models, authenticated, is_fresh_probe)) = result else {
            continue;
        };

        let variants = expand_variants(&agent, &models);
        if variants.is_empty() {
            tracing::debug!("No usable variants synthesized for {executor}");
            continue;
        }
        tracing::info!(
            "Synthesized {} model variants for {executor}",
            variants.len()
        );
        store(executor, variants.clone());
        ExecutorConfigs::apply_discovered(executor, &variants);

        if is_fresh_probe {
            updated_cache.entries.insert(
                executor.to_string(),
                CacheEntry {
                    config_key: config_key(&agent),
                    fetched_at: now_secs(),
                    authenticated,
                    models,
                },
            );
            cache_dirty = true;
        }
    }

    if cache_dirty {
        updated_cache.version = CACHE_VERSION;
        save_cache(&updated_cache);
    }
}

/// Load cached results synchronously, then refresh in the background.
///
/// Called once at startup. The synchronous half means the fresh list is already
/// present at t=0 on every launch after the first; the background half keeps it
/// current without delaying boot.
pub fn init_on_startup() {
    apply_cached();
    tokio::spawn(async {
        refresh_all(false).await;
    });
}

/// Apply whatever is already on disk, without probing.
fn apply_cached() {
    let cache = load_cache();
    if cache.entries.is_empty() {
        return;
    }
    let profiles = ExecutorConfigs::get_cached();
    for (executor_key, entry) in &cache.entries {
        let Ok(executor) = executor_key.parse::<BaseCodingAgent>() else {
            continue;
        };
        let Some(agent) = profiles.get_coding_agent(&ExecutorProfileId::new(executor)) else {
            continue;
        };
        let variants = expand_variants(&agent, &entry.models);
        if variants.is_empty() {
            continue;
        }
        store(executor, variants.clone());
        ExecutorConfigs::apply_discovered(executor, &variants);
    }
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

    #[test]
    fn stale_or_unauthenticated_cache_entries_are_not_fresh() {
        let fresh = CacheEntry {
            config_key: "k".to_string(),
            fetched_at: now_secs(),
            authenticated: true,
            models: vec![],
        };
        assert!(entry_is_fresh(&fresh, "k"));

        // Different agent config -> different model availability.
        assert!(!entry_is_fresh(&fresh, "other"));

        let unauthenticated = CacheEntry {
            authenticated: false,
            ..fresh.clone()
        };
        assert!(!entry_is_fresh(&unauthenticated, "k"));

        let expired = CacheEntry {
            fetched_at: now_secs() - CACHE_TTL.as_secs() - 1,
            ..fresh.clone()
        };
        assert!(!entry_is_fresh(&expired, "k"));
    }
}
