import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { DiscoveredModelInfo } from 'shared/types';

import { configApi } from './api';

// The model-discovery endpoints are thin, but the details they encode are easy
// to get wrong and invisible until runtime: the exact paths the Rust router
// registers, and the fact that refresh is a POST (it re-probes every installed
// agent) while the read is a GET.
const fetchMock = vi.fn();

function jsonResponse(body: unknown, init: ResponseInit = {}) {
  return new Response(JSON.stringify(body), {
    status: 200,
    headers: { 'Content-Type': 'application/json' },
    ...init,
  });
}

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

beforeEach(() => {
  vi.stubGlobal('fetch', fetchMock);
});

afterEach(() => {
  vi.unstubAllGlobals();
  fetchMock.mockReset();
});

describe('configApi.getDiscoveredModels', () => {
  it('GETs the discovered models endpoint and unwraps the envelope', async () => {
    const models = [
      model({ variant: 'GPT_5_2_CODEX_HIGH', label: 'gpt-5.2-codex High' }),
    ];
    fetchMock.mockResolvedValue(
      jsonResponse({ success: true, data: models })
    );

    const result = await configApi.getDiscoveredModels();

    expect(result).toEqual(models);
    const [url, options] = fetchMock.mock.calls[0];
    expect(url).toBe('/api/agents/models');
    // Default (undefined) method means GET.
    expect(options?.method).toBeUndefined();
  });

  it('returns an empty list when no agent supports discovery', async () => {
    fetchMock.mockResolvedValue(jsonResponse({ success: true, data: [] }));
    await expect(configApi.getDiscoveredModels()).resolves.toEqual([]);
  });

  it('rejects on an HTTP error rather than yielding a partial list', async () => {
    // The hook treats this as "no discovered metadata"; it must not silently
    // resolve to undefined and blow up option building downstream.
    fetchMock.mockResolvedValue(
      jsonResponse({ message: 'boom' }, { status: 500 })
    );
    vi.spyOn(console, 'error').mockImplementation(() => {});

    await expect(configApi.getDiscoveredModels()).rejects.toThrow('boom');
  });
});

describe('configApi.refreshDiscoveredModels', () => {
  it('POSTs to the refresh endpoint and returns the fresh list', async () => {
    const models = [model({ variant: 'XAI_GROK_4_5' })];
    fetchMock.mockResolvedValue(
      jsonResponse({ success: true, data: models })
    );

    const result = await configApi.refreshDiscoveredModels();

    expect(result).toEqual(models);
    const [url, options] = fetchMock.mock.calls[0];
    expect(url).toBe('/api/agents/models/refresh');
    // Must be POST: this re-probes every installed agent, ignoring the cache
    // TTL, so it is not a safe/idempotent read.
    expect(options?.method).toBe('POST');
  });

  it('surfaces failures so the UI can report a failed refresh', async () => {
    fetchMock.mockResolvedValue(
      jsonResponse({ success: false, message: 'probe timed out' })
    );
    vi.spyOn(console, 'error').mockImplementation(() => {});

    await expect(configApi.refreshDiscoveredModels()).rejects.toThrow(
      'probe timed out'
    );
  });
});
