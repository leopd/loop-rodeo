import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { DiscoveredModelInfo } from 'shared/types';

import { configApi } from './api';

// The model-discovery endpoints are thin, but the details they encode are easy
// to get wrong and invisible until runtime: the exact paths the Rust router
// registers, and which verbs they use — reads are GETs, while applying and
// discarding a run are POSTs because they rewrite the models file on disk.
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

describe('configApi.applyDiscoveredModels', () => {
  it('POSTs the run id to the apply endpoint', async () => {
    fetchMock.mockResolvedValue(
      jsonResponse({
        success: true,
        data: {
          run_id: 'run-7',
          agents: [],
          total_added: 1,
          total_removed: 0,
          total_unchanged: 0,
          is_noop: false,
          backup_path: '/data/vk/models_cache.20261007T031451Z.json',
        },
      })
    );

    const result = await configApi.applyDiscoveredModels('run-7');

    // The backup path is what the UI tells the user to revert with, so it has
    // to survive the round trip.
    expect(result.backup_path).toBe(
      '/data/vk/models_cache.20261007T031451Z.json'
    );
    const [url, options] = fetchMock.mock.calls[0];
    expect(url).toBe('/api/agents/models/apply');
    // Must be POST: this rewrites the models file and moves the old one aside.
    expect(options?.method).toBe('POST');
    expect(JSON.parse(options?.body as string)).toEqual({ run_id: 'run-7' });
  });

  it('surfaces a stale run rather than silently doing nothing', async () => {
    // The server rejects a run id that is no longer current. If this resolved,
    // the UI would claim success while the file was never written.
    fetchMock.mockResolvedValue(
      jsonResponse({
        success: false,
        message: 'that discovery run is no longer current; re-run discovery',
      })
    );
    vi.spyOn(console, 'error').mockImplementation(() => {});

    await expect(configApi.applyDiscoveredModels('old-run')).rejects.toThrow(
      /no longer current/
    );
  });
});

describe('configApi.discardDiscoveredModels', () => {
  it('POSTs the run id to the discard endpoint', async () => {
    fetchMock.mockResolvedValue(jsonResponse({ success: true, data: null }));

    await configApi.discardDiscoveredModels('run-7');

    const [url, options] = fetchMock.mock.calls[0];
    expect(url).toBe('/api/agents/models/discard');
    expect(options?.method).toBe('POST');
    expect(JSON.parse(options?.body as string)).toEqual({ run_id: 'run-7' });
  });
});

describe('configApi.getModelDiscoveryStreamUrl', () => {
  it('points at the websocket route the Rust router registers', () => {
    // Easy to drift from the backend and only fail at runtime.
    expect(configApi.getModelDiscoveryStreamUrl()).toBe(
      '/api/agents/models/discover/ws'
    );
  });
});
