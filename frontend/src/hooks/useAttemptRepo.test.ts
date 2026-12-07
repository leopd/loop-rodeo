import { act, renderHook, waitFor } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { createElement, type ReactNode } from 'react';
import { describe, expect, it, vi } from 'vitest';
import type { RepoWithTargetBranch } from 'shared/types';

const api = vi.hoisted(() => ({
  repos: [] as RepoWithTargetBranch[],
}));

vi.mock('@/lib/api', () => ({
  attemptsApi: { getRepos: async () => api.repos },
}));

import { useAttemptRepo } from './useAttemptRepo';

const repo = (id: string) => ({ id }) as RepoWithTargetBranch;

function setup(initialPreferred: string | null | undefined) {
  api.repos = [repo('a'), repo('b'), repo('c')];
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  const wrapper = ({ children }: { children: ReactNode }) =>
    createElement(QueryClientProvider, { client }, children);
  const pick = (preferred: string | null | undefined) =>
    preferred === undefined ? undefined : () => preferred;
  return renderHook(
    ({ preferred }) =>
      useAttemptRepo('attempt-1', { pickDefaultRepoId: pick(preferred) }),
    { wrapper, initialProps: { preferred: initialPreferred } }
  );
}

describe('useAttemptRepo', () => {
  it('selects the first repo when no default picker is given', async () => {
    const { result } = setup(undefined);
    await waitFor(() => expect(result.current.selectedRepoId).toBe('a'));
  });

  it('selects the picked default repo', async () => {
    const { result } = setup('b');
    await waitFor(() => expect(result.current.selectedRepoId).toBe('b'));
  });

  it('follows the default as it changes until the user picks a repo', async () => {
    const { result, rerender } = setup(null);
    await waitFor(() => expect(result.current.selectedRepoId).toBe('a'));

    rerender({ preferred: 'c' });
    await waitFor(() => expect(result.current.selectedRepoId).toBe('c'));

    act(() => result.current.setSelectedRepoId('a'));
    rerender({ preferred: 'b' });
    // Give the effect a chance to (wrongly) override the explicit choice
    await new Promise((r) => setTimeout(r, 10));
    expect(result.current.selectedRepoId).toBe('a');
  });

  it('ignores a default that is not one of the repos', async () => {
    const { result } = setup('zzz');
    await waitFor(() => expect(result.current.selectedRepoId).toBe('a'));
  });
});
