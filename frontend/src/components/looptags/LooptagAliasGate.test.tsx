import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { ModelAliasState } from 'shared/types';

const state = vi.hoisted(() => ({
  enabled: true,
  data: undefined as ModelAliasState | undefined,
}));
const setAlias = vi.hoisted(() => vi.fn());

vi.mock('react-i18next', () => ({
  useTranslation: () => ({ t: (key: string) => key }),
}));
vi.mock('@/components/ConfigProvider', () => ({
  useUserSystem: () => ({
    profiles: {},
    config: {
      looptags_enabled: state.enabled,
      executor_profile: { executor: 'CLAUDE_CODE', variant: null },
    },
  }),
}));
vi.mock('@/components/settings/ExecutorProfileSelector', () => ({
  default: () => <div>profile selector</div>,
}));
vi.mock('@/hooks/useLooptags', () => ({
  useModelAliases: () => ({ data: state.data }),
  useSetModelAlias: () => ({ mutate: setAlias, isPending: false }),
}));

import { LooptagAliasGate } from './LooptagAliasGate';

const waiting: ModelAliasState = {
  aliases: [],
  needed: [
    {
      alias: 'strong',
      broken: false,
      task_id: 't',
      task_title: 'Fix login',
      looptag: 'review',
    },
  ],
};

beforeEach(() => {
  state.enabled = true;
  state.data = waiting;
  setAlias.mockReset();
});
afterEach(cleanup);

describe('LooptagAliasGate', () => {
  it('asks for a model when a firing waits on an alias, and saves the choice', () => {
    render(<LooptagAliasGate />);
    expect(screen.getByText('aliasDialog.title')).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: 'aliasDialog.save' }));
    expect(setAlias).toHaveBeenCalledWith({
      alias: 'strong',
      profile: { executor: 'CLAUDE_CODE', variant: null },
    });
  });

  it('cannot be dismissed with Escape', () => {
    render(<LooptagAliasGate />);
    fireEvent.keyDown(document, { key: 'Escape' });
    expect(screen.getByText('aliasDialog.title')).toBeTruthy();
  });

  it('stays away when nothing is waiting or looptags are off', () => {
    state.data = { aliases: [], needed: [] };
    render(<LooptagAliasGate />);
    expect(screen.queryByText('aliasDialog.title')).toBeNull();
    cleanup();

    state.data = waiting;
    state.enabled = false;
    render(<LooptagAliasGate />);
    expect(screen.queryByText('aliasDialog.title')).toBeNull();
  });
});
