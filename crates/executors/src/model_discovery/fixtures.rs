//! Agent responses captured from real CLIs, for tests.
//!
//! Every constant here is **verbatim output from a live probe**, trimmed only to
//! the payload under test and (where noted) to fewer entries. They are the
//! regression baseline for parsers whose input we do not control: when an agent
//! changes shape, the fix is to add a new fixture beside the old one rather than
//! edit the old one, so we keep evidence of what each release actually emitted.
//!
//! Provenance is recorded per fixture: pinned CLI version and capture date.
//! Without that, a failing parser test can't be told apart from a stale fixture.

/// `claude@2.1.219`, captured 2026-10-07 on an OAuth-only install (no
/// `ANTHROPIC_API_KEY`), answering `{"subtype":"list_models"}` on the
/// stream-json control channel. Trimmed to 4 of 7 entries, keeping one of each
/// interesting shape: the `default` sentinel, a plain alias, an effort-less
/// model (Haiku), and a `disabled` entry gated behind a newer CLI.
pub const CLAUDE_LIST_MODELS_2_1_219: &str = r#"{
  "models": [
    {
      "value": "default",
      "resolvedModel": "claude-opus-5[1m]",
      "displayName": "Default (recommended)",
      "description": "Use the default model (currently Opus 5 (1M context)) · $5/$25 per Mtok",
      "supportsEffort": true,
      "supportedEffortLevels": ["low", "medium", "high", "xhigh", "max"],
      "supportsAdaptiveThinking": true,
      "supportsFastMode": true,
      "supportsAutoMode": true
    },
    {
      "value": "opus[1m]",
      "resolvedModel": "claude-opus-5[1m]",
      "displayName": "Opus (1M context)",
      "description": "Opus 5 with 1M context · Best for everyday, complex tasks · $5/$25 per Mtok",
      "supportsEffort": true,
      "supportedEffortLevels": ["low", "medium", "high", "xhigh", "max"],
      "supportsAdaptiveThinking": true,
      "supportsFastMode": true,
      "supportsAutoMode": true
    },
    {
      "value": "haiku",
      "resolvedModel": "claude-haiku-4-5-20251001",
      "displayName": "Haiku",
      "description": "Haiku 4.5 · Fastest for quick answers · $1/$5 per Mtok"
    },
    {
      "value": "cc-update-required-1",
      "resolvedModel": "cc-update-required-1",
      "displayName": "Fable 5.1 (disabled)",
      "description": "Update to 2.1.255+ to use Fable 5.1",
      "supportsEffort": true,
      "supportedEffortLevels": ["low", "medium", "high", "xhigh", "max"],
      "supportsAdaptiveThinking": true,
      "supportsAutoMode": true,
      "disabled": true
    }
  ]
}"#;

