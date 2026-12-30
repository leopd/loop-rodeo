import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type {
  AttachedLooptag,
  LooptagSummary,
  Session,
  TaskLooptags,
} from 'shared/types';

const state = vi.hoisted(() => ({
  data: undefined as TaskLooptags | undefined,
}));
const spies = vi.hoisted(() => ({
  attach: vi.fn(),
  detach: vi.fn(),
  move: vi.fn(),
}));

vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    t: (key: string, vars?: Record<string, unknown>) =>
      vars?.name ? `${key}:${vars.name}` : key,
  }),
}));
vi.mock('@/hooks/useLooptags', () => ({
  useTaskLooptags: () => ({ data: state.data }),
  useLooptagMutations: () => ({
    attach: { mutate: spies.attach, error: null },
    detach: { mutate: spies.detach, error: null },
    move: { mutate: spies.move, error: null },
  }),
  useLooptagEvents: () => ({ data: [] }),
}));

import { LooptagBar } from './LooptagBar';

function summary(
  name: string,
  over: Partial<LooptagSummary> = {}
): LooptagSummary {
  return {
    name,
    qualified_name: `builtin:${name}`,
    scope: { kind: 'builtin' },
    description: `${name} description`,
    model: null,
    shadowed_by: null,
    error: null,
    hooks: ['turn_end'],
    ...over,
  };
}

function attached(
  name: string,
  position: number,
  over: Partial<AttachedLooptag> = {}
): AttachedLooptag {
  return {
    id: `a-${name}`,
    task_id: 't',
    name,
    position,
    firings: 1,
    rested: false,
    last_fired_at: null,
    attached_by_session_id: null,
    created_at: '2026-12-29T00:00:00Z',
    definition: summary(name),
    max_firings: 4,
    model_problem: null,
    session_ids: [],
    running_session_id: null,
    ...over,
  };
}

function session(id: string, looptag: string | null): Session {
  return {
    id,
    workspace_id: 'w',
    executor: 'CLAUDE_CODE',
    looptag_name: looptag,
    looptag_attachment_id: looptag ? `a-${looptag}` : null,
    created_at: '2026-12-29T00:00:00Z',
    updated_at: '2026-12-29T00:00:00Z',
  };
}

beforeEach(() => {
  state.data = {
    enabled: true,
    attached: [attached('tests-pass', 0), attached('review', 1)],
    available: [summary('tests-pass'), summary('review'), summary('plan')],
    older_attempts: 0,
  };
  spies.attach.mockReset();
  spies.detach.mockReset();
  spies.move.mockReset();
});
afterEach(cleanup);

const open = (label: string) =>
  fireEvent.keyDown(screen.getByRole('button', { name: label }), {
    key: 'Enter',
  });

describe('LooptagBar', () => {
  it('renders nothing while looptags are turned off', () => {
    state.data = { ...state.data!, enabled: false };
    const { container } = render(<LooptagBar taskId="t" />);
    expect(container.innerHTML).toBe('');
  });

  it('shows the attached looptags in card order, numbered', () => {
    render(<LooptagBar taskId="t" />);
    const text = document.body.textContent ?? '';
    expect(text.indexOf('1tests-pass')).toBeGreaterThan(-1);
    expect(text.indexOf('1tests-pass')).toBeLessThan(text.indexOf('2review'));
  });

  it('offers only what is not attached, and attaches it', () => {
    render(<LooptagBar taskId="t" />);
    open('bar.add');
    expect(screen.queryByText('review description')).toBeNull();
    fireEvent.click(screen.getByText('plan description'));
    expect(spies.attach).toHaveBeenCalledWith('plan');
  });

  it('moves and detaches from a looptag menu', () => {
    render(<LooptagBar taskId="t" />);
    open('review');
    const earlier = screen.getByText('bar.moveLeft');
    fireEvent.click(earlier);
    expect(spies.move).toHaveBeenCalledWith({ name: 'review', position: 0 });

    open('review');
    fireEvent.click(screen.getByText('bar.detach'));
    expect(spies.detach).toHaveBeenCalledWith('review');
  });

  it('flags a looptag whose model alias is unmapped', () => {
    state.data!.attached[1] = attached('review', 1, {
      model_problem: { kind: 'unmapped', alias: 'strong' },
    });
    render(<LooptagBar taskId="t" />);
    expect(
      screen.getByLabelText('Model alias "strong" is not mapped yet')
    ).toBeTruthy();
  });

  it('gives each looptag agent a tab and switches the conversation', () => {
    const onSelect = vi.fn();
    render(
      <LooptagBar
        taskId="t"
        sessions={[session('m', null), session('s1', 'review')]}
        onSelectSession={onSelect}
      />
    );
    const tabs = screen.getAllByRole('tab');
    expect(tabs.map((t) => t.textContent)).toEqual([
      'sessions.main',
      'sessions.looptagAgent:review',
    ]);
    expect(tabs[0].getAttribute('aria-selected')).toBe('true');
    fireEvent.click(tabs[1]);
    expect(onSelect).toHaveBeenCalledWith('s1');
  });

  it('has no tabs before any looptag agent has run', () => {
    render(
      <LooptagBar
        taskId="t"
        sessions={[session('m', null)]}
        onSelectSession={() => {}}
      />
    );
    expect(screen.queryAllByRole('tab')).toHaveLength(0);
  });
});
