import { createElement, type ReactNode } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, renderHook, waitFor } from '@testing-library/react';
import { QueryClientProvider } from '@tanstack/react-query';
import type { GitBranch, Repo } from 'shared/types';
import { makeQueryClient } from '@/test/render';
import { makeRepo } from '@/test/settingsFixtures';
import { useRepoBranchSelection } from './useRepoBranchSelection';

const fetchMock = vi.fn();

const branch = (name: string, is_current = false) =>
  ({ name, is_current, is_remote: false }) as GitBranch;

const branchesByRepo: Record<string, GitBranch[]> = {
  r1: [branch('feature'), branch('main', true), branch('dev')],
  r2: [branch('trunk'), branch('release')],
  empty: [],
};

beforeEach(() => {
  vi.stubGlobal('fetch', fetchMock);
  fetchMock.mockImplementation(async (url: string) => {
    const id = url.split('/')[3];
    return new Response(
      JSON.stringify({ success: true, data: branchesByRepo[id] })
    );
  });
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  fetchMock.mockReset();
});

function mount(props: Parameters<typeof useRepoBranchSelection>[0]) {
  const client = makeQueryClient();
  const wrapper = ({ children }: { children: ReactNode }) =>
    createElement(QueryClientProvider, { client }, children);
  return renderHook(() => useRepoBranchSelection(props), { wrapper });
}

const repo = (id: string, extra: Partial<Repo> = {}) =>
  makeRepo({ id, display_name: id.toUpperCase(), ...extra });

describe('useRepoBranchSelection', () => {
  it('picks the current branch, else the first, for each repo', async () => {
    const { result } = mount({
      repos: [repo('r1'), repo('r2'), repo('empty')],
    });
    expect(result.current.isLoading).toBe(true);
    await waitFor(() => expect(result.current.isLoading).toBe(false));

    expect(
      result.current.configs.map((c) => [c.repoDisplayName, c.targetBranch])
    ).toEqual([
      ['R1', 'main'],
      ['R2', 'trunk'],
      ['EMPTY', null],
    ]);
    // A repo without a branch is left out of the request.
    expect(result.current.getWorkspaceRepoInputs()).toEqual([
      { repo_id: 'r1', target_branch: 'main' },
      { repo_id: 'r2', target_branch: 'trunk' },
    ]);
  });

  it('prefers the initial branch, then the repo default, where they exist', async () => {
    const { result } = mount({
      repos: [
        repo('r1', { default_target_branch: 'dev' }),
        repo('r2', { default_target_branch: 'release' }),
      ],
      initialBranch: 'feature',
    });
    await waitFor(() => expect(result.current.isLoading).toBe(false));
    expect(result.current.configs.map((c) => c.targetBranch)).toEqual([
      // r1 has `feature`; r2 does not, so its default wins.
      'feature',
      'release',
    ]);
  });

  it('ignores a default branch the repo no longer has', async () => {
    const { result } = mount({
      repos: [repo('r2', { default_target_branch: 'gone' })],
    });
    await waitFor(() => expect(result.current.isLoading).toBe(false));
    expect(result.current.configs[0].targetBranch).toBe('trunk');
  });

  it('a user choice wins until reset', async () => {
    const { result } = mount({ repos: [repo('r1')] });
    await waitFor(() => expect(result.current.isLoading).toBe(false));

    act(() => result.current.setRepoBranch('r1', 'dev'));
    expect(result.current.configs[0].targetBranch).toBe('dev');

    act(() => result.current.reset());
    expect(result.current.configs[0].targetBranch).toBe('main');
  });

  it('fetches nothing while disabled', () => {
    const { result } = mount({ repos: [repo('r1')], enabled: false });
    expect(fetchMock).not.toHaveBeenCalled();
    expect(result.current.configs[0].branches).toEqual([]);
  });
});
