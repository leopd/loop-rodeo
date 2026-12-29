import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from '@testing-library/react';
import { BaseCodingAgent, DEFAULT_LR_SYSTEM_PROMPT } from 'shared/types';
import type { Config } from 'shared/types';
import { AgentInstructionsCard } from './AgentInstructionsCard';

vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    t: (key: string, opts?: { agent?: string }) =>
      opts?.agent ? `${key} ${opts.agent}` : key,
  }),
}));

const system = vi.hoisted(() => ({
  config: null as Partial<Config> | null,
  profiles: { CLAUDE_CODE: {}, AMP: {} } as Record<string, unknown>,
  updateAndSaveConfig: vi.fn(),
}));
vi.mock('@/components/ConfigProvider', () => ({
  useUserSystem: () => system,
}));

const lrPrompt = () =>
  screen.getByLabelText(
    'settings.prompts.lrSystemPrompt.label'
  ) as HTMLTextAreaElement;
const agentPrompt = (agent: string) =>
  screen.getByLabelText(
    `settings.prompts.agentPrompt.label ${agent}`
  ) as HTMLTextAreaElement;
const saveButton = () =>
  screen.getByRole('button', {
    name: 'settings.prompts.instructions.save',
  }) as HTMLButtonElement;
const save = () => act(async () => fireEvent.click(saveButton()));

beforeEach(() => {
  system.config = {
    lr_system_prompt: null,
    agent_prompts: {},
    executor_profile: { executor: BaseCodingAgent.CLAUDE_CODE, variant: null },
  };
  system.updateAndSaveConfig.mockReset().mockResolvedValue(true);
});
afterEach(cleanup);

describe('AgentInstructionsCard', () => {
  it('shows the built-in default when no LR prompt is saved', () => {
    render(<AgentInstructionsCard />);

    expect(lrPrompt().value).toBe(DEFAULT_LR_SYSTEM_PROMPT);
    expect(screen.queryByText('settings.prompts.modified')).toBeNull();
    expect(saveButton().disabled).toBe(true);
  });

  it('saves an edited LR prompt', async () => {
    render(<AgentInstructionsCard />);

    fireEvent.change(lrPrompt(), { target: { value: 'Mine' } });
    expect(screen.queryByText('settings.prompts.modified')).not.toBeNull();
    await save();

    expect(system.updateAndSaveConfig).toHaveBeenCalledWith({
      lr_system_prompt: 'Mine',
      agent_prompts: {},
    });
  });

  it('saves a reset LR prompt as unset, so it follows the default', async () => {
    system.config = { ...system.config, lr_system_prompt: 'Old edit' };
    render(<AgentInstructionsCard />);

    fireEvent.click(
      screen.getByRole('button', { name: 'settings.prompts.resetToDefault' })
    );
    await save();

    expect(system.updateAndSaveConfig).toHaveBeenCalledWith({
      lr_system_prompt: null,
      agent_prompts: {},
    });
  });

  it('edits one prompt for the whole agent and keeps the others', async () => {
    system.config = { ...system.config, agent_prompts: { AMP: 'Amp rules' } };
    render(<AgentInstructionsCard />);

    // The user's default agent is selected, though AMP sorts first.
    expect(
      screen.getByText('settings.prompts.agentPrompt.helper CLAUDE_CODE')
    ).not.toBeNull();
    fireEvent.change(agentPrompt('CLAUDE_CODE'), {
      target: { value: 'Be brief' },
    });
    await save();

    expect(system.updateAndSaveConfig).toHaveBeenCalledWith({
      lr_system_prompt: null,
      agent_prompts: { AMP: 'Amp rules', CLAUDE_CODE: 'Be brief' },
    });
  });

  it('is not dirty after typing back what was saved', () => {
    render(<AgentInstructionsCard />);

    fireEvent.change(agentPrompt('CLAUDE_CODE'), { target: { value: 'x' } });
    expect(saveButton().disabled).toBe(false);
    fireEvent.change(agentPrompt('CLAUDE_CODE'), { target: { value: '' } });

    expect(saveButton().disabled).toBe(true);
  });
});
