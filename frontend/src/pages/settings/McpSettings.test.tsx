import type { ReactNode } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import {
  act,
  cleanup,
  fireEvent,
  screen,
  waitFor,
} from '@testing-library/react';
import type { Config, ExecutorConfig, McpConfig } from 'shared/types';
import { renderWithProviders } from '@/test/render';
import { makeConfig } from '@/test/settingsFixtures';
import { McpSettings } from './McpSettings';

vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    t: (key: string, opts?: { error?: string }) =>
      opts?.error ? `${key}: ${opts.error}` : key,
  }),
}));

vi.mock('@/components/ui/select', () => import('@/test/SelectStub'));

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

// Embla measures the DOM; render the slides inline.
vi.mock('@/components/ui/carousel', () => {
  const Pass = ({ children }: { children?: ReactNode }) => <>{children}</>;
  return {
    Carousel: Pass,
    CarouselContent: Pass,
    CarouselItem: Pass,
    CarouselNext: () => null,
    CarouselPrevious: () => null,
  };
});

const api = vi.hoisted(() => ({ load: vi.fn(), save: vi.fn() }));
vi.mock('@/lib/api', () => ({ mcpServersApi: api }));

const system = vi.hoisted(() => ({
  config: null as Config | null,
  profiles: null as Record<string, ExecutorConfig> | null,
}));
vi.mock('@/components/ConfigProvider', () => ({
  useUserSystem: () => system,
}));

const mcpConfig = (overrides: Partial<McpConfig> = {}): McpConfig => ({
  servers: { fs: { command: 'fs-mcp' } },
  servers_path: ['mcpServers'],
  template: { theme: 'dark' },
  preconfigured: {
    meta: { playwright: { name: 'Playwright', description: 'A browser' } },
    playwright: { command: 'npx', args: ['@playwright/mcp'] },
  },
  is_toml_config: false,
  ...overrides,
});

const editor = () =>
  screen.getByLabelText(
    'settings.mcp.labels.serverConfig'
  ) as HTMLTextAreaElement;
const agentSelect = () =>
  screen.getByLabelText('settings.mcp.labels.agent') as HTMLSelectElement;
const saveButton = () =>
  screen.getByRole('button', {
    name: /settings\.mcp\.save\.(button|success)/,
  }) as HTMLButtonElement;
const save = () => act(async () => fireEvent.click(saveButton()));
const type = (value: string) =>
  fireEvent.change(editor(), { target: { value } });
const loaded = () => waitFor(() => expect(editor().disabled).toBe(false));
const json = (v: unknown) => JSON.stringify(v, null, 2);

beforeEach(() => {
  system.config = makeConfig();
  system.profiles = {
    AMP: { DEFAULT: {} },
    CLAUDE_CODE: { DEFAULT: {} },
  } as unknown as Record<string, ExecutorConfig>;
  api.load.mockReset().mockResolvedValue({
    mcp_config: mcpConfig(),
    config_path: '/home/me/.claude.json',
  });
  api.save.mockReset().mockResolvedValue(undefined);
});
afterEach(cleanup);

