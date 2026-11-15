import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Project } from 'shared/types';

import { projectsApi } from './api';

// The path, verb and body field name must match the Rust router and the
// `ReorderProjects` struct exactly; a mismatch only shows up at runtime.
const fetchMock = vi.fn();

function jsonResponse(body: unknown, init: ResponseInit = {}) {
  return new Response(JSON.stringify(body), {
    status: 200,
    headers: { 'Content-Type': 'application/json' },
    ...init,
  });
}

beforeEach(() => {
  vi.stubGlobal('fetch', fetchMock);
});

afterEach(() => {
  vi.unstubAllGlobals();
  fetchMock.mockReset();
});

describe('projectsApi.reorder', () => {
  it('PUTs the ids, in order, to the order endpoint', async () => {
    fetchMock.mockResolvedValue(jsonResponse({ success: true, data: [] }));

    await projectsApi.reorder(['b', 'a', 'c']);

    expect(fetchMock).toHaveBeenCalledTimes(1);
    const [url, init] = fetchMock.mock.calls[0];
    expect(url).toBe('/api/projects/order');
    expect(init.method).toBe('PUT');
    expect(JSON.parse(init.body)).toEqual({ project_ids: ['b', 'a', 'c'] });
  });

  it('returns the reordered projects', async () => {
    const projects = [{ id: 'b' }, { id: 'a' }] as Project[];
    fetchMock.mockResolvedValue(
      jsonResponse({ success: true, data: projects })
    );

    await expect(projectsApi.reorder(['b', 'a'])).resolves.toEqual(projects);
  });

  it('rejects when the server refuses the order', async () => {
    fetchMock.mockResolvedValue(
      jsonResponse(
        { success: false, message: 'project a listed more than once' },
        { status: 400 }
      )
    );

    await expect(projectsApi.reorder(['a', 'a'])).rejects.toThrow(
      'project a listed more than once'
    );
  });
});
