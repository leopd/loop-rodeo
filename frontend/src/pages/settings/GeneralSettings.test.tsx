import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, screen } from '@testing-library/react';
import { DEFAULT_PR_DESCRIPTION_PROMPT } from 'shared/types';
import type { Config } from 'shared/types';
import { renderWithProviders } from '@/test/render';
import { makeConfig } from '@/test/settingsFixtures';
import { GeneralSettings } from './GeneralSettings';

vi.mock('react-i18next', () => ({
  useTranslation: () => ({ t: (key: string) => key }),
}));

vi.mock('@/components/ui/select', () => import('@/test/SelectStub'));

const system = vi.hoisted(() => ({
  config: null as Config | null,
  loading: false,
  updateAndSaveConfig: vi.fn(),
}));
vi.mock('@/components/ConfigProvider', () => ({
  useUserSystem: () => system,
}));

const theme = vi.hoisted(() => ({ setTheme: vi.fn() }));
vi.mock('@/components/ThemeProvider', () => ({ useTheme: () => theme }));

const folderPicker = vi.hoisted(() => ({ show: vi.fn() }));
vi.mock('@/components/dialogs/shared/FolderPickerDialog', () => ({
  FolderPickerDialog: folderPicker,
}));

// Each of these talks to the server on its own; none is under test here.
vi.mock('@/hooks/useEditorAvailability', () => ({
  useEditorAvailability: () => null,
}));
vi.mock('@/components/EditorAvailabilityIndicator', () => ({
  EditorAvailabilityIndicator: () => null,
}));
vi.mock('@/components/TagManager', () => ({ TagManager: () => null }));

const input = (label: string) =>
  screen.getByLabelText(label) as HTMLInputElement;
const branchPrefix = () => input('settings.general.git.branchPrefix.label');
const button = (name: string) =>
  screen.getByRole('button', { name }) as HTMLButtonElement;
const saveButton = () => button('settings.general.save.button');
const discardButton = () => button('settings.general.save.discard');
const unsaved = () =>
  screen.queryByText('settings.general.save.unsavedChanges');
const save = () => act(async () => fireEvent.click(saveButton()));
const type = (el: HTMLElement, value: string) =>
  fireEvent.change(el, { target: { value } });

beforeEach(() => {
  system.config = makeConfig();
  system.loading = false;
  // Like the real provider: the saved values become the current config.
  system.updateAndSaveConfig
    .mockReset()
    .mockImplementation(async (updates: Partial<Config>) => {
      system.config = { ...system.config!, ...updates };
      return true;
    });
  theme.setTheme.mockReset();
  folderPicker.show.mockReset();
});
afterEach(cleanup);