/// `claude@2.1.311`, captured 2026-11-14 on the same OAuth-only install as
/// `CLAUDE_LIST_MODELS_2_1_219`, so the diff between the two is purely the CLI
/// bump. Verbatim, all 6 entries. What moved in 92 versions:
///
/// - Aliases resolve to newer models — `opus` → `claude-opus-5-5` (was
///   `claude-opus-5`), `haiku` → `claude-haiku-5-5` (was `claude-haiku-4-5-…`).
///   The alias table lives in the CLI, so the pin decides what an alias runs.
/// - Haiku grew effort support; on 2.1.219 it reported none.
/// - The `opus[1m]` entry is gone, so the `OPUS_1_M_*` variants it generated
///   disappear from discovery after the bump.
/// - New boolean `supportsThinkingOff`, which we ignore.
/// - The `cc-update-required-1` entry *survives the bump unchanged*, still
///   asking for "2.1.255+" on a CLI well past that. Verified identical on
///   2.1.325. So a `disabled` entry does not reliably mean "our pin is behind" —
///   it can also be an account the model isn't enabled for, with a misleading
///   message. Don't bump a pin on the strength of this flag alone.
pub const CLAUDE_LIST_MODELS_2_1_311: &str = r#"{
  "models": [
    {
      "value": "default",
      "resolvedModel": "claude-opus-5-5",
      "displayName": "Default (recommended)",
      "description": "Use the default model (currently Opus 5.5) · $4/$20 per Mtok",
      "supportsEffort": true,
      "supportedEffortLevels": ["low", "medium", "high", "xhigh", "max"],
      "supportsAdaptiveThinking": true,
      "supportsFastMode": true,
      "supportsAutoMode": true,
      "supportsThinkingOff": false
    },
    {
      "value": "opus",
      "resolvedModel": "claude-opus-5-5",
      "displayName": "Opus",
      "description": "Opus 5.5 · Best for everyday, complex tasks · $4/$20 per Mtok",
      "supportsEffort": true,
      "supportedEffortLevels": ["low", "medium", "high", "xhigh", "max"],
      "supportsAdaptiveThinking": true,
      "supportsFastMode": true,
      "supportsAutoMode": true,
      "supportsThinkingOff": false
    },
    {
      "value": "claude-fable-5[1m]",
      "resolvedModel": "claude-fable-5",
      "displayName": "Fable",
      "description": "Fable 5 · Most capable for your hardest and longest-running tasks",
      "supportsEffort": true,
      "supportedEffortLevels": ["low", "medium", "high", "xhigh", "max"],
      "supportsAdaptiveThinking": true,
      "supportsAutoMode": true,
      "supportsThinkingOff": false
    },
    {
      "value": "sonnet",
      "resolvedModel": "claude-sonnet-5-5",
      "displayName": "Sonnet",
      "description": "Sonnet 5.5 · Efficient for routine tasks · $2/$10 per Mtok",
      "supportsEffort": true,
      "supportedEffortLevels": ["low", "medium", "high", "xhigh", "max"],
      "supportsAdaptiveThinking": true,
      "supportsAutoMode": true,
      "supportsThinkingOff": false
    },
    {
      "value": "haiku",
      "resolvedModel": "claude-haiku-5-5",
      "displayName": "Haiku",
      "description": "Haiku 5.5 · Fastest for quick answers · $0.10/$0.50 per Mtok ($0.50/$2.50 for prompts over 100k)",
      "supportsEffort": true,
      "supportedEffortLevels": ["low", "medium", "high", "xhigh", "max"],
      "supportsAdaptiveThinking": true,
      "supportsAutoMode": true,
      "supportsThinkingOff": false
    },
    {
      "value": "cc-update-required-1",
      "resolvedModel": "cc-update-required-1",
      "displayName": "Fable 5.1 (disabled)",
      "description": "Update to 2.1.255+ to use Fable 5.1",
      "supportsEffort": true,
      "supportedEffortLevels": ["low", "medium", "high", "xhigh", "max"],
      "supportsAdaptiveThinking": true,
      "supportsAutoMode": true,
      "supportsThinkingOff": true,
      "disabled": true
    }
  ]
}"#;

/// `@openai/codex@0.86.0` `app-server`, captured 2026-10-07, the `result` of a
/// `model/list` JSON-RPC request. Trimmed to 3 of 4 entries. Note
/// `gpt-5.1-codex-mini` offers only medium/high — per-model effort sets really
/// do differ, which is why effort is discovered rather than assumed.
pub const CODEX_MODEL_LIST_0_86_0: &str = r#"{
  "data": [
    {
      "id": "gpt-5.2-codex",
      "model": "gpt-5.2-codex",
      "displayName": "gpt-5.2-codex",
      "description": "Latest frontier agentic coding model.",
      "supportedReasoningEfforts": [
        { "reasoningEffort": "low", "description": "Fast responses with lighter reasoning" },
        { "reasoningEffort": "medium", "description": "Balances speed and reasoning depth for everyday tasks" },
        { "reasoningEffort": "high", "description": "Greater reasoning depth for complex problems" },
        { "reasoningEffort": "xhigh", "description": "Extra high reasoning depth for complex problems" }
      ],
      "defaultReasoningEffort": "medium",
      "isDefault": true
    },
    {
      "id": "gpt-5.1-codex-mini",
      "model": "gpt-5.1-codex-mini",
      "displayName": "gpt-5.1-codex-mini",
      "description": "Optimized for codex. Cheaper, faster, but less capable.",
      "supportedReasoningEfforts": [
        { "reasoningEffort": "medium", "description": "Dynamically adjusts reasoning based on the task" },
        { "reasoningEffort": "high", "description": "Maximizes reasoning depth for complex or ambiguous problems" }
      ],
      "defaultReasoningEffort": "medium",
      "isDefault": false
    },
    {
      "id": "gpt-5.2",
      "model": "gpt-5.2",
      "displayName": "gpt-5.2",
      "description": "Latest frontier model with improvements across knowledge, reasoning and coding",
      "supportedReasoningEfforts": [
        { "reasoningEffort": "low", "description": "Balances speed with some reasoning" },
        { "reasoningEffort": "medium", "description": "Provides a solid balance of reasoning depth and latency" },
        { "reasoningEffort": "high", "description": "Maximizes reasoning depth for complex or ambiguous problems" }
      ],
      "defaultReasoningEffort": "medium",
      "isDefault": false
    }
  ]
}"#;

