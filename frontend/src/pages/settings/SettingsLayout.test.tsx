import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, screen } from '@testing-library/react';
import { HotkeysProvider, useHotkeysContext } from 'react-hotkeys-hook';
import { Link, Route, Routes, useLocation } from 'react-router-dom';
import { renderWithProviders } from '@/test/render';
import { usePreviousPath } from '@/hooks/usePreviousPath';
import { SettingsLayout } from './SettingsLayout';

vi.mock('react-i18next', () => ({
  useTranslation: () => ({ t: (key: string) => key }),
}));

// The real hotkeys provider and usePreviousPath: this checks that Esc and the
// close button really leave settings for the page the user came from.

function Probe() {
  // Like App: records every page visited, so settings knows where to go back.
  usePreviousPath();
  const { pathname } = useLocation();
  const { activeScopes } = useHotkeysContext();
  return (
    <>
      <output data-testid="location">{pathname}</output>
      <output data-testid="scopes">{activeScopes.join(' ')}</output>
    </>
  );
}

const renderApp = (route: string) =>
  renderWithProviders(
    <HotkeysProvider initiallyActiveScopes={['global']}>
      <Probe />
      <Routes>
        <Route
          path="/local-projects/p1/tasks"
          element={<Link to="/settings/agents">open settings</Link>}
        />
        <Route path="/settings" element={<SettingsLayout />}>
          <Route path="general" element={<p>general page</p>} />
          <Route path="agents" element={<p>agents page</p>} />
          <Route path="mcp" element={<p>mcp page</p>} />
        </Route>
      </Routes>
    </HotkeysProvider>,
    { route }
  );

const location = () => screen.getByTestId('location').textContent;
const scopes = () => screen.getByTestId('scopes').textContent!.split(' ');
const navLink = (page: string) =>
  screen.getByRole('link', {
    name: new RegExp(`settings\\.layout\\.nav\\.${page}\\b`),
  }) as HTMLAnchorElement;

afterEach(cleanup);

describe('SettingsLayout', () => {
  it('links every settings page, in order', () => {
    renderApp('/settings/general');

    expect(
      screen.getAllByRole('link').map((a) => a.getAttribute('href'))
    ).toEqual([
      '/settings/general',
      '/settings/projects',
      '/settings/repos',
      '/settings/organizations',
      '/settings/agents',
      '/settings/mcp',
    ]);
    expect(navLink('agents').textContent).toBe(
      'settings.layout.nav.agentssettings.layout.nav.agentsDesc'
    );
  });

  it('shows the current page and marks its link', () => {
    renderApp('/settings/agents');

    expect(screen.queryByText('agents page')).not.toBeNull();
    expect(navLink('agents').getAttribute('aria-current')).toBe('page');
    expect(navLink('agents').className).toContain('text-primary-foreground');
    expect(navLink('general').getAttribute('aria-current')).toBeNull();
    expect(navLink('general').className).toContain('text-secondary-foreground');
  });

  it('switches pages from the nav', () => {
    renderApp('/settings/general');

    fireEvent.click(navLink('mcp'));

    expect(location()).toBe('/settings/mcp');
    expect(screen.queryByText('mcp page')).not.toBeNull();
    expect(screen.queryByText('general page')).toBeNull();
    expect(navLink('mcp').getAttribute('aria-current')).toBe('page');
  });

  it('turns on the settings shortcuts only while open', () => {
    renderApp('/local-projects/p1/tasks');
    expect(scopes()).not.toContain('settings');

    fireEvent.click(screen.getByText('open settings'));
    expect(scopes()).toContain('settings');

    fireEvent.click(screen.getByRole('button', { name: 'ESC' }));
    expect(scopes()).not.toContain('settings');
  });

  it('closes back to the page it was opened from, past other settings pages', () => {
    renderApp('/local-projects/p1/tasks');
    fireEvent.click(screen.getByText('open settings'));
    fireEvent.click(navLink('mcp'));

    fireEvent.click(screen.getByRole('button', { name: 'ESC' }));

    expect(location()).toBe('/local-projects/p1/tasks');
  });

  it('closes on Esc', () => {
    renderApp('/local-projects/p1/tasks');
    fireEvent.click(screen.getByText('open settings'));

    act(() => {
      fireEvent.keyDown(document, { key: 'Escape', code: 'Escape' });
      fireEvent.keyUp(document, { key: 'Escape', code: 'Escape' });
    });

    expect(location()).toBe('/local-projects/p1/tasks');
  });
});
