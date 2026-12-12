import { DEFAULT_VK_SYSTEM_PROMPT } from 'shared/types';
import type { BaseCodingAgent, Config } from 'shared/types';

export type AgentPrompts = Config['agent_prompts'];

/** The text to edit: an unset VK system prompt means the built-in default. */
export function vkPromptForEditing(saved: string | null): string {
  return saved ?? DEFAULT_VK_SYSTEM_PROMPT;
}

/**
 * The value to save. Text equal to the default is stored as unset, so the
 * user keeps receiving changes to the default until they really edit it.
 * Empty text is kept: it turns the VK instructions off.
 */
export function vkPromptForSaving(text: string): string | null {
  return text.trim() === DEFAULT_VK_SYSTEM_PROMPT.trim() ? null : text;
}

/** Drop blank prompts so an agent with none has no entry at all. */
export function agentPromptsForSaving(drafts: AgentPrompts): AgentPrompts {
  const saved: AgentPrompts = {};
  for (const [agent, text] of Object.entries(drafts)) {
    if (text?.trim()) saved[agent as BaseCodingAgent] = text;
  }
  return saved;
}