/// `opencode models`, captured 2026-10-07. Bare `provider/model` lines, no
/// header and no labels. Trimmed to 6 of 24 lines.
pub const OPENCODE_MODELS: &str = "opencode/big-pickle
opencode/exo-free
opencode/ling-3.0-flash-fin-free
xai/grok-4.20-0309-non-reasoning
anthropic/claude-sonnet-5
github-copilot/gpt-5.2";

/// `cursor-agent --list-models`, captured 2026-10-07 **while logged in** —
/// previously unverified, since the account wasn't authenticated.
///
/// Two real quirks preserved verbatim and relied on by the tests:
/// - a prose header plus a blank line before the list;
/// - `grok-4.7-low-fast`'s label ends in two U+200B zero-width spaces, and
///   `Grok 4.7  Low` contains a double space where an effort suffix was
///   interpolated.
pub const CURSOR_LIST_MODELS_LOGGED_IN: &str = "Available models\n\nauto - Auto (default)\ngpt-5.3-codex-high - Codex 5.3 High\n\
     claude-opus-5-thinking-high - Claude Opus 5 1M Thinking\n\
     composer-2.5 - Composer 2.5\ngrok-4.7-low - Grok 4.7  Low\n\
     grok-4.7-low-fast - Grok 4.7  Low Fast\u{200b}\u{200b}\n";

/// `cursor-agent --list-models` while logged out, captured earlier. Exits zero,
/// so only the text distinguishes it.
pub const CURSOR_LIST_MODELS_LOGGED_OUT: &str = "Error: Authentication required. Run 'agent login', pass --api-key/--auth-token, \
     or set CURSOR_API_KEY/CURSOR_AUTH_TOKEN.";

/// `@openai/codex@0.180.0` `app-server`, captured 2026-12-25 while logged in
/// with ChatGPT, the `result` of a `model/list` request. Trimmed to 3 models.
/// 0.180 adds the `max`, `ultra` and `persistent` effort levels.
pub const CODEX_MODEL_LIST_0_180_0: &str = r##"{
  "data": [
    {
      "id": "gpt-6.3-astra",
      "model": "gpt-6.3-astra",
      "upgrade": null,
      "upgradeInfo": null,
      "availabilityNux": null,
      "displayName": "GPT-6.3-Astra",
      "description": "Our most capable and intuitive model.",
      "modelSpecialty": null,
      "hidden": false,
      "supportedReasoningEfforts": [
        {
          "reasoningEffort": "low",
          "description": "Fast responses with lighter reasoning"
        },
        {
          "reasoningEffort": "medium",
          "description": "Balances speed and reasoning depth for everyday tasks"
        },
        {
          "reasoningEffort": "high",
          "description": "Greater reasoning depth for complex problems"
        },
        {
          "reasoningEffort": "xhigh",
          "description": "Extra high reasoning depth for complex problems"
        },
        {
          "reasoningEffort": "max",
          "description": "Maximum reasoning depth for the hardest problems"
        },
        {
          "reasoningEffort": "ultra",
          "description": "Maximum reasoning with automatic task delegation"
        },
        {
          "reasoningEffort": "persistent",
          "description": "Keep working on long-running tasks"
        }
      ],
      "defaultReasoningEffort": "low",
      "inputModalities": [
        "text",
        "image",
        "audio"
      ],
      "supportsPersonality": false,
      "multiAgentVersion": "v2",
      "additionalSpeedTiers": [
        "fast"
      ],
      "serviceTiers": [
        {
          "id": "priority",
          "name": "Fast",
          "description": "2x speed, increased usage"
        }
      ],
      "defaultServiceTier": null,
      "availableAccessPrograms": {
        "cyber": [
          "standard"
        ],
        "daybreakAvailability": "unavailableForModel"
      },
      "isDefault": true
    },
    {
      "id": "gpt-6-luna",
      "model": "gpt-6-luna",
      "upgrade": null,
      "upgradeInfo": null,
      "availabilityNux": null,
      "displayName": "GPT-6-Luna",
      "description": "Fast and affordable model for easier tasks.",
      "modelSpecialty": null,
      "hidden": false,
      "supportedReasoningEfforts": [
        {
          "reasoningEffort": "low",
          "description": "Fast responses with lighter reasoning"
        },
        {
          "reasoningEffort": "medium",
          "description": "Balances speed and reasoning depth for everyday tasks"
        },
        {
          "reasoningEffort": "high",
          "description": "Greater reasoning depth for complex problems"
        },
        {
          "reasoningEffort": "xhigh",
          "description": "Extra high reasoning depth for complex problems"
        },
        {
          "reasoningEffort": "max",
          "description": "Maximum reasoning depth for the hardest problems"
        }
      ],
      "defaultReasoningEffort": "medium",
      "inputModalities": [
        "text",
        "image"
      ],
      "supportsPersonality": false,
      "multiAgentVersion": "v2",
      "additionalSpeedTiers": [
        "fast"
      ],
      "serviceTiers": [
        {
          "id": "priority",
          "name": "Fast",
          "description": "1.5x speed"
        }
      ],
      "defaultServiceTier": null,
      "availableAccessPrograms": {
        "cyber": [
          "standard"
        ],
        "daybreakAvailability": "enrollmentRequired"
      },
      "isDefault": false
    },
    {
      "id": "gpt-5.6-luna",
      "model": "gpt-5.6-luna",
      "upgrade": null,
      "upgradeInfo": null,
      "availabilityNux": null,
      "displayName": "GPT-5.6-Luna",
      "description": "Legacy fast model for simpler tasks.",
      "modelSpecialty": null,
      "hidden": false,
      "supportedReasoningEfforts": [
        {
          "reasoningEffort": "low",
          "description": "Fast responses with lighter reasoning"
        },
        {
          "reasoningEffort": "medium",
          "description": "Balances speed and reasoning depth for everyday tasks"
        },
        {
          "reasoningEffort": "high",
          "description": "Greater reasoning depth for complex problems"
        },
        {
          "reasoningEffort": "xhigh",
          "description": "Extra high reasoning depth for complex problems"
        },
        {
          "reasoningEffort": "max",
          "description": "Maximum reasoning depth for the hardest problems"
        }
      ],
      "defaultReasoningEffort": "medium",
      "inputModalities": [
        "text",
        "image"
      ],
      "supportsPersonality": false,
      "multiAgentVersion": "v1",
      "additionalSpeedTiers": [
        "fast"
      ],
      "serviceTiers": [
        {
          "id": "priority",
          "name": "Fast",
          "description": "1.5x speed, increased usage"
        }
      ],
      "defaultServiceTier": null,
      "availableAccessPrograms": {
        "cyber": [
          "standard"
        ],
        "daybreakAvailability": "enrollmentRequired"
      },
      "isDefault": false
    }
  ],
  "nextCursor": null
}"##;

