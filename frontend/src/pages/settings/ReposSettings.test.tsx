import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import {
  act,
  cleanup,
  fireEvent,
  screen,
  waitFor,
} from '@testing-library/react';
import { useLocation } from 'react-router-dom';
import { renderWithProviders } from '@/test/render';
import { makeRepo } from '@/test/settingsFixtures';
import { ReposSettings } from './ReposSettings';

vi.mock('react-i18next', () => ({
  useTranslation: () => ({ t: (key: string) => key }),
}));

vi.mock('@/components/ui/select', () => import('@/test/SelectStub'));

const api = vi.hoisted(() => ({ list: vi.fn(), update: vi.fn() }));
vi.mock('@/lib/api', () => ({ repoApi: api }));

vi.mock('@/hooks/useScriptPlaceholders', () => ({
  useScriptPlaceholders: () => ({ dev: 'npm run dev' }),
}));

// The real one searches the repo's files as you type; a plain textarea is
// enough to edit the value.
vi.mock('@/components/ui/multi-file-search-textarea', () => ({
  MultiFileSearchTextarea: ({
    value,
    onChange,
  }: {
    value: string;
    onChange: (v: string) => void;
  }) => (
    <textarea
      data-testid="copy-files"
      value={value}
      onChange={(e) => onChange(e.target.value)}
    />
  ),
}));

function Location() {
  const { pathname, search } = useLocation();
  return <output data-testid="location">{pathname + search}</output>;
}

const renderPage = (route = '/settings/repos?repoId=r1') =>
  renderWithProviders(
    <>
      <ReposSettings />
      <Location />
    </>,
    { route }
  );

const R1 = makeRepo({
  id: 'r1',
  display_name: 'frontend',
  path: '/src/frontend',
  dev_server_script: 'pnpm dev',
});
const R2 = makeRepo({ id: 'r2', display_name: 'backend' });

const location = () => screen.getByTestId('location').textContent;
const repoSelect = () =>
  screen.getByLabelText('settings.repos.selector.label') as HTMLSelectElement;
const displayName = () =>
  screen.getByLabelText(
    'settings.repos.general.displayName.label'
  ) as HTMLInputElement;
const devScript = () =>
  screen.getByLabelText(
    'settings.repos.scripts.devServer.label'
  ) as HTMLTextAreaElement;
const copyFiles = () => screen.getByTestId('copy-files') as HTMLTextAreaElement;
const button = (name: string) =>
  screen.getByRole('button', { name }) as HTMLButtonElement;
const saveButton = () => button('settings.repos.save.button');
const discardButton = () => button('settings.repos.save.discard');
const unsaved = () => screen.queryByText('settings.repos.save.unsavedChanges');
const type = (el: HTMLElement, value: string) =>
  fireEvent.change(el, { target: { value } });
const loaded = () => screen.findByLabelText('settings.repos.selector.label');

beforeEach(() => {
  api.list.mockReset().mockResolvedValue([R1, R2]);
  api.update.mockReset();
});
afterEach(cleanup);