describe('McpSettings', () => {
  it('shows an error when there is no config', () => {
    system.config = null;
    renderWithProviders(<McpSettings />);
    expect(screen.queryByText('settings.mcp.errors.loadFailed')).not.toBeNull();
  });

  it("loads the default agent's servers into the full config file shape", async () => {
    renderWithProviders(<McpSettings />);
    await loaded();

    expect(api.load).toHaveBeenCalledWith({ executor: 'CLAUDE_CODE' });
    expect(agentSelect().value).toBe('CLAUDE_CODE');
    expect(editor().value).toBe(
      json({ theme: 'dark', mcpServers: { fs: { command: 'fs-mcp' } } })
    );
    expect(screen.queryByText('/home/me/.claude.json')).not.toBeNull();
    expect(saveButton().disabled).toBe(false);
  });

  it('loads and saves the servers of the agent picked', async () => {
    renderWithProviders(<McpSettings />);
    await loaded();

    api.load.mockResolvedValue({
      mcp_config: mcpConfig({ servers: { amp: {} }, template: {} }),
      config_path: '/home/me/.amp.json',
    });
    fireEvent.change(agentSelect(), { target: { value: 'AMP' } });
    await waitFor(() =>
      expect(screen.queryByText('/home/me/.amp.json')).not.toBeNull()
    );

    expect(api.load).toHaveBeenLastCalledWith({ executor: 'AMP' });
    expect(agentSelect().value).toBe('AMP');
    expect(JSON.parse(editor().value)).toEqual({ mcpServers: { amp: {} } });

    await save();
    expect(api.save).toHaveBeenCalledWith(
      { executor: 'AMP' },
      { servers: { amp: {} } }
    );
  });

  it('saves just the servers object for the selected agent', async () => {
    renderWithProviders(<McpSettings />);
    await loaded();

    type(
      json({
        theme: 'dark',
        mcpServers: { fs: { command: 'fs-mcp' }, git: { command: 'git-mcp' } },
      })
    );
    await save();

    expect(api.save).toHaveBeenCalledWith(
      { executor: 'CLAUDE_CODE' },
      {
        servers: { fs: { command: 'fs-mcp' }, git: { command: 'git-mcp' } },
      }
    );
    expect(saveButton().textContent).toContain('settings.mcp.save.success');
    expect(saveButton().disabled).toBe(true);
  });

  it('flags invalid JSON as it is typed and blocks saving', async () => {
    renderWithProviders(<McpSettings />);
    await loaded();

    type('{"mcpServers": ');

    expect(
      screen.queryAllByText(/settings\.mcp\.errors\.invalidJson/).length
    ).toBeGreaterThan(0);
    expect(saveButton().disabled).toBe(true);

    type('{"mcpServers": {}}');
    expect(screen.queryAllByText(/invalidJson/)).toHaveLength(0);
    expect(saveButton().disabled).toBe(false);
  });

  it('flags a config without the servers object and blocks saving', async () => {
    renderWithProviders(<McpSettings />);
    await loaded();

    type('{"servers": {}}');

    expect(
      screen.queryAllByText(/Missing required field at path: mcpServers/).length
    ).toBeGreaterThan(0);
    expect(saveButton().disabled).toBe(true);
  });

  it('shows the error when saving fails', async () => {
    api.save.mockRejectedValue(new Error('config file is read-only'));
    renderWithProviders(<McpSettings />);
    await loaded();

    await save();

    expect(
      screen.queryAllByText(/config file is read-only/).length
    ).toBeGreaterThan(0);
    expect(saveButton().textContent).toContain('settings.mcp.save.button');
  });

  it("explains when the agent doesn't support MCP", async () => {
    api.load.mockRejectedValue(new Error('AMP does not support MCP'));
    renderWithProviders(<McpSettings />);

    await screen.findByText('settings.mcp.errors.notSupported');
    expect(
      screen.queryByLabelText('settings.mcp.labels.serverConfig')
    ).toBeNull();
    expect(saveButton().disabled).toBe(true);
  });

  it('adds a popular server to the editor without saving', async () => {
    renderWithProviders(<McpSettings />);
    await loaded();

    fireEvent.click(
      screen.getByRole('button', { name: 'Add Playwright to config' })
    );

    expect(JSON.parse(editor().value)).toEqual({
      theme: 'dark',
      mcpServers: {
        fs: { command: 'fs-mcp' },
        playwright: { command: 'npx', args: ['@playwright/mcp'] },
      },
    });
    expect(api.save).not.toHaveBeenCalled();
    expect(screen.queryByText('A browser')).not.toBeNull();
  });

  // Save writes the editor's contents to the *selected* agent's file, so after
  // a failed load there must be nothing to save.
  it("does not save one agent's servers into another's config after a failed load", async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    renderWithProviders(<McpSettings />);
    await loaded();

    api.load.mockRejectedValue(new Error('500 Internal Server Error'));
    fireEvent.change(agentSelect(), { target: { value: 'AMP' } });
    await loaded();
    await save();

    expect(api.save).not.toHaveBeenCalledWith(
      { executor: 'AMP' },
      { servers: { fs: { command: 'fs-mcp' } } }
    );
    // The failure is shown and Save is off.
    expect(screen.queryByText('settings.mcp.errors.loadFailed')).not.toBeNull();
    expect(saveButton().disabled).toBe(true);
  });

  it('ignores a load that finishes after another agent was picked', async () => {
    renderWithProviders(<McpSettings />);
    await loaded();

    // AMP's load hangs until we release it; meanwhile the user picks Claude.
    let releaseAmp: (v: unknown) => void = () => {};
    api.load.mockImplementationOnce(
      () => new Promise((resolve) => (releaseAmp = resolve))
    );
    fireEvent.change(agentSelect(), { target: { value: 'AMP' } });
    fireEvent.change(agentSelect(), { target: { value: 'CLAUDE_CODE' } });
    await loaded();
    const claudeEditor = editor().value;

    await act(async () =>
      releaseAmp({
        mcp_config: mcpConfig({ servers: { amp: { command: 'amp-only' } } }),
        config_path: '/home/x/.amp.json',
      })
    );
    expect(editor().value).toBe(claudeEditor);
    expect(editor().value).not.toContain('amp-only');
  });
});
