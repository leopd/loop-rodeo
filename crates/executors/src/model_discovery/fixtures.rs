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