/// `agy@1.6.5` `agy models`, captured 2026-12-29 while logged in (non-TTY,
/// `NO_COLOR=1`), with stderr folded onto the end the way `capture_listing`
/// returns it. Each model line is `<slug>\t<display name>`; stderr prints
/// `Fetching available models...`.
pub const ANTIGRAVITY_MODELS_1_6_5: &str = "\
gemini-4-neon-high\tGemini Neon (High)
gemini-4-neon-xhigh\tGemini Neon (XHigh)
gemini-4-neon-medium\tGemini Neon (Medium)
gemini-4-neon-low\tGemini Neon (Low)
gemini-4-carbon-medium\tGemini Carbon (Medium)
gemini-4-carbon-high\tGemini Carbon (High)
gemini-4-carbon-low\tGemini Carbon (Low)
gemini-helium-high\tGemini Helium (High)
gemini-helium-xhigh\tGemini Helium (XHigh)
gemini-helium-medium\tGemini Helium (Medium)
gemini-helium-low\tGemini Helium (Low)
gemini-4-hydrogen-high\tGemini Hydrogen (High)
gemini-4-hydrogen-xhigh\tGemini Hydrogen (XHigh)
gemini-4-hydrogen-medium\tGemini Hydrogen (Medium)
gemini-4-hydrogen-low\tGemini Hydrogen (Low)
gemini-pro-orchestrator-neon\tOrchestrator (Neon)
gemini-pro-orchestrator\tOrchestrator (Carbon)
claude-opus-5-5-low\tClaude Opus 5.5 (Low)
claude-opus-5-5-medium\tClaude Opus 5.5 (Medium)
claude-opus-5-5-high\tClaude Opus 5.5 (High)
claude-sonnet-5-5-low\tClaude Sonnet 5.5 (Low)
claude-sonnet-5-5-medium\tClaude Sonnet 5.5 (Medium)
claude-sonnet-5-5-high\tClaude Sonnet 5.5 (High)

Fetching available models...
";
