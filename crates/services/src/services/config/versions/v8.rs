use std::collections::{BTreeMap, HashMap};

use anyhow::Error;
use executors::{executors::BaseCodingAgent, profile::ExecutorProfileId};
use serde::{Deserialize, Serialize};
use ts_rs::TS;
pub use v7::{
    EditorConfig, EditorType, GitHubConfig, NotificationConfig, ShowcaseState, SoundFile,
    ThemeMode, UiLanguage,
};

use crate::services::config::versions::v7;

fn default_git_branch_prefix() -> String {
    "lr".to_string()
}

fn default_pr_auto_description_enabled() -> bool {
    true
}

fn default_commit_reminder_enabled() -> bool {
    true
}

fn default_use_editor() -> bool {
    true
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, TS, PartialEq, Eq)]
pub enum SendMessageShortcut {
    #[default]
    ModifierEnter,
    Enter,
}

#[derive(Clone, Debug, Serialize, Deserialize, TS)]
pub struct Config {
    pub config_version: String,
    pub theme: ThemeMode,
    pub executor_profile: ExecutorProfileId,
    pub disclaimer_acknowledged: bool,
    pub onboarding_acknowledged: bool,
    pub notifications: NotificationConfig,
    pub editor: EditorConfig,
    /// Whether the UI offers to open projects, attempts and files in an
    /// external editor (`editor`). When false, every "Open in editor/IDE"
    /// button and menu item is hidden.
    #[serde(default = "default_use_editor")]
    pub use_editor: bool,
    pub github: GitHubConfig,
    pub workspace_dir: Option<String>,
    pub last_app_version: Option<String>,
    #[serde(default)]
    pub language: UiLanguage,
    #[serde(default = "default_git_branch_prefix")]
    pub git_branch_prefix: String,
    #[serde(default)]
    pub showcases: ShowcaseState,
    #[serde(default = "default_pr_auto_description_enabled")]
    pub pr_auto_description_enabled: bool,
    #[serde(default)]
    pub pr_auto_description_prompt: Option<String>,
    // Keep directory globs out of the doc comment below. ts-rs copies doc comments
    // verbatim into `shared/types.ts`, where a glob ending in a star followed by a
    // slash closes the generated block comment and leaves the whole file
    // syntactically invalid — breaking `generate-types:check` and `tsc`. A plain
    // `//` comment like this one is not copied, so warnings belong here.
    /// DOA: opts into the Workspaces beta UI (the `ui-new` directories under `frontend/src`), which is
    /// deprecated-on-arrival. We ship the classic projects + Kanban UI; this stays
    /// false by default and the beta UI is not maintained. Kept for config
    /// compatibility — see the "UI direction" section in the root AGENTS.md.
    #[serde(default)]
    pub beta_workspaces: bool,
    /// Vestigial: tracked whether the Workspaces beta invitation had been shown.
    /// That invitation has been removed — nothing reads this any more. Kept only so
    /// existing config files continue to deserialize.
    #[serde(default)]
    pub beta_workspaces_invitation_sent: bool,
    #[serde(default = "default_commit_reminder_enabled")]
    pub commit_reminder_enabled: bool,
    #[serde(default)]
    pub commit_reminder_prompt: Option<String>,
    #[serde(default)]
    pub send_message_shortcut: SendMessageShortcut,
    /// Instructions given to every agent. `None` means LR's built-in default,
    /// `DEFAULT_LR_SYSTEM_PROMPT`; an empty string turns them off.
    // Was `vk_system_prompt`; the alias keeps a prompt saved under that name.
    #[serde(default, alias = "vk_system_prompt")]
    pub lr_system_prompt: Option<String>,
    /// Instructions for one agent, shared by all of its variants.
    #[serde(default)]
    pub agent_prompts: HashMap<BaseCodingAgent, String>,
    /// Looptags (`docs/design/looptags.md`), experimental. Off: no hooks fire
    /// and agents don't get the looptag tools.
    #[serde(default)]
    pub looptags_enabled: bool,
    /// What each looptag model alias (`cheap`, `normal`, `strong`) runs on.
    /// An alias missing here is unmapped; one whose profile no longer exists
    /// is broken.
    #[serde(default)]
    pub model_aliases: BTreeMap<String, ExecutorProfileId>,
}

