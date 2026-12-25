import { describe, expect, it } from 'vitest';
import { buildAgentPrompt, buildQueuedPrompt } from './promptMessage';

describe('buildAgentPrompt', () => {
  it('puts context before the user message', () => {
    expect(buildAgentPrompt('do it', ['ctx', null]).prompt).toBe(
      'ctx\n\ndo it'
    );
  });

  it('sends a slash command on its own', () => {
    const { prompt, isSlashCommand } = buildAgentPrompt(' /review ', ['ctx']);
    expect(prompt).toBe('/review');
    expect(isSlashCommand).toBe(true);
  });
});

describe('buildQueuedPrompt', () => {
  it('returns null when there is nothing to queue', () => {
    expect(buildQueuedPrompt('   ', { clickedMarkdown: null })).toBeNull();
  });

  it('queues context without a message', () => {
    expect(buildQueuedPrompt('', { reviewMarkdown: 'review' })).toBe('review');
  });

  it('queues the message with its context', () => {
    expect(
      buildQueuedPrompt('next', {
        clickedMarkdown: 'clicked',
        reviewMarkdown: 'review',
      })
    ).toBe('clicked\n\nreview\n\nnext');
  });
});
