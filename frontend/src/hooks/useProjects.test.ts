import { renderHook } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { Project } from 'shared/types';

// The hook is a thin view over the projects websocket stream, so stub the
// stream and drive it by hand.
const stream = vi.hoisted(() => ({
  current: {
    data: undefined as { projects: Record<string, unknown> } | undefined,
    isConnected: false,
    isInitialized: false,
    error: null as string | null,
  },
  endpoint: null as string | undefined | null,
}));

vi.mock('./useJsonPatchWsStream', () => ({
  useJsonPatchWsStream: (endpoint: string | undefined) => {
    stream.endpoint = endpoint;
    return stream.current;
  },
}));

import { useProjects } from './useProjects';

function project(
  id: string,
  created_at: string,
  overrides: Partial<Project> = {}
): Project {
  return {
    id,
    name: `Project ${id}`,
    default_agent_working_dir: null,
    agent_prompt: null,
    remote_project_id: null,
    created_at: created_at as unknown as Date,
    updated_at: created_at as unknown as Date,
    sort_order: 0,
    ...overrides,
  };
}

function streamProjects(...projects: Project[]) {
  stream.current = {
    data: { projects: Object.fromEntries(projects.map((p) => [p.id, p])) },
    isConnected: true,
    isInitialized: true,
    error: null,
  };
}

beforeEach(() => {
  stream.endpoint = null;
  stream.current = {
    data: undefined,
    isConnected: false,
    isInitialized: false,
    error: null,
  };
});

describe('useProjects', () => {
  it('subscribes to the projects stream', () => {
    renderHook(() => useProjects());

    expect(stream.endpoint).toBe('/api/projects/stream/ws');
  });

  it('is loading with no projects before the stream initializes', () => {
    const { result } = renderHook(() => useProjects());

    expect(result.current.isLoading).toBe(true);
    expect(result.current.isConnected).toBe(false);
    expect(result.current.projects).toEqual([]);
    expect(result.current.projectsById).toEqual({});
    expect(result.current.error).toBeNull();
  });

  it('stops loading once the stream initializes', () => {
    streamProjects();
    const { result } = renderHook(() => useProjects());

    expect(result.current.isLoading).toBe(false);
    expect(result.current.isConnected).toBe(true);
  });

  it('exposes projects keyed by id', () => {
    const a = project('a', '2025-01-01T00:00:00Z');
    const b = project('b', '2025-02-01T00:00:00Z');
    streamProjects(a, b);

    const { result } = renderHook(() => useProjects());

    expect(result.current.projectsById).toEqual({ a, b });
  });

  it('wraps a stream error in an Error and stops loading', () => {
    stream.current = { ...stream.current, error: 'socket closed' };

    const { result } = renderHook(() => useProjects());

    expect(result.current.error).toBeInstanceOf(Error);
    expect(result.current.error?.message).toBe('socket closed');
    expect(result.current.isLoading).toBe(false);
  });
});

describe('useProjects ordering', () => {
  const ids = (projects: Project[]) => projects.map((p) => p.id);

  it("lists projects in the user's chosen order", () => {
    streamProjects(
      project('second', '2025-06-01T00:00:00Z', { sort_order: 1 }),
      project('third', '2024-01-01T00:00:00Z', { sort_order: 2 }),
      project('first', '2025-01-01T00:00:00Z', { sort_order: 0 })
    );

    const { result } = renderHook(() => useProjects());

    expect(ids(result.current.projects)).toEqual(['first', 'second', 'third']);
  });

  it('puts the newest first when sort_order ties', () => {
    streamProjects(
      project('old', '2024-01-01T00:00:00Z'),
      project('new', '2025-06-01T00:00:00Z'),
      project('mid', '2025-01-01T00:00:00Z')
    );

    const { result } = renderHook(() => useProjects());

    expect(ids(result.current.projects)).toEqual(['new', 'mid', 'old']);
  });

  it('does not depend on the order the stream delivered them in', () => {
    streamProjects(
      project('a', '2025-06-01T00:00:00Z', { sort_order: 0 }),
      project('b', '2024-01-01T00:00:00Z', { sort_order: 1 })
    );
    const first = renderHook(() => useProjects());

    streamProjects(
      project('b', '2024-01-01T00:00:00Z', { sort_order: 1 }),
      project('a', '2025-06-01T00:00:00Z', { sort_order: 0 })
    );
    const second = renderHook(() => useProjects());

    expect(ids(first.result.current.projects)).toEqual(['a', 'b']);
    expect(ids(second.result.current.projects)).toEqual(['a', 'b']);
  });
});
