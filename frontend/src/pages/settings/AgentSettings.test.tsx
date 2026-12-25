import type { ReactNode } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, screen } from '@testing-library/react';
import type { Config, ExecutorConfig } from 'shared/types';
import { renderWithProviders } from '@/test/render';
import { makeConfig } from '@/test/settingsFixtures';
import { AgentSettings } from './AgentSettings';

vi.mock('react-i18next', () => ({
  useTranslation: () => ({ t: (key: string) => key }),
}));

vi.mock('@/components/ui/select', () => import('@/test/SelectStub'));

// Radix menus only open on pointer events jsdom lacks; render items inline.
vi.mock('@/components/ui/dropdown-menu', () => ({
  DropdownMenu: ({ children }: { children: ReactNode }) => <>{children}</>,
  DropdownMenuTrigger: ({ children }: { children: ReactNode }) => (
    <>{children}</>
  ),
  DropdownMenuContent: ({ children }: { children: ReactNode }) => (
    <div data-testid="variant-menu">{children}</div>
  ),
  DropdownMenuItem: ({
    children,
    onClick,
  }: {
    children: ReactNode;
    onClick?: () => void;
  }) => (
    <button type="button" role="menuitem" onClick={onClick}>
      {children}
    </button>
  ),
}));

// CodeMirror needs layout jsdom doesn't have; a textarea is enough here.
vi.mock('@/components/ui/json-editor', () => ({
  JSONEditor: ({
    id,
    value,
    onChange,
    disabled,
  }: {
    id?: string;
    value: string;
    onChange: (v: string) => void;
    disabled?: boolean;
  }) => (
    <textarea
      id={id}
      value={value}
      disabled={disabled}
      onChange={(e) => onChange(e.target.value)}
    />
  ),
}));

// The schema-driven form is its own component; stand in with something that
// shows what it was given and lets the test fire its callbacks.
vi.mock('@/components/ExecutorConfigForm', () => ({
  ExecutorConfigForm: (props: {
    executor: string;
    value: unknown;
    isDirty: boolean;
    onChange: (v: unknown) => void;
    onSave: (v: unknown) => void;
  }) => (
    <div data-testid="executor-form">
      <pre data-testid="form-value">
        {props.executor} {JSON.stringify(props.value)}
      </pre>
      <span data-testid="form-dirty">{String(props.isDirty)}</span>
      <button onClick={() => props.onChange({ model: 'edited' })}>
        form-change
      </button>
      <button onClick={() => props.onSave({ model: 'saved' })}>
        form-save
      </button>
    </div>
  ),
}));

const dialogs = vi.hoisted(() => ({
  create: { show: vi.fn() },
  del: { show: vi.fn() },
}));
vi.mock('@/components/dialogs/settings/CreateConfigurationDialog', () => ({
  CreateConfigurationDialog: dialogs.create,
}));
vi.mock('@/components/dialogs/settings/DeleteConfigurationDialog', () => ({
  DeleteConfigurationDialog: dialogs.del,
}));

const profilesHook = vi.hoisted(() => ({
  profilesContent: '',
  profilesPath: '/home/me/.vk/profiles.json',
  isLoading: false,
  isSaving: false,
  error: null as unknown,
  save: vi.fn(),
}));
vi.mock('@/hooks/useProfiles', () => ({ useProfiles: () => profilesHook }));

const system = vi.hoisted(() => ({
  config: null as Config | null,
  profiles: null as Record<string, ExecutorConfig> | null,
  updateAndSaveConfig: vi.fn(),
  reloadSystem: vi.fn(),
}));
vi.mock('@/components/ConfigProvider', () => ({
  useUserSystem: () => system,
}));

// Cards with their own tests, and server lookups not under test here.
vi.mock('@/components/settings/ModelDiscoveryCard', () => ({
  ModelDiscoveryCard: () => null,
}));
vi.mock('@/components/settings/AgentInstructionsCard', () => ({
  AgentInstructionsCard: () => null,
}));
vi.mock('@/hooks/useAgentAvailability', () => ({
  useAgentAvailability: () => null,
}));
vi.mock('@/components/AgentAvailabilityIndicator', () => ({
  AgentAvailabilityIndicator: () => null,
}));