impl Config {
    fn from_v7_config(old_config: v7::Config) -> Self {
        Self {
            config_version: "v8".to_string(),
            theme: old_config.theme,
            executor_profile: old_config.executor_profile,
            disclaimer_acknowledged: old_config.disclaimer_acknowledged,
            onboarding_acknowledged: old_config.onboarding_acknowledged,
            notifications: old_config.notifications,
            editor: old_config.editor,
            use_editor: true,
            github: old_config.github,
            workspace_dir: old_config.workspace_dir,
            last_app_version: old_config.last_app_version,
            language: old_config.language,
            git_branch_prefix: old_config.git_branch_prefix,
            showcases: old_config.showcases,
            pr_auto_description_enabled: true,
            pr_auto_description_prompt: None,
            beta_workspaces: false,
            beta_workspaces_invitation_sent: false,
            commit_reminder_enabled: true,
            commit_reminder_prompt: None,
            send_message_shortcut: SendMessageShortcut::default(),
            lr_system_prompt: None,
            agent_prompts: HashMap::new(),
            looptags_enabled: false,
            model_aliases: BTreeMap::new(),
        }
    }

    pub fn from_previous_version(raw_config: &str) -> Result<Self, Error> {
        let old_config = v7::Config::from(raw_config.to_string());
        Ok(Self::from_v7_config(old_config))
    }
}

impl From<String> for Config {
    fn from(raw_config: String) -> Self {
        if let Ok(config) = serde_json::from_str::<Config>(&raw_config)
            && config.config_version == "v8"
        {
            return config;
        }

        match Self::from_previous_version(&raw_config) {
            Ok(config) => {
                tracing::info!("Config upgraded to v8");
                config
            }
            Err(e) => {
                tracing::warn!("Config migration failed: {}, using default", e);
                Self::default()
            }
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            config_version: "v8".to_string(),
            theme: ThemeMode::System,
            executor_profile: ExecutorProfileId::new(BaseCodingAgent::ClaudeCode),
            disclaimer_acknowledged: false,
            onboarding_acknowledged: false,
            notifications: NotificationConfig::default(),
            editor: EditorConfig::default(),
            use_editor: default_use_editor(),
            github: GitHubConfig::default(),
            workspace_dir: None,
            last_app_version: None,
            language: UiLanguage::default(),
            git_branch_prefix: default_git_branch_prefix(),
            showcases: ShowcaseState::default(),
            pr_auto_description_enabled: true,
            pr_auto_description_prompt: None,
            beta_workspaces: false,
            beta_workspaces_invitation_sent: false,
            commit_reminder_enabled: true,
            commit_reminder_prompt: None,
            send_message_shortcut: SendMessageShortcut::default(),
            lr_system_prompt: None,
            agent_prompts: HashMap::new(),
            looptags_enabled: false,
            model_aliases: BTreeMap::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_system_prompt_saved_as_vk_system_prompt_is_kept() {
        let mut saved = serde_json::to_value(Config::default()).unwrap();
        let obj = saved.as_object_mut().unwrap();
        obj.remove("lr_system_prompt");
        obj.insert("vk_system_prompt".into(), "Mine".into());

        let config = Config::from(saved.to_string());

        assert_eq!(config.lr_system_prompt.as_deref(), Some("Mine"));
        let resaved = serde_json::to_value(&config).unwrap();
        assert_eq!(resaved["lr_system_prompt"], "Mine");
        assert!(resaved.get("vk_system_prompt").is_none());
    }

    #[test]
    fn use_editor_defaults_to_true_when_missing_from_saved_config() {
        let mut saved = serde_json::to_value(Config::default()).unwrap();
        saved.as_object_mut().unwrap().remove("use_editor");

        let config = Config::from(saved.to_string());

        assert_eq!(config.config_version, "v8");
        assert!(config.use_editor);
    }

    #[test]
    fn use_editor_false_survives_a_round_trip() {
        let config = Config {
            use_editor: false,
            ..Config::default()
        };

        let reloaded = Config::from(serde_json::to_string(&config).unwrap());

        assert!(!reloaded.use_editor);
    }
}
