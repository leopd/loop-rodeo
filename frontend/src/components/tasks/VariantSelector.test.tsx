import { cleanup, render } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { BaseCodingAgent, type DiscoveredModelInfo } from 'shared/types';

import { VariantSelector } from './VariantSelector';
import type { ModelOption } from '@/utils/modelOptions';

// VariantSelector's job is translation: turn profile variant keys plus
// discovered metadata into selector rows, and hand the search predicate down.
// So we stub the dropdown and assert on the props it receives, rather than
// driving Radix's open/keyboard behaviour in jsdom — the same approach
// `MessageList.test.tsx` takes with Virtuoso (which this dropdown also uses,
// and which renders no rows at jsdom's zero measured height).
const stub = vi.hoisted(() => ({
  props: { current: null as Record<string, any> | null },
}));

vi.mock('@/components/ui-new/containers/SearchableDropdownContainer', () => ({
  SearchableDropdownContainer: (props: Record<string, any>) => {
    stub.props.current = props;
    return props.trigger;
  },
}));

const discoveredModels = vi.hoisted(() => ({
  current: [] as DiscoveredModelInfo[],
}));

vi.mock('@/hooks/useDiscoveredModels', () => ({
  useDiscoveredModels: () => discoveredModels.current,
}));

function model(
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

/** A profile is a map of variant key -> agent config; only the keys matter here. */
function profile(...variants: string[]) {
  return Object.fromEntries(variants.map((v) => [v, {}])) as any;
}

function lastProps() {
  if (!stub.props.current) throw new Error('dropdown was never rendered');
  return stub.props.current;
}

function items(): ModelOption[] {
  return lastProps().items;
}

/**
 * The repo runs Vitest without globals, so Testing Library's automatic cleanup
 * never registers — without this, each render leaks into the next test's DOM.
 */
afterEach(cleanup);

beforeEach(() => {
  stub.props.current = null;
  discoveredModels.current = [];
});

/** jest-dom isn't installed, so assert on the DOM directly. */
function trigger(): HTMLButtonElement {
  const button = document.querySelector('button');
  if (!button) throw new Error('trigger button was never rendered');
  return button as HTMLButtonElement;
}

describe('VariantSelector', () => {
  it('renders nothing without a profile', () => {
    const { container } = render(
      <VariantSelector
        currentProfile={null}
        selectedVariant={null}
        onChange={vi.fn()}
      />
    );
    expect(container.innerHTML).toBe('');
  });

  it('renders a disabled placeholder when the profile has no variants', () => {
    render(
      <VariantSelector
        currentProfile={profile()}
        selectedVariant={null}
        onChange={vi.fn()}
      />
    );
    expect(stub.props.current).toBeNull();
    expect(trigger().disabled).toBe(true);
  });

  it('passes sorted variant options to the dropdown', () => {
    render(
      <VariantSelector
        currentProfile={profile('OPUS_5_HIGH', 'DEFAULT', 'OPUS_5_LOW')}
        selectedVariant="DEFAULT"
        onChange={vi.fn()}
        executor={BaseCodingAgent.CLAUDE_CODE}
      />
    );
    expect(items().map((o) => o.variant)).toEqual([
      'DEFAULT',
      'OPUS_5_LOW',
      'OPUS_5_HIGH',
    ]);
  });

  it('shows the agent-supplied label for a discovered variant', () => {
    discoveredModels.current = [
      model({
        variant: 'GPT_5_2_CODEX_HIGH',
        label: 'gpt-5.2-codex High',
        model_id: 'gpt-5.2-codex',
      }),
    ];
    render(
      <VariantSelector
        currentProfile={profile('GPT_5_2_CODEX_HIGH')}
        selectedVariant="GPT_5_2_CODEX_HIGH"
        onChange={vi.fn()}
        executor={BaseCodingAgent.CODEX}
      />
    );
    // Trigger shows the friendly label, not the SCREAMING_SNAKE_CASE key.
    expect(trigger().textContent).toContain('gpt-5.2-codex High');
    expect(items()[0].discovered).toBe(true);
  });

  it('falls back to the raw variant name in the trigger when unknown', () => {
    render(
      <VariantSelector
        currentProfile={profile('PLAN')}
        selectedVariant="MISSING_VARIANT"
        onChange={vi.fn()}
      />
    );
    expect(trigger().textContent).toContain('MISSING_VARIANT');
  });

  it('defaults the trigger label to DEFAULT when nothing is selected', () => {
    render(
      <VariantSelector
        currentProfile={profile('PLAN')}
        selectedVariant={null}
        onChange={vi.fn()}
      />
    );
    expect(trigger().textContent).toContain('DEFAULT');
  });

  it('reports the variant key, not the label, when an option is selected', () => {
    const onChange = vi.fn();
    discoveredModels.current = [
      model({ variant: 'XAI_GROK_4_5', label: 'grok-4.5', model_id: 'xai/grok-4.5' }),
    ];
    render(
      <VariantSelector
        currentProfile={profile('XAI_GROK_4_5')}
        selectedVariant={null}
        onChange={onChange}
        executor={BaseCodingAgent.CODEX}
      />
    );

    lastProps().onSelect(items()[0]);
    expect(onChange).toHaveBeenCalledWith('XAI_GROK_4_5');
  });

  it('exposes the provider as a badge so large lists stay scannable', () => {
    discoveredModels.current = [
      model({ variant: 'XAI_GROK_4_5', model_id: 'xai/grok-4.5' }),
    ];
    render(
      <VariantSelector
        currentProfile={profile('XAI_GROK_4_5')}
        selectedVariant={null}
        onChange={vi.fn()}
        executor={BaseCodingAgent.CODEX}
      />
    );
    expect(lastProps().getItemBadge(items()[0])).toBe('xai');
  });

  it('wires up a search predicate that matches beyond the label', () => {
    discoveredModels.current = [
      model({
        variant: 'GPT_5_2_CODEX_HIGH',
        label: 'gpt-5.2-codex High',
        description: 'Latest frontier agentic coding model.',
        model_id: 'openai/gpt-5.2-codex',
      }),
    ];
    render(
      <VariantSelector
        currentProfile={profile('GPT_5_2_CODEX_HIGH')}
        selectedVariant={null}
        onChange={vi.fn()}
        executor={BaseCodingAgent.CODEX}
      />
    );

    const matches = lastProps().filterItem;
    const option = items()[0];
    expect(matches(option, 'openai')).toBe(true);
    expect(matches(option, 'frontier')).toBe(true);
    expect(matches(option, 'gemini')).toBe(false);
  });

  it('ignores discovered metadata belonging to another executor', () => {
    discoveredModels.current = [
      model({ variant: 'SHARED_KEY', label: 'Wrong Agent Label' }),
    ];
    render(
      <VariantSelector
        currentProfile={profile('SHARED_KEY')}
        selectedVariant="SHARED_KEY"
        onChange={vi.fn()}
        executor={BaseCodingAgent.OPENCODE}
      />
    );
    expect(items()[0].discovered).toBe(false);
    expect(trigger().textContent).not.toContain('Wrong Agent Label');
  });
});
