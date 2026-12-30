# Agent instructions: prompt layers and how they reach the agent

LR gives coding agents standing instructions on top of each task's prompt.
This note records how they are put together and delivered, and why.

## The layers

Combined in this order, each under its own heading so the agent can tell
them apart. Later layers are more specific and win on conflicts.

| Layer | Stored in | Edited in |
|---|---|---|
| LR system prompt | `Config::lr_system_prompt`. `None` means the built-in `DEFAULT_LR_SYSTEM_PROMPT`; `""` turns it off | Settings → Agents → Agent Instructions |
| Project prompt | `projects.agent_prompt` | Project settings |
| Agent prompt | `Config::agent_prompts`, one per agent, shared by all of its variants | Settings → Agents → Agent Instructions |

The task's own prompt (title + description) is not a layer: it stays the
user message.

The default LR system prompt describes LR's own tools, for example
`set_status_summary`. A user who edits it keeps their text and stops
receiving changes to the default. The settings UI shows "Modified" with a
reset. Text equal to the default is saved as `None` so it keeps following
the default.

`{{variables}}` are filled in at every launch. The list lives in
`PROMPT_VARIABLES` (`crates/services/src/services/agent_prompt.rs`), is
exported to `shared/types.ts`, and is documented under every prompt box.
Unknown names are sent as written and flagged in the editor.

## Delivery

Composition happens in `LocalContainerService::agent_system_prompt`. It runs
for every coding-agent launch and its result goes in `ExecutionEnv::system_prompt`.
From there:

- **Agents with a system-prompt option** return `true` from
  `StandardCodingAgentExecutor::delivers_system_prompt` and add it on every
  launch, follow-ups included. Today that is Claude Code
  (`--append-system-prompt`) and Antigravity (`_meta.antigravity.systemPrompt.append`
  on ACP `session/new` and `session/load`; measured with agy 1.6.5, the text
  given to `session/load` replaces the session's earlier one rather than adding
  to it). The system prompt is not stored in the resumed conversation, so this
  is not repeated history, and edits take effect on the next follow-up.
- **Every other agent** gets it in front of the first message of a session
  (`ExecutionEnv::first_message`, applied by `CodingAgentInitialRequest` and by
  `ReviewRequest` when it starts a fresh session). Follow-ups don't get it
  again, so edits only reach new sessions, and the agent may lose it when it
  compacts its context. It shows up in the conversation as part of the first
  message; that is accepted.

To move an agent to native delivery, find the CLI flag that *appends* to its
system prompt (not one that replaces it), add it in that executor's spawn and
follow-up paths, and return `true` from `delivers_system_prompt`.
`executors::tests::only_claude_code_and_antigravity_deliver_the_system_prompt_themselves`
has to be updated with it.

Not yet checked: Cursor's real CLI. On the machine this was built on,
`cursor-agent` had been replaced by a symlink to Grok's `agent-host`, which has
a `--rules` flag ("Extra rules to append to the system prompt"). Whether the
actual Cursor CLI has an equivalent is unverified, so Cursor uses the
first-message fallback.

## Migration from per-variant `append_prompt`

Agent prompts used to be an `append_prompt` field on every variant, appended
to every message. At startup, `migrate_variant_prompts` takes them out of the
user's `profiles.json`, after copying it to `profiles.json.pre-agent-prompt`.
For each agent it removes duplicates (after trimming), puts the default
variant's prompt first, concatenates the distinct texts into
`Config::agent_prompts`, saves the config, and only then writes the stripped
profiles. The merge skips text already present, so running it twice changes
nothing. The log records which variants each prompt came from.
