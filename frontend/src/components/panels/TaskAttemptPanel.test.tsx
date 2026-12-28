import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { ReactNode } from 'react';

import { makeTask } from '@/test/fixtures';
import type { WorkspaceWithSession } from '@/types/attempt';
import { useEntries } from '@/contexts/EntriesContext';
import { useRetryUi } from '@/contexts/RetryUiContext';
import TaskAttemptPanel from './TaskAttemptPanel';

// The panel's job is to give the log list and the follow-up box one shared
// entries store and retry state per attempt. The real providers run; the two
// sections are stood in for by components that write to / read from them.

vi.mock('@/contexts/ExecutionProcessesContext', () => ({
  useExecutionProcessesContext: () => ({
    executionProcessesAll: [{ id: 'p1' }, { id: 'p2' }],
  }),
}));

vi.mock('@/components/logs/VirtualizedList', () => ({
  default: function LogsStub({ attempt }: { attempt: WorkspaceWithSession }) {
    const { setEntries } = useEntries();
    const { setActiveRetryProcessId } = useRetryUi();
    return (
      <div>
        <span data-testid="logs-attempt">{attempt.id}</span>
        <button
          onClick={() =>
            setEntries([
              { type: 'STDOUT', content: 'x', patchKey: 'k' },
            ] as never)
          }
        >
          add entry
        </button>
        <button onClick={() => setActiveRetryProcessId('p1')}>retry p1</button>
      </div>
    );
  },
}));

vi.mock('@/components/tasks/TaskFollowUpSection', () => ({
  TaskFollowUpSection: ({ session }: { session?: { id: string } }) => {
    const { entries } = useEntries();
    const { isProcessGreyed } = useRetryUi();
    return (
      <div data-testid="follow-up">
        session={session?.id} entries={entries.length} greyed=
        {String(isProcessGreyed('p2'))}
      </div>
    );
  },
}));

afterEach(cleanup);

const attempt = (id: string) =>
  ({ id, session: { id: `s-${id}` } }) as WorkspaceWithSession;

const layout = ({
  logs,
  followUp,
}: {
  logs: ReactNode;
  followUp: ReactNode;
}) => (
  <>
    {logs}
    {followUp}
  </>
);

const followUp = () => screen.getByTestId('follow-up').textContent;

describe('TaskAttemptPanel', () => {
  it('waits for the attempt, then for the task', () => {
    const children = vi.fn(layout);
    render(
      <TaskAttemptPanel attempt={undefined} task={makeTask()}>
        {children}
      </TaskAttemptPanel>
    );
    expect(screen.getByText('Loading attempt...')).toBeTruthy();
    cleanup();

    render(
      <TaskAttemptPanel attempt={attempt('a1')} task={null}>
        {children}
      </TaskAttemptPanel>
    );
    expect(screen.getByText('Loading task...')).toBeTruthy();
    expect(children).not.toHaveBeenCalled();
  });

  it('hands the logs and the follow-up box to the layout', () => {
    render(
      <TaskAttemptPanel attempt={attempt('a1')} task={makeTask()}>
        {layout}
      </TaskAttemptPanel>
    );
    expect(screen.getByTestId('logs-attempt').textContent).toBe('a1');
    expect(followUp()).toContain('session=s-a1');
  });

  it('shares entries and retry state between the logs and the follow-up box', () => {
    render(
      <TaskAttemptPanel attempt={attempt('a1')} task={makeTask()}>
        {layout}
      </TaskAttemptPanel>
    );
    expect(followUp()).toContain('entries=0');
    fireEvent.click(screen.getByText('add entry'));
    expect(followUp()).toContain('entries=1');

    expect(followUp()).toContain('greyed=false');
    fireEvent.click(screen.getByText('retry p1'));
    expect(followUp()).toContain('greyed=true');
  });

  it("starts each attempt with fresh state, not the previous attempt's", () => {
    const { rerender } = render(
      <TaskAttemptPanel attempt={attempt('a1')} task={makeTask()}>
        {layout}
      </TaskAttemptPanel>
    );
    fireEvent.click(screen.getByText('add entry'));
    fireEvent.click(screen.getByText('retry p1'));

    rerender(
      <TaskAttemptPanel attempt={attempt('a2')} task={makeTask()}>
        {layout}
      </TaskAttemptPanel>
    );
    expect(screen.getByTestId('logs-attempt').textContent).toBe('a2');
    expect(followUp()).toContain('entries=0');
    expect(followUp()).toContain('session=s-a2');
    expect(followUp()).toContain('greyed=false');
  });
});
