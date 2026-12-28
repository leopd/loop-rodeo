import { describe, expect, it } from 'vitest';
import { DEFAULT_LR_SYSTEM_PROMPT } from 'shared/types';
import {
  agentPromptsForSaving,
  lrPromptForEditing,
  lrPromptForSaving,
} from './agentInstructions';

describe('LR system prompt', () => {
  it('edits the default when none is saved', () => {
    expect(lrPromptForEditing(null)).toBe(DEFAULT_LR_SYSTEM_PROMPT);
    expect(lrPromptForEditing('Mine')).toBe('Mine');
    expect(lrPromptForEditing('')).toBe('');
  });

  it('saves the default, even re-typed with trailing space, as unset', () => {
    expect(lrPromptForSaving(DEFAULT_LR_SYSTEM_PROMPT)).toBeNull();
    expect(lrPromptForSaving(`${DEFAULT_LR_SYSTEM_PROMPT}\n`)).toBeNull();
  });

  it('saves edits, and empty text to turn the instructions off', () => {
    expect(lrPromptForSaving('Mine')).toBe('Mine');
    expect(lrPromptForSaving('')).toBe('');
  });
});

describe('agentPromptsForSaving', () => {
  it('drops blank prompts', () => {
    expect(
      agentPromptsForSaving({ CLAUDE_CODE: 'Be brief', AMP: '  \n', CODEX: '' })
    ).toEqual({ CLAUDE_CODE: 'Be brief' });
  });
});
