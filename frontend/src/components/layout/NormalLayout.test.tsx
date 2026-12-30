import { cleanup, render, screen } from '@testing-library/react';
import { MemoryRouter, Route, Routes } from 'react-router-dom';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { installMatchMedia, type FakeMatchMedia } from '@/test/matchMedia';
import { PHONE_QUERY } from '@/hooks/useIsPhone';

// The navbar pulls in projects, search, auth and i18n; only whether it is
// rendered matters here.
vi.mock('@/components/layout/Navbar', () => ({
  Navbar: () => <nav data-testid="navbar" />,
}));
vi.mock('@/components/DevBanner', () => ({ DevBanner: () => null }));
vi.mock('@/components/looptags/LooptagAliasGate', () => ({
  LooptagAliasGate: () => null,
}));

import { NormalLayout } from './NormalLayout';

const BOARD = '/local-projects/p1/tasks';
const ATTEMPT = '/local-projects/p1/tasks/t1/attempts/a1';

let media: FakeMatchMedia;

const renderAt = (url: string) =>
  render(
    <MemoryRouter initialEntries={[url]}>
      <Routes>
        <Route element={<NormalLayout />}>
          <Route path="*" element={<main data-testid="page" />} />
        </Route>
      </Routes>
    </MemoryRouter>
  );

const navbar = () => screen.queryByTestId('navbar');

beforeEach(() => {
  media = installMatchMedia();
});

afterEach(() => {
  cleanup();
  media.restore();
});

describe('NormalLayout navbar', () => {
  it('shows the navbar beside an open task on a wide screen', () => {
    renderAt(ATTEMPT);
    expect(navbar()).not.toBeNull();
  });

  it('shows the navbar over the board on a phone', () => {
    media.set(PHONE_QUERY, true);
    renderAt(BOARD);
    expect(navbar()).not.toBeNull();
  });

  it('gives the navbar row to an open task on a phone', () => {
    media.set(PHONE_QUERY, true);
    renderAt(ATTEMPT);
    expect(navbar()).toBeNull();
    // The page itself is still there.
    expect(screen.queryByTestId('page')).not.toBeNull();
  });

  it('hides the navbar for diffs and preview on any screen', () => {
    renderAt(`${ATTEMPT}?view=diffs`);
    expect(navbar()).toBeNull();
    cleanup();
    renderAt(`${ATTEMPT}?view=preview`);
    expect(navbar()).toBeNull();
  });

  it('brings the navbar back when a phone is rotated wide', () => {
    media.set(PHONE_QUERY, true);
    renderAt(ATTEMPT);
    expect(navbar()).toBeNull();

    media.set(PHONE_QUERY, false);
    expect(navbar()).not.toBeNull();
  });
});

describe('NormalLayout height', () => {
  it('sizes the shell from the measured viewport, falling back to dvh', () => {
    const { container } = renderAt(BOARD);
    const shell = container.firstElementChild as HTMLElement;
    expect(shell.style.height).toBe('var(--app-height, 100dvh)');
  });
});
