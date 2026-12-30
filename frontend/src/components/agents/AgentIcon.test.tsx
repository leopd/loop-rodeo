import { describe, expect, it } from 'vitest';
import { BaseCodingAgent } from 'shared/types';
import { getAgentName } from './AgentIcon';

describe('getAgentName', () => {
  it('names every agent', () => {
    for (const agent of Object.values(BaseCodingAgent)) {
      expect(getAgentName(agent), agent).toBeTruthy();
    }
  });

  it('names Antigravity', () => {
    expect(getAgentName(BaseCodingAgent.ANTIGRAVITY)).toBe('Antigravity');
  });

  it('falls back to "Agent" without an agent', () => {
    expect(getAgentName(null)).toBe('Agent');
  });
});