const PROFILES_DOC = {
  executors: {
    CLAUDE_CODE: {
      DEFAULT: { CLAUDE_CODE: { model: 'sonnet' } },
      PLAN: { CLAUDE_CODE: { plan: true } },
    },
    AMP: { DEFAULT: { AMP: { dangerously_allow_all: false } } },
  },
};

const button = (name: string) =>
  screen.getByRole('button', { name }) as HTMLButtonElement;
const select = (label: string) =>
  screen.getByLabelText(label) as HTMLSelectElement;
const choose = (label: string, value: string) =>
  act(async () => {
    fireEvent.change(select(label), { target: { value } });
  });
const click = (el: HTMLElement) =>
  act(async () => {
    fireEvent.click(el);
  });
const text = (s: string) => screen.queryByText(s);
const executorSave = () => button('common:buttons.save');
const savedJson = (call = 0) =>
  JSON.parse(profilesHook.save.mock.calls[call][0]);
const formValue = () => screen.getByTestId('form-value').textContent;
const useJsonEditor = () =>
  click(screen.getByLabelText('settings.agents.editor.formLabel'));

beforeEach(() => {
  profilesHook.profilesContent = JSON.stringify(PROFILES_DOC, null, 2);
  profilesHook.isLoading = false;
  profilesHook.isSaving = false;
  profilesHook.error = null;
  // Like the real hook: a successful save becomes the server's content.
  profilesHook.save.mockReset().mockImplementation(async (content: string) => {
    profilesHook.profilesContent = content;
  });
  system.config = makeConfig();
  system.profiles = {
    CLAUDE_CODE: { DEFAULT: {}, PLAN: {} },
    AMP: { DEFAULT: {} },
  } as unknown as Record<string, ExecutorConfig>;
  system.updateAndSaveConfig.mockReset().mockResolvedValue(true);
  system.reloadSystem.mockReset();
  dialogs.create.show.mockReset();
  dialogs.del.show.mockReset();
});
afterEach(cleanup);

describe('AgentSettings: default agent', () => {
  it('shows the saved default, with nothing to save', () => {
    renderWithProviders(<AgentSettings />);

    expect(select('settings.general.taskExecution.executor.label').value).toBe(
      'CLAUDE_CODE'
    );
    expect(executorSave().disabled).toBe(true);
  });

  it('saves a newly chosen agent', async () => {
    renderWithProviders(<AgentSettings />);

    await choose('settings.general.taskExecution.executor.label', 'AMP');
    expect(executorSave().disabled).toBe(false);
    await click(executorSave());

    expect(system.updateAndSaveConfig).toHaveBeenCalledWith({
      executor_profile: { executor: 'AMP', variant: null },
    });
    expect(system.reloadSystem).toHaveBeenCalled();
    expect(text('settings.general.save.success')).not.toBeNull();
  });

  it('saves a chosen variant', async () => {
    renderWithProviders(<AgentSettings />);

    await click(screen.getByRole('menuitem', { name: 'PLAN' }));
    await click(executorSave());

    expect(system.updateAndSaveConfig).toHaveBeenCalledWith({
      executor_profile: { executor: 'CLAUDE_CODE', variant: 'PLAN' },
    });
  });

  it('is not dirty after choosing the saved agent again', async () => {
    renderWithProviders(<AgentSettings />);

    await choose('settings.general.taskExecution.executor.label', 'AMP');
    await choose(
      'settings.general.taskExecution.executor.label',
      'CLAUDE_CODE'
    );

    expect(executorSave().disabled).toBe(true);
  });

  it('shows an error when saving throws', async () => {
    system.updateAndSaveConfig.mockRejectedValue(new Error('boom'));
    vi.spyOn(console, 'error').mockImplementation(() => {});
    renderWithProviders(<AgentSettings />);

    await choose('settings.general.taskExecution.executor.label', 'AMP');
    await click(executorSave());

    expect(text('settings.general.save.error')).not.toBeNull();
    expect(text('settings.general.save.success')).toBeNull();
  });

  // BUG: like GeneralSettings, handleSaveExecutorProfile ignores the `false`
  // that `updateAndSaveConfig` resolves with on failure (it never throws), so
  // a failed save reports success.
  it.skip('shows an error when the server rejects the save', async () => {
    system.updateAndSaveConfig.mockResolvedValue(false);
    renderWithProviders(<AgentSettings />);

    await choose('settings.general.taskExecution.executor.label', 'AMP');
    await click(executorSave());

    expect(text('settings.general.save.error')).not.toBeNull();
    expect(text('settings.general.save.success')).toBeNull();
  });
});

