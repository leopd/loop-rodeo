import { describe, expect, it } from 'vitest';
import type {
  AttachedLooptag,
  LooptagEvent,
  LooptagSummary,
  Session,
} from 'shared/types';
import {
  attachOptions,
  describeEvent,
  describeModelProblem,
  isWarningEvent,
  looptagSessions,
  pickMainSession,
  scopeLabel,
} from './looptags';

function session(id: string, looptag: string | null, at: string): Session {
  return {
    id,
    workspace_id: 'w',
    executor: 'CLAUDE_CODE',
    looptag_name: looptag,
    looptag_attachment_id: looptag ? `a-${looptag}` : null,
    created_at: at,
    updated_at: at,
  };
}

function summary(
  name: string,
  over: Partial<LooptagSummary> = {}
): LooptagSummary {
  return {
    name,
    qualified_name: `builtin:${name}`,
    scope: { kind: 'builtin' },
    description: null,
    model: null,
    shadowed_by: null,
    error: null,
    hooks: ['turn_end'],
    ...over,
  };
}

function event(over: Partial<LooptagEvent>): LooptagEvent {
  return {
    id: 'e',
    task_id: 't',
    kind: 'fired',
    looptag_name: 'review',
    actor_session_id: null,
    session_id: null,
    detail: {},
    created_at: '2026-12-29T00:00:00Z',
    ...over,
  };
}

describe('pickMainSession', () => {
  it('skips looptag agents even when one is listed first', () => {
    const sessions = [
      session('l', 'review', '2026-12-29T02:00:00Z'),
      session('m', null, '2026-12-29T01:00:00Z'),
    ];
    expect(pickMainSession(sessions)?.id).toBe('m');
  });

  it('is undefined when only looptag agents exist', () => {
    expect(
      pickMainSession([session('l', 'review', '2026-12-29T00:00:00Z')])
    ).toBe(undefined);
  });
});

describe('looptagSessions', () => {
  it('lists looptag agents newest first and drops main sessions', () => {
    const ids = looptagSessions([
      session('old', 'review', '2026-12-29T01:00:00Z'),
      session('m', null, '2026-12-29T03:00:00Z'),
      session('new', 'tests', '2026-12-29T02:00:00Z'),
    ]).map((s) => s.id);
    expect(ids).toEqual(['new', 'old']);
  });
});

describe('scopeLabel', () => {
  it('names the repo of a project definition', () => {
    expect(scopeLabel({ kind: 'project', repo: 'app' })).toBe('project (app)');
    expect(scopeLabel({ kind: 'builtin' })).toBe('built-in');
    expect(scopeLabel({ kind: 'user' })).toBe('user');
  });
});

describe('attachOptions', () => {
  it('offers winners by plain name, shadowed ones by qualified name, and hides what is attached or broken', () => {
    const available = [
      summary('review', {
        qualified_name: 'user:review',
        scope: { kind: 'user' },
      }),
      summary('review', { shadowed_by: 'user' }),
      summary('plan'),
      summary('broken', { error: 'bad yaml' }),
    ];
    const attached = [{ name: 'plan' } as AttachedLooptag];
    expect(attachOptions(available, attached).map((o) => o.name)).toEqual([
      'review',
      'builtin:review',
    ]);
  });
});

describe('describeModelProblem', () => {
  it('says which alias needs mapping', () => {
    expect(
      describeModelProblem({ kind: 'unmapped', alias: 'strong' })
    ).toContain('"strong"');
  });
});

describe('describeEvent', () => {
  it('describes a firing that started an agent, with its count', () => {
    const text = describeEvent(
      event({
        session_id: 's',
        detail: { trigger: 'turn_end', firing: 2, max_firings: 4 },
      })
    );
    expect(text).toBe(
      'review fired on turn end (2/4): started a looptag agent'
    );
  });

  it('describes a main-session firing and an attach by another looptag', () => {
    expect(
      describeEvent(event({ detail: { trigger: 'timer', session: 'main' } }))
    ).toContain('queued a message for the main agent');
    expect(
      describeEvent(
        event({
          kind: 'attached',
          looptag_name: 'implement',
          actor_session_id: 's',
          detail: { by_looptag: 'plan' },
        })
      )
    ).toBe('implement attached by looptag plan');
  });

  it('pluralises deliveries and flags the events that need attention', () => {
    expect(
      describeEvent(event({ kind: 'delivered', detail: { count: 1 } }))
    ).toBe('1 looptag message delivered to the main agent');
    expect(isWarningEvent(event({ kind: 'paused' }))).toBe(true);
    expect(isWarningEvent(event({ kind: 'fired' }))).toBe(false);
  });
});
