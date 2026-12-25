import { describe, it, expect } from 'vitest';
import { BaseCodingAgent, type DiscoveredModelInfo } from 'shared/types';
import { buildModelOptions, filterModelOptions } from '@/utils/modelOptions';

function discovered(
  overrides: Partial<DiscoveredModelInfo> & { variant: string }
): DiscoveredModelInfo {
  return {
    executor: BaseCodingAgent.CODEX,
    label: overrides.variant,
    description: null,
    model_id: 'model',
    effort: null,
    is_default: false,
    ...overrides,
  } as DiscoveredModelInfo;
}

describe('buildModelOptions', () => {
  it('prefers agent-supplied labels over the prettified variant key', () => {
    const options = buildModelOptions(
      ['GPT_5_2_CODEX_HIGH'],
      BaseCodingAgent.CODEX,
      [
        discovered({
          variant: 'GPT_5_2_CODEX_HIGH',
          label: 'gpt-5.2-codex High',
          description: 'Latest frontier agentic coding model.',
          model_id: 'gpt-5.2-codex',
        }),
      ]
    );

    expect(options).toHaveLength(1);
    expect(options[0].label).toBe('gpt-5.2-codex High');
    expect(options[0].description).toBe(
      'Latest frontier agentic coding model.'
    );
    expect(options[0].discovered).toBe(true);
  });

  it('falls back to the prettified key for static variants', () => {
    const options = buildModelOptions(
      ['OPUS_5_HIGH'],
      BaseCodingAgent.CLAUDE_CODE,
      []
    );
    expect(options[0].label).toBe('Opus 5 High');
    expect(options[0].discovered).toBe(false);
    expect(options[0].description).toBeNull();
  });

  it('joins consecutive numeric segments with a dot, as toPrettyCase does', () => {
    const options = buildModelOptions(
      ['OPUS_4_8_HIGH'],
      BaseCodingAgent.CLAUDE_CODE,
      []
    );
    expect(options[0].label).toBe('Opus 4.8 High');
  });

  it('ignores metadata belonging to a different executor', () => {
    const options = buildModelOptions(
      ['SOME_VARIANT'],
      BaseCodingAgent.CLAUDE_CODE,
      [discovered({ variant: 'SOME_VARIANT', executor: BaseCodingAgent.CODEX })]
    );
    expect(options[0].discovered).toBe(false);
  });

  it('sorts DEFAULT first and orders effort levels low to high', () => {
    const options = buildModelOptions(
      ['GROK_4_5_HIGH', 'GROK_4_5_LOW', 'DEFAULT', 'GROK_4_5_MEDIUM'],
      BaseCodingAgent.OPENCODE,
      []
    );
    expect(options.map((o) => o.variant)).toEqual([
      'DEFAULT',
      'GROK_4_5_LOW',
      'GROK_4_5_MEDIUM',
      'GROK_4_5_HIGH',
    ]);
  });

  it('extracts the provider prefix from grouped model ids', () => {
    const options = buildModelOptions(
      ['XAI_GROK_4_5', 'PLAIN'],
      BaseCodingAgent.OPENCODE,
      [
        discovered({
          variant: 'XAI_GROK_4_5',
          executor: BaseCodingAgent.OPENCODE,
          model_id: 'xai/grok-4.5',
        }),
        discovered({
          variant: 'PLAIN',
          executor: BaseCodingAgent.OPENCODE,
          model_id: 'composer-2',
        }),
      ]
    );
    const byVariant = Object.fromEntries(
      options.map((o) => [o.variant, o.provider])
    );
    expect(byVariant['XAI_GROK_4_5']).toBe('xai');
    expect(byVariant['PLAIN']).toBeNull();
  });

  it('does not mutate the caller’s variant array', () => {
    const variants = ['B_VARIANT', 'A_VARIANT'];
    buildModelOptions(variants, BaseCodingAgent.CODEX, []);
    expect(variants).toEqual(['B_VARIANT', 'A_VARIANT']);
  });
});

describe('filterModelOptions', () => {
  const options = buildModelOptions(
    ['GPT_5_2_CODEX_HIGH', 'XAI_GROK_4_5', 'OPUS_5_LOW'],
    BaseCodingAgent.OPENCODE,
    [
      discovered({
        variant: 'GPT_5_2_CODEX_HIGH',
        executor: BaseCodingAgent.OPENCODE,
        label: 'gpt-5.2-codex High',
        description: 'Latest frontier agentic coding model.',
        model_id: 'openai/gpt-5.2-codex',
      }),
      discovered({
        variant: 'XAI_GROK_4_5',
        executor: BaseCodingAgent.OPENCODE,
        label: 'grok-4.5',
        model_id: 'xai/grok-4.5',
      }),
    ]
  );

  it('returns everything for an empty or whitespace search', () => {
    expect(filterModelOptions(options, '')).toHaveLength(3);
    expect(filterModelOptions(options, '   ')).toHaveLength(3);
  });

  it('matches on label case-insensitively', () => {
    const result = filterModelOptions(options, 'GROK');
    expect(result.map((o) => o.variant)).toEqual(['XAI_GROK_4_5']);
  });

  it('matches on provider, which is how large OpenCode lists get narrowed', () => {
    const result = filterModelOptions(options, 'xai');
    expect(result.map((o) => o.variant)).toEqual(['XAI_GROK_4_5']);
  });

  it('matches on description text', () => {
    const result = filterModelOptions(options, 'frontier');
    expect(result.map((o) => o.variant)).toEqual(['GPT_5_2_CODEX_HIGH']);
  });

  it('requires every token to match, so multi-word searches narrow', () => {
    expect(filterModelOptions(options, 'codex high')).toHaveLength(1);
    expect(filterModelOptions(options, 'codex grok')).toHaveLength(0);
  });

  it('still matches static variants via their key', () => {
    const result = filterModelOptions(options, 'opus');
    expect(result.map((o) => o.variant)).toEqual(['OPUS_5_LOW']);
  });
});