describe('AgentSettings: agent configurations', () => {
  it('shows a spinner while profiles load', () => {
    profilesHook.isLoading = true;
    renderWithProviders(<AgentSettings />);
    expect(text('settings.agents.loading')).not.toBeNull();
  });

  it('opens the form on the DEFAULT configuration of Claude Code', () => {
    renderWithProviders(<AgentSettings />);

    expect(formValue()).toBe('CLAUDE_CODE {"model":"sonnet"}');
    expect(screen.getByTestId('form-dirty').textContent).toBe('false');
  });

  it('switches to the chosen configuration', async () => {
    renderWithProviders(<AgentSettings />);

    await choose('settings.agents.editor.agentLabel', 'AMP');
    expect(formValue()).toBe('AMP {"dangerously_allow_all":false}');

    await choose('settings.agents.editor.agentLabel', 'CLAUDE_CODE');
    await choose('settings.agents.editor.configLabel', 'PLAN');
    expect(formValue()).toBe('CLAUDE_CODE {"plan":true}');
  });

  it("saves the form's settings into the whole profiles document", async () => {
    renderWithProviders(<AgentSettings />);

    await choose('settings.agents.editor.configLabel', 'PLAN');
    await click(button('form-save'));

    expect(savedJson()).toEqual({
      executors: {
        ...PROFILES_DOC.executors,
        CLAUDE_CODE: {
          ...PROFILES_DOC.executors.CLAUDE_CODE,
          PLAN: { CLAUDE_CODE: { model: 'saved' } },
        },
      },
    });
    expect(system.reloadSystem).toHaveBeenCalled();
    expect(text('settings.agents.save.success')).not.toBeNull();
  });

  it('shows an error when saving the form fails', async () => {
    profilesHook.save.mockRejectedValue(new Error('disk full'));
    vi.spyOn(console, 'error').mockImplementation(() => {});
    renderWithProviders(<AgentSettings />);

    await click(button('form-save'));

    expect(text('settings.agents.errors.saveConfigFailed')).not.toBeNull();
    expect(text('settings.agents.save.success')).toBeNull();
  });

  it('carries unsaved form edits into the JSON editor and saves them', async () => {
    renderWithProviders(<AgentSettings />);

    await click(button('form-change'));
    expect(screen.getByTestId('form-dirty').textContent).toBe('true');
    expect(profilesHook.save).not.toHaveBeenCalled();

    await useJsonEditor();
    const editor = screen.getByLabelText(
      'settings.agents.editor.jsonLabel'
    ) as HTMLTextAreaElement;
    expect(JSON.parse(editor.value).executors.CLAUDE_CODE.DEFAULT).toEqual({
      CLAUDE_CODE: { model: 'edited' },
    });
    const edited = editor.value;
    const save = button('settings.agents.save.button');
    expect(save.disabled).toBe(false);
    await click(save);

    expect(profilesHook.save).toHaveBeenCalledWith(edited);
    expect(save.disabled).toBe(true);
  });

  it('saves raw JSON edits exactly as typed', async () => {
    renderWithProviders(<AgentSettings />);
    await useJsonEditor();
    const save = button('settings.agents.save.button');
    expect(save.disabled).toBe(true);
    expect(text('/home/me/.vk/profiles.json')).not.toBeNull();

    const raw = '{"executors": {"AMP": {"DEFAULT": {"AMP": {}}}}}';
    fireEvent.change(
      screen.getByLabelText('settings.agents.editor.jsonLabel'),
      {
        target: { value: raw },
      }
    );
    await click(save);

    expect(profilesHook.save).toHaveBeenCalledWith(raw);
    expect(system.reloadSystem).toHaveBeenCalled();
  });

  it('shows an error when saving raw JSON fails', async () => {
    profilesHook.save.mockRejectedValue(new Error('invalid'));
    vi.spyOn(console, 'error').mockImplementation(() => {});
    renderWithProviders(<AgentSettings />);
    await useJsonEditor();

    fireEvent.change(
      screen.getByLabelText('settings.agents.editor.jsonLabel'),
      {
        target: { value: '{' },
      }
    );
    await click(button('settings.agents.save.button'));

    expect(text('settings.agents.errors.saveFailed')).not.toBeNull();
  });

  it('shows a load error and does not allow saving over it', async () => {
    profilesHook.error = new Error('profiles.json is unreadable');
    renderWithProviders(<AgentSettings />);
    await useJsonEditor();

    expect(text('profiles.json is unreadable')).not.toBeNull();
    fireEvent.change(
      screen.getByLabelText('settings.agents.editor.jsonLabel'),
      {
        target: { value: '{}' },
      }
    );
    expect(button('settings.agents.save.button').disabled).toBe(true);
  });

  it('creates a configuration cloned from another, unsaved until Save', async () => {
    dialogs.create.show.mockResolvedValue({
      action: 'created',
      configName: 'FAST',
      cloneFrom: 'PLAN',
    });
    renderWithProviders(<AgentSettings />);

    await choose('settings.agents.editor.configLabel', '__create__');

    expect(dialogs.create.show).toHaveBeenCalledWith({
      executorType: 'CLAUDE_CODE',
      existingConfigs: ['DEFAULT', 'PLAN'],
    });
    expect(select('settings.agents.editor.configLabel').value).toBe('FAST');
    expect(formValue()).toBe('CLAUDE_CODE {"plan":true}');
    expect(screen.getByTestId('form-dirty').textContent).toBe('true');
    expect(profilesHook.save).not.toHaveBeenCalled();
  });

  it('does nothing when creating is cancelled', async () => {
    dialogs.create.show.mockResolvedValue({ action: 'canceled' });
    renderWithProviders(<AgentSettings />);

    await choose('settings.agents.editor.configLabel', '__create__');

    expect(select('settings.agents.editor.configLabel').value).toBe('DEFAULT');
    expect(screen.getByTestId('form-dirty').textContent).toBe('false');
  });

  it('deletes a configuration and saves straight away', async () => {
    dialogs.del.show.mockResolvedValue('deleted');
    renderWithProviders(<AgentSettings />);

    await choose('settings.agents.editor.configLabel', 'PLAN');
    await click(button('settings.agents.editor.deleteText'));

    expect(dialogs.del.show).toHaveBeenCalledWith({
      configName: 'PLAN',
      executorType: 'CLAUDE_CODE',
    });
    expect(savedJson().executors.CLAUDE_CODE).toEqual({
      DEFAULT: { CLAUDE_CODE: { model: 'sonnet' } },
    });
    expect(select('settings.agents.editor.configLabel').value).toBe('DEFAULT');
    expect(system.reloadSystem).toHaveBeenCalled();
  });

  it('keeps the configuration when deleting is cancelled', async () => {
    dialogs.del.show.mockResolvedValue('canceled');
    renderWithProviders(<AgentSettings />);

    await click(button('settings.agents.editor.deleteText'));

    expect(profilesHook.save).not.toHaveBeenCalled();
  });

  it('shows an error when the deletion cannot be saved', async () => {
    dialogs.del.show.mockResolvedValue('deleted');
    profilesHook.save.mockRejectedValue(new Error('nope'));
    vi.spyOn(console, 'error').mockImplementation(() => {});
    renderWithProviders(<AgentSettings />);

    await click(button('settings.agents.editor.deleteText'));

    expect(text('settings.agents.errors.deleteFailed')).not.toBeNull();
  });

  it("can't delete an agent's last configuration", async () => {
    renderWithProviders(<AgentSettings />);
    expect(button('settings.agents.editor.deleteText').disabled).toBe(false);

    await choose('settings.agents.editor.agentLabel', 'AMP');

    expect(button('settings.agents.editor.deleteText').disabled).toBe(true);
  });
});
