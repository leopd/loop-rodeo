import { createElement, type ReactNode } from 'react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { renderHook, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { DiscoveredModelInfo } from 'shared/types';

import { useDiscoveredModels } from './useDiscoveredModels';

const getDiscoveredModels = vi.hoisted(() => vi.fn());

vi.mock('@/lib/api', () => ({
  configApi: { getDiscoveredModels },
}));

function model(
  overrides: Partial<DiscoveredModelInfo> & { variant: string }
): DiscoveredModelInfo {
  return {
    executor: 'CODEX',
    label: overrides.variant,
    description: null,
    model_id: 'model',
    effort: null,
    is_default: false,
    ...overrides,
  } as DiscoveredModelInfo;
}

function wrapper() {
  // Leaves react-query's default retry count (3) in place so the hook's own
  // `retry: false` is what the no-retry test exercises — a client-level
  // `retry: false` here would make that test pass vacuously. `retryDelay: 0`
  // collapses the 1s exponential backoff so a retry, if one happened, would be
  // observable immediately rather than after the test's wait window.
  const client = new QueryClient({
    defaultOptions: { queries: { gcTime: 0, retryDelay: 0 } },
  });
  // `createElement` rather than JSX so this stays a `.ts` file: eslint's
  // check-file rule requires PascalCase for `.tsx`, which would fight the
  // camelCase convention hook files follow.
  return ({ children }: { children: ReactNode }) =>
    createElement(QueryClientProvider, { client }, children);
}

beforeEach(() => {
  getDiscoveredModels.mockReset();
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe('useDiscoveredModels', () => {
  it('returns an array immediately, before the request resolves', () => {
    // Discovery metadata is purely additive: the selector must render from
    // static variant keys while this is still in flight, never crash on
    // undefined.
    getDiscoveredModels.mockReturnValue(new Promise(() => {}));

    const { result } = renderHook(() => useDiscoveredModels(), {
      wrapper: wrapper(),
    });

    expect(result.current).toEqual([]);
  });

  it('returns the discovered models once loaded', async () => {
    const models = [
      model({ variant: 'GPT_5_2_CODEX_HIGH', label: 'gpt-5.2-codex High' }),
    ];
    getDiscoveredModels.mockResolvedValue(models);

    const { result } = renderHook(() => useDiscoveredModels(), {
      wrapper: wrapper(),
    });

    await waitFor(() => expect(result.current).toEqual(models));
  });

  it('degrades to an empty list when discovery fails', async () => {
    // Agents can be missing, logged out, or offline. None of that should break
    // the model selector — it just falls back to static variant labels.
    getDiscoveredModels.mockRejectedValue(new Error('backend unreachable'));
    vi.spyOn(console, 'error').mockImplementation(() => {});

    const { result } = renderHook(() => useDiscoveredModels(), {
      wrapper: wrapper(),
    });

    await waitFor(() => expect(getDiscoveredModels).toHaveBeenCalled());
    expect(result.current).toEqual([]);
  });

  it('does not retry a failed probe', async () => {
    // Retrying is pointless here: a missing or logged-out agent will not
    // become available between attempts, and the static list already works.
    getDiscoveredModels.mockRejectedValue(new Error('nope'));
    vi.spyOn(console, 'error').mockImplementation(() => {});

    renderHook(() => useDiscoveredModels(), { wrapper: wrapper() });

    await waitFor(() => expect(getDiscoveredModels).toHaveBeenCalledTimes(1));
    await new Promise((resolve) => setTimeout(resolve, 50));
    expect(getDiscoveredModels).toHaveBeenCalledTimes(1);
  });

  it('shares one request across concurrent consumers', async () => {
    // Several selectors can be mounted at once (chat box, retry editor);
    // they should not each trigger a probe fetch.
    getDiscoveredModels.mockResolvedValue([]);
    const Wrapper = wrapper();

    const { result } = renderHook(
      () => {
        useDiscoveredModels();
        return useDiscoveredModels();
      },
      { wrapper: Wrapper }
    );

    await waitFor(() => expect(result.current).toEqual([]));
    expect(getDiscoveredModels).toHaveBeenCalledTimes(1);
  });
});
