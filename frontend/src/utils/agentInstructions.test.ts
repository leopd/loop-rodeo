import { describe, expect, it } from 'vitest';
import { DEFAULT_VK_SYSTEM_PROMPT } from 'shared/types';
import {
  agentPromptsForSaving,
  vkPromptForEditing,
  vkPromptForSaving,
} from './agentInstructions';

describe('VK system prompt', () => {
  it('edits the default when none is saved', () => {
    expect(vkPromptForEditing(null)).toBe(DEFAULT_VK_SYSTEM_PROMPT);
    expect(vkPromptForEditing('Mine')).toBe('Mine');
    expect(vkPromptForEditing('')).toBe('');
  });

  it('saves the default, even re-typed with trailing space, as unset', () => {
    expect(vkPromptForSaving(DEFAULT_VK_SYSTEM_PROMPT)).toBeNull();
    expect(vkPromptForSaving(`${DEFAULT_VK_SYSTEM_PROMPT}\n`)).toBeNull();
  });

  it('saves edits, and empty text to turn the instructions off', () => {
    expect(vkPromptForSaving('Mine')).toBe('Mine');
    expect(vkPromptForSaving('')).toBe('');
  });
});

describe('agentPromptsForSaving', () => {
  it('drops blank prompts', () => {
    expect(
      agentPromptsForSaving({ CLAUDE_CODE: 'Be brief', AMP: '  \n', CODEX: '' })
    ).toEqual({ CLAUDE_CODE: 'Be brief' });
  });
});