describe('GeneralSettings', () => {
  it('shows a spinner while the config loads', () => {
    system.loading = true;
    renderWithProviders(<GeneralSettings />);
    expect(screen.queryByText('settings.general.loading')).not.toBeNull();
  });

  it('shows an error when there is no config', () => {
    system.config = null;
    renderWithProviders(<GeneralSettings />);
    expect(screen.queryByText('settings.general.loadError')).not.toBeNull();
  });

  it('shows the saved values, with nothing to save', () => {
    system.config = makeConfig({ git_branch_prefix: 'leo' });
    renderWithProviders(<GeneralSettings />);

    expect(branchPrefix().value).toBe('leo');
    expect(
      (
        screen.getByLabelText(
          'settings.general.appearance.theme.label'
        ) as HTMLSelectElement
      ).value
    ).toBe('SYSTEM');
    expect(unsaved()).toBeNull();
    expect(saveButton().disabled).toBe(true);
    expect(discardButton().disabled).toBe(true);
  });

  it('saves the whole edited config and applies the theme', async () => {
    renderWithProviders(<GeneralSettings />);

    type(branchPrefix(), 'leo');
    type(
      screen.getByLabelText('settings.general.appearance.theme.label'),
      'DARK'
    );
    expect(unsaved()).not.toBeNull();
    expect(saveButton().disabled).toBe(false);
    await save();

    expect(system.updateAndSaveConfig).toHaveBeenCalledTimes(1);
    expect(system.updateAndSaveConfig).toHaveBeenCalledWith(
      makeConfig({ git_branch_prefix: 'leo', theme: 'DARK' as Config['theme'] })
    );
    expect(theme.setTheme).toHaveBeenCalledWith('DARK');
    expect(screen.queryByText('settings.general.save.success')).not.toBeNull();
    expect(unsaved()).toBeNull();
    expect(saveButton().disabled).toBe(true);
  });

  it('trims the branch prefix as it is typed', () => {
    renderWithProviders(<GeneralSettings />);
    type(branchPrefix(), '  leo ');
    expect(branchPrefix().value).toBe('leo');
  });

  it('blocks saving an invalid branch prefix and says why', () => {
    renderWithProviders(<GeneralSettings />);

    type(branchPrefix(), 'a/b');

    expect(
      screen.queryByText('settings.general.git.branchPrefix.errors.slash')
    ).not.toBeNull();
    expect(branchPrefix().getAttribute('aria-invalid')).toBe('true');
    expect(unsaved()).not.toBeNull();
    expect(saveButton().disabled).toBe(true);

    type(branchPrefix(), 'ab');
    expect(
      screen.queryByText('settings.general.git.branchPrefix.errors.slash')
    ).toBeNull();
    expect(saveButton().disabled).toBe(false);
  });

  it('discards edits back to the saved values', () => {
    renderWithProviders(<GeneralSettings />);

    type(branchPrefix(), 'leo');
    fireEvent.click(discardButton());

    expect(branchPrefix().value).toBe('lr');
    expect(unsaved()).toBeNull();
    expect(saveButton().disabled).toBe(true);
    expect(system.updateAndSaveConfig).not.toHaveBeenCalled();
  });

  it('is not dirty after typing back what was saved', () => {
    renderWithProviders(<GeneralSettings />);

    type(branchPrefix(), 'leo');
    type(branchPrefix(), 'lr');

    expect(unsaved()).toBeNull();
    expect(saveButton().disabled).toBe(true);
  });

  it('shows an error when saving throws, and keeps the edit', async () => {
    system.updateAndSaveConfig.mockRejectedValue(new Error('boom'));
    vi.spyOn(console, 'error').mockImplementation(() => {});
    renderWithProviders(<GeneralSettings />);

    type(branchPrefix(), 'leo');
    await save();

    expect(screen.queryByText('settings.general.save.error')).not.toBeNull();
    expect(screen.queryByText('settings.general.save.success')).toBeNull();
    expect(branchPrefix().value).toBe('leo');
    expect(saveButton().disabled).toBe(false);
  });

  // `updateAndSaveConfig` reports a rejected save by resolving false, not by
  // throwing; that must not be shown as saved.
  it('shows an error when the save is rejected by the server', async () => {
    system.updateAndSaveConfig.mockResolvedValue(false);
    renderWithProviders(<GeneralSettings />);

    type(branchPrefix(), 'leo');
    await save();

    expect(screen.queryByText('settings.general.save.error')).not.toBeNull();
    expect(screen.queryByText('settings.general.save.success')).toBeNull();
    // The edit is kept, still unsaved.
    expect(branchPrefix().value).toBe('leo');
    expect(saveButton().disabled).toBe(false);
  });

  it('warns before leaving the page only while there are unsaved changes', () => {
    renderWithProviders(<GeneralSettings />);
    const leave = () => {
      const e = new Event('beforeunload', { cancelable: true });
      window.dispatchEvent(e);
      return e.defaultPrevented;
    };

    expect(leave()).toBe(false);
    type(branchPrefix(), 'leo');
    expect(leave()).toBe(true);
  });

  it('shows the fields each editor type needs', () => {
    renderWithProviders(<GeneralSettings />);
    const editor = screen.getByLabelText('settings.general.editor.type.label');
    const sshHost = 'settings.general.editor.remoteSsh.host.label';
    const sshUser = 'settings.general.editor.remoteSsh.user.label';
    const custom = 'settings.general.editor.customCommand.label';

    // VS Code can open over SSH; the user field appears once a host is set.
    expect(screen.queryByLabelText(sshHost)).not.toBeNull();
    expect(screen.queryByLabelText(sshUser)).toBeNull();
    type(input(sshHost), 'devbox');
    expect(screen.queryByLabelText(sshUser)).not.toBeNull();

    type(editor, 'CUSTOM');
    expect(screen.queryByLabelText(custom)).not.toBeNull();
    expect(screen.queryByLabelText(sshHost)).toBeNull();

    type(editor, 'INTELLI_J');
    expect(screen.queryByLabelText(custom)).toBeNull();
    expect(screen.queryByLabelText(sshHost)).toBeNull();
  });

  it('turns the editor off, hiding its fields, and saves that', async () => {
    renderWithProviders(<GeneralSettings />);
    const editorType = 'settings.general.editor.type.label';
    const useEditor = screen.getByLabelText(
      'settings.general.editor.useEditor.label'
    );

    expect(screen.queryByLabelText(editorType)).not.toBeNull();
    fireEvent.click(useEditor);
    expect(screen.queryByLabelText(editorType)).toBeNull();
    await save();

    expect(system.updateAndSaveConfig).toHaveBeenCalledWith(
      expect.objectContaining({ use_editor: false })
    );
  });

  it('hides the editor fields when the saved config has the editor off', () => {
    system.config = makeConfig({ use_editor: false });
    renderWithProviders(<GeneralSettings />);

    expect(
      screen.queryByLabelText('settings.general.editor.type.label')
    ).toBeNull();
    fireEvent.click(
      screen.getByLabelText('settings.general.editor.useEditor.label')
    );
    expect(
      screen.queryByLabelText('settings.general.editor.type.label')
    ).not.toBeNull();
  });

  it('saves a cleared custom field as null', async () => {
    system.config = makeConfig({
      editor: {
        editor_type: 'VS_CODE' as Config['editor']['editor_type'],
        custom_command: null,
        remote_ssh_host: 'devbox',
        remote_ssh_user: null,
      },
    });
    renderWithProviders(<GeneralSettings />);

    type(input('settings.general.editor.remoteSsh.host.label'), '');
    await save();

    expect(
      system.updateAndSaveConfig.mock.calls[0][0].editor.remote_ssh_host
    ).toBeNull();
  });

  it('turns on a custom PR prompt starting from the default', async () => {
    renderWithProviders(<GeneralSettings />);
    const prompt = document.getElementById(
      'pr-custom-prompt'
    ) as HTMLTextAreaElement;

    expect(prompt.disabled).toBe(true);
    expect(prompt.value).toBe(DEFAULT_PR_DESCRIPTION_PROMPT);

    fireEvent.click(
      screen.getByLabelText(
        'settings.general.pullRequests.customPrompt.useCustom'
      )
    );
    expect(prompt.disabled).toBe(false);
    type(prompt, 'Short PRs');
    await save();

    expect(system.updateAndSaveConfig).toHaveBeenCalledWith(
      expect.objectContaining({ pr_auto_description_prompt: 'Short PRs' })
    );
  });

  it('turns notification sound on and shows the sound picker', async () => {
    renderWithProviders(<GeneralSettings />);
    const soundFile = 'settings.general.notifications.sound.fileLabel';

    expect(screen.queryByLabelText(soundFile)).toBeNull();
    fireEvent.click(
      screen.getByLabelText('settings.general.notifications.sound.label')
    );
    type(screen.getByLabelText(soundFile), 'ROOSTER');
    await save();

    expect(system.updateAndSaveConfig.mock.calls[0][0].notifications).toEqual({
      sound_enabled: true,
      push_enabled: false,
      sound_file: 'ROOSTER',
    });
  });

  it('fills the workspace directory from the folder picker', async () => {
    folderPicker.show.mockResolvedValue('/srv/worktrees');
    renderWithProviders(<GeneralSettings />);

    await act(async () =>
      fireEvent.click(button('settings.general.git.workspaceDir.browse'))
    );

    expect(input('settings.general.git.workspaceDir.label').value).toBe(
      '/srv/worktrees'
    );
    expect(unsaved()).not.toBeNull();
  });

  it('leaves the workspace directory alone when the picker is cancelled', async () => {
    folderPicker.show.mockResolvedValue(null);
    renderWithProviders(<GeneralSettings />);

    await act(async () =>
      fireEvent.click(button('settings.general.git.workspaceDir.browse'))
    );

    expect(input('settings.general.git.workspaceDir.label').value).toBe('');
    expect(unsaved()).toBeNull();
  });

  it('resets the disclaimer and onboarding immediately, without Save', () => {
    renderWithProviders(<GeneralSettings />);

    fireEvent.click(button('settings.general.safety.disclaimer.button'));
    fireEvent.click(button('settings.general.safety.onboarding.button'));

    expect(system.updateAndSaveConfig.mock.calls).toEqual([
      [{ disclaimer_acknowledged: false }],
      [{ onboarding_acknowledged: false }],
    ]);
  });
});
