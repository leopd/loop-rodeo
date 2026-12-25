import { createElement, type ReactElement, type ReactNode } from 'react';
import { render, type RenderResult } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { MemoryRouter, Route, Routes } from 'react-router-dom';

/**
 * A QueryClient for tests: no retries (so a failed request fails at once)
 * and `retryDelay: 0`, so a test that sets `retry` itself still sees a retry
 * immediately instead of after react-query's 1s backoff.
 */
export function makeQueryClient(): QueryClient {
  return new QueryClient({
    defaultOptions: {
      queries: { retry: false, retryDelay: 0, gcTime: Infinity },
      mutations: { retry: false },
    },
  });
}

export interface RenderOptions {
  /** URL the router starts at. Default `/`. */
  route?: string;
  /**
   * Route pattern to mount `ui` under, so `useParams` works, e.g.
   * `/local-projects/:projectId/tasks/:taskId`. Default: `ui` renders at
   * every path.
   */
  path?: string;
  queryClient?: QueryClient;
}

export interface RenderWithProvidersResult extends RenderResult {
  queryClient: QueryClient;
}

/**
 * Render inside a fresh QueryClient and a MemoryRouter: the two providers
 * nearly every page needs. Anything else (config, project context, i18n) is
 * mocked per test file with `vi.mock`, as the rest of the suite does.
 */
export function renderWithProviders(
  ui: ReactElement,
  { route = '/', path, queryClient = makeQueryClient() }: RenderOptions = {}
): RenderWithProvidersResult {
  const routed: ReactNode = path
    ? createElement(
        Routes,
        null,
        createElement(Route, { path, element: ui }),
        createElement(Route, { path: '*', element: null })
      )
    : ui;
  const result = render(
    createElement(
      QueryClientProvider,
      { client: queryClient },
      createElement(MemoryRouter, { initialEntries: [route] }, routed)
    )
  );
  return { ...result, queryClient };
}
