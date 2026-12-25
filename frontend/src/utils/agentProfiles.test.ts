import { describe, expect, it } from 'vitest';
import { cloneDeep } from 'lodash';
import { BaseCodingAgent } from 'shared/types';
import type { ExecutorConfig, ExecutorConfigs } from 'shared/types';
import {
  selectExecutor,
  withExecutorConfig,
  withNewConfiguration,
  withoutConfiguration,
} from './agentProfiles';

const CLAUDE = BaseCodingAgent.CLAUDE_CODE;
const AMP = BaseCodingAgent.AMP;

const doc = (): ExecutorConfigs =>
  ({
    executors: {
      CLAUDE_CODE: {
        DEFAULT: { CLAUDE_CODE: { model: 'sonnet' } },
        PLAN: { CLAUDE_CODE: { plan: true, model: 'opus' } },
      },
      AMP: { DEFAULT: { AMP: {} } },
    },
  }) as unknown as ExecutorConfigs;

describe('withExecutorConfig', () => {
  it('replaces one configuration and keeps the rest', () => {
    const before = doc();
    const after = withExecutorConfig(before, 'CLAUDE_CODE', 'PLAN', {
      plan: false,
    });

    expect(after).toEqual({
      executors: {
        CLAUDE_CODE: {
          DEFAULT: { CLAUDE_CODE: { model: 'sonnet' } },
          PLAN: { CLAUDE_CODE: { plan: false } },
        },
        AMP: { DEFAULT: { AMP: {} } },
      },
    });
    expect(before).toEqual(doc());
  });

  it('adds an executor the document did not have', () => {
    const after = withExecutorConfig(doc(), 'GEMINI', 'DEFAULT', { x: 1 });
    expect(after.executors.GEMINI).toEqual({ DEFAULT: { GEMINI: { x: 1 } } });
    expect(after.executors.AMP).toEqual(doc().executors.AMP);
  });
});

describe('withNewConfiguration', () => {
  it('starts empty when not cloning', () => {
    const after = withNewConfiguration(doc(), 'CLAUDE_CODE', 'FAST');
    expect(after.executors.CLAUDE_CODE?.FAST).toEqual({ CLAUDE_CODE: {} });
    expect(Object.keys(after.executors.CLAUDE_CODE ?? {})).toEqual([
      'DEFAULT',
      'PLAN',
      'FAST',
    ]);
  });

  it('copies the settings of the configuration it clones', () => {
    const after = withNewConfiguration(doc(), 'CLAUDE_CODE', 'FAST', 'PLAN');
    expect(after.executors.CLAUDE_CODE?.FAST).toEqual({
      CLAUDE_CODE: { plan: true, model: 'opus' },
    });
  });

  it('starts empty when the clone source does not exist', () => {
    const after = withNewConfiguration(doc(), 'CLAUDE_CODE', 'FAST', 'NOPE');
    expect(after.executors.CLAUDE_CODE?.FAST).toEqual({ CLAUDE_CODE: {} });
  });
});

describe('withoutConfiguration', () => {
  it('removes the configuration', () => {
    const before = doc();
    const after = withoutConfiguration(before, CLAUDE, 'PLAN');
    expect(after?.executors.CLAUDE_CODE).toEqual({
      DEFAULT: { CLAUDE_CODE: { model: 'sonnet' } },
    });
    expect(after?.executors.AMP).toEqual(doc().executors.AMP);
    expect(before).toEqual(doc());
  });

  it("refuses to remove an executor's last configuration", () => {
    expect(withoutConfiguration(doc(), AMP, 'DEFAULT')).toBeNull();
  });

  it('refuses a configuration that does not exist', () => {
    expect(withoutConfiguration(doc(), CLAUDE, 'NOPE')).toBeNull();
    expect(
      withoutConfiguration(doc(), BaseCodingAgent.GEMINI, 'DEFAULT')
    ).toBeNull();
  });
});

describe('selectExecutor', () => {
  const profiles = {
    CLAUDE_CODE: { DEFAULT: {}, PLAN: {} },
    AMP: { DEFAULT: {} },
    CODEX: { PLAN: {} },
  } as unknown as Record<string, ExecutorConfig>;

  it('keeps the variant when the new agent has one of that name', () => {
    expect(
      selectExecutor(profiles, { executor: CLAUDE, variant: 'PLAN' }, 'CODEX')
    ).toEqual({ executor: 'CODEX', variant: 'PLAN' });
  });

  it("falls back to the agent's default when it lacks the variant", () => {
    expect(
      selectExecutor(profiles, { executor: CLAUDE, variant: 'PLAN' }, 'AMP')
    ).toEqual({ executor: 'AMP', variant: null });
  });

  it('starts from the default when nothing was chosen', () => {
    expect(selectExecutor(profiles, null, 'AMP')).toEqual({
      executor: 'AMP',
      variant: null,
    });
    expect(
      selectExecutor(profiles, { executor: CLAUDE, variant: null }, 'CODEX')
    ).toEqual({ executor: 'CODEX', variant: null });
  });

  it('works before profiles have loaded', () => {
    expect(
      selectExecutor(null, { executor: CLAUDE, variant: 'PLAN' }, 'AMP')
    ).toEqual({ executor: 'AMP', variant: null });
  });

  it('does not touch its inputs', () => {
    const snapshot = cloneDeep(profiles);
    selectExecutor(profiles, { executor: CLAUDE, variant: 'PLAN' }, 'AMP');
    expect(profiles).toEqual(snapshot);
  });
});