describe('ReposSettings', () => {
  it('shows a spinner while repos load', () => {
    api.list.mockReturnValue(new Promise(() => {}));
    renderPage();
    expect(screen.queryByText('settings.repos.loading')).not.toBeNull();
  });

  it('shows the error when repos fail to load', async () => {
    api.list.mockRejectedValue(new Error('db locked'));
    renderPage();
    expect(await screen.findByText('db locked')).not.toBeNull();
  });

  it('shows only the picker until a repo is chosen', async () => {
    renderPage('/settings/repos');
    await loaded();

    expect(repoSelect().value).toBe('');
    expect(
      screen.queryByLabelText('settings.repos.general.displayName.label')
    ).toBeNull();
  });

  it('loads the repo named in the URL', async () => {
    renderPage();
    await loaded();

    expect(repoSelect().value).toBe('r1');
    expect(displayName().value).toBe('frontend');
    expect(devScript().value).toBe('pnpm dev');
    expect(devScript().placeholder).toBe('npm run dev');
    expect(copyFiles().value).toBe('');
    expect(screen.queryByText('/src/frontend')).not.toBeNull();
    expect(unsaved()).toBeNull();
    expect(saveButton().disabled).toBe(true);
    expect(discardButton().disabled).toBe(true);
  });

  it('puts the chosen repo in the URL', async () => {
    renderPage('/settings/repos');
    await loaded();

    type(repoSelect(), 'r2');

    expect(location()).toBe('/settings/repos?repoId=r2');
    expect(displayName().value).toBe('backend');
  });

  it('saves trimmed values, blanks as null, and updates the picker', async () => {
    const saved = makeRepo({
      ...R1,
      display_name: 'web',
      dev_server_script: null,
      copy_files: '.env',
    });
    api.update.mockResolvedValue(saved);
    renderPage();
    await loaded();

    type(displayName(), ' web ');
    type(devScript(), '  ');
    type(copyFiles(), '.env\n');
    expect(unsaved()).not.toBeNull();
    await act(async () => fireEvent.click(saveButton()));

    expect(api.update).toHaveBeenCalledWith('r1', {
      display_name: 'web',
      copy_files: '.env',
      dev_server_script: null,
    });
    expect(screen.queryByText('settings.repos.save.success')).not.toBeNull();
    expect(displayName().value).toBe('web');
    expect(devScript().value).toBe('');
    expect(copyFiles().value).toBe('.env');
    expect(unsaved()).toBeNull();
    expect(saveButton().disabled).toBe(true);
    // The cached list is updated too, so the picker shows the new name.
    const options = Array.from(repoSelect().options).map((o) => o.text);
    expect(options).toContain('web');
    expect(options).not.toContain('frontend');
  });

  it('shows the server error and keeps the edit when saving fails', async () => {
    api.update.mockRejectedValue(new Error('path is gone'));
    renderPage();
    await loaded();

    type(devScript(), 'make dev');
    await act(async () => fireEvent.click(saveButton()));

    expect(screen.queryByText('path is gone')).not.toBeNull();
    expect(devScript().value).toBe('make dev');
    expect(saveButton().disabled).toBe(false);
  });

  it('discards edits back to the saved repo', async () => {
    renderPage();
    await loaded();

    type(devScript(), 'make dev');
    fireEvent.click(discardButton());

    expect(devScript().value).toBe('pnpm dev');
    expect(unsaved()).toBeNull();
    expect(api.update).not.toHaveBeenCalled();
  });

  it('is not dirty after typing back what was saved', async () => {
    renderPage();
    await loaded();

    type(devScript(), 'make dev');
    type(devScript(), 'pnpm dev');

    expect(unsaved()).toBeNull();
    expect(saveButton().disabled).toBe(true);
  });

  it('asks before switching away from unsaved changes, and stays if told to', async () => {
    const confirm = vi.spyOn(window, 'confirm').mockReturnValue(false);
    renderPage();
    await loaded();

    type(devScript(), 'make dev');
    type(repoSelect(), 'r2');

    expect(confirm).toHaveBeenCalledWith('settings.repos.save.confirmSwitch');
    expect(location()).toBe('/settings/repos?repoId=r1');
    expect(devScript().value).toBe('make dev');
  });

  it('switches and drops the edit once confirmed', async () => {
    vi.spyOn(window, 'confirm').mockReturnValue(true);
    renderPage();
    await loaded();

    type(devScript(), 'make dev');
    type(repoSelect(), 'r2');

    await waitFor(() => expect(displayName().value).toBe('backend'));
    expect(location()).toBe('/settings/repos?repoId=r2');
    expect(devScript().value).toBe('');
  });

  it('warns before leaving the page only while there are unsaved changes', async () => {
    renderPage();
    await loaded();
    const leave = () => {
      const e = new Event('beforeunload', { cancelable: true });
      window.dispatchEvent(e);
      return e.defaultPrevented;
    };

    expect(leave()).toBe(false);
    type(devScript(), 'make dev');
    expect(leave()).toBe(true);
  });
});
