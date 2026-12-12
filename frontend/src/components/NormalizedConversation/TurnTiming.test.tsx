import { act, cleanup, render } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { ExecutionProcessStatus, type ExecutionProcess } from 'shared/types';

import { TurnCollapseProvider } from '@/contexts/TurnCollapseContext';

const processes = vi.hoisted(() => ({
  byId: {} as Record<string, ExecutionProcess>,
}));
vi.mock('@/contexts/ExecutionProcessesContext', () => ({
  useExecutionProcessesContext: () => ({
    executionProcessesByIdAll: processes.byId,
  }),
}));

vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    t: (key: string, opts?: Record<string, string>) =>
      opts ? `${key} ${JSON.stringify(opts)}` : key,
  }),
}));

import { PromptTime, RunningFor, TurnEnd } from './TurnTiming';

const NOW = new Date('2026-06-01T12:00:00Z');

const setProcess = (
  status: ExecutionProcessStatus,
  started_at: string,
  completed_at: string | null = null
) => {
  processes.byId = {
    p1: { id: 'p1', status, started_at, completed_at } as ExecutionProcess,
  };
};

beforeEach(() => {
  vi.useFakeTimers({ now: NOW });
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  processes.byId = {};
});

describe('PromptTime', () => {
  it('shows when the prompt was sent', () => {
    setProcess(
      ExecutionProcessStatus.completed,
      '2026-06-01T11:00:00Z',
      '2026-06-01T11:10:00Z'
    );
    const { container } = render(<PromptTime processId="p1" />);

    expect(container.textContent).toBe('1h ago');
  });

  it('shows nothing for an unknown process', () => {
    const { container } = render(<PromptTime processId="missing" />);

    expect(container.innerHTML).toBe('');
  });
});

describe('TurnEnd', () => {
  const renderEnd = (rowKey: string) =>
    render(
      <TurnCollapseProvider
        turns={undefined}
        turnEnds={new Map([['a2', 'p1']])}
      >
        <TurnEnd rowKey={rowKey} />
      </TurnCollapseProvider>
    );

  it.each([
    [ExecutionProcessStatus.completed, 'conversation.turn.completed'],
    [ExecutionProcessStatus.failed, 'conversation.turn.failed'],
    [ExecutionProcessStatus.killed, 'conversation.turn.killed'],
  ])('says when a %s run ended and how long it took', (status, key) => {
    setProcess(status, '2026-06-01T11:40:00Z', '2026-06-01T11:52:30Z');
    const { container } = renderEnd('a2');

    expect(container.textContent).toBe(
      `${key} {"ago":"7m ago","duration":"12m"}`
    );
    expect(container.querySelector('time')?.getAttribute('dateTime')).toBe(
      '2026-06-01T11:52:30Z'
    );
  });

  it('keeps "ago" current', () => {
    setProcess(
      ExecutionProcessStatus.completed,
      '2026-06-01T11:40:00Z',
      '2026-06-01T11:52:30Z'
    );
    const { container } = renderEnd('a2');

    act(() => {
      vi.advanceTimersByTime(5 * 60_000);
    });

    expect(container.textContent).toContain('"ago":"12m ago"');
  });

  it('shows nothing on a row that does not end a turn', () => {
    setProcess(
      ExecutionProcessStatus.completed,
      '2026-06-01T11:40:00Z',
      '2026-06-01T11:52:30Z'
    );

    expect(renderEnd('a1').container.innerHTML).toBe('');
  });

  it('shows nothing while the run is still going', () => {
    setProcess(ExecutionProcessStatus.running, '2026-06-01T11:40:00Z');

    expect(renderEnd('a2').container.innerHTML).toBe('');
  });
});

describe('RunningFor', () => {
  it('counts up while the run is going', () => {
    setProcess(ExecutionProcessStatus.running, '2026-06-01T11:59:15Z');
    const { container } = render(<RunningFor processId="p1" />);

    expect(container.textContent).toBe(
      'conversation.turn.runningFor {"duration":"45s"}'
    );

    act(() => {
      vi.advanceTimersByTime(20_000);
    });

    expect(container.textContent).toBe(
      'conversation.turn.runningFor {"duration":"1m"}'
    );
  });

  it('shows nothing once the run has ended', () => {
    setProcess(
      ExecutionProcessStatus.completed,
      '2026-06-01T11:00:00Z',
      '2026-06-01T11:10:00Z'
    );

    expect(render(<RunningFor processId="p1" />).container.innerHTML).toBe('');
  });
});
