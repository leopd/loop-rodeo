import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { HotkeysProvider, useHotkeysContext } from 'react-hotkeys-hook';
import type { QuestionSpec, ToolStatus } from 'shared/types';

import PendingApprovalEntry from './PendingApprovalEntry';
import { ApprovalFormProvider } from '@/contexts/ApprovalFormContext';
import { resetServerClockForTests } from '@/lib/serverClock';

// What matters here is the request that reaches the server: a batched question is
// answered one question at a time, and nothing may be posted until every question
// has an answer. Manual testing covered the single-question case repeatedly and
// never exercised the advance-then-submit path, which is why it lives in a test.
const respond = vi.hoisted(() => vi.fn().mockResolvedValue(undefined));

vi.mock('@/lib/api', () => ({ approvalsApi: { respond } }));

vi.mock('@/components/ui/wysiwyg', () => ({
  default: ({
    value,
    onChange,
    placeholder,
  }: {
    value?: string;
    onChange?: (v: string) => void;
    placeholder?: string;
  }) => (
    <textarea
      aria-label={placeholder}
      value={value ?? ''}
      onChange={(e) => onChange?.(e.target.value)}
    />
  ),
}));

vi.mock('@/contexts/ProjectContext', () => ({
  useProject: () => ({ projectId: 'p1' }),
}));

const pendingStatus = {
  status: 'pending_approval',
  approval_id: 'approval-1',
  requested_at: new Date(Date.now() - 1000).toISOString(),
  timeout_at: new Date(Date.now() + 3600_000).toISOString(),
} as Extract<ToolStatus, { status: 'pending_approval' }>;

const authQuestion: QuestionSpec = {
  header: 'Auth method',
  question: 'Which authentication approach?',
  options: [{ label: 'JWT' }, { label: 'Session cookies' }],
  multi_select: false,
};

const storageQuestion: QuestionSpec = {
  header: 'Storage',
  question: 'Which datastores?',
  options: [{ label: 'Postgres' }, { label: 'Redis' }],
  multi_select: true,
};

const renderEntry = (questions?: QuestionSpec[]) =>
  render(
    <ApprovalFormProvider>
      <PendingApprovalEntry
        pendingStatus={pendingStatus}
        executionProcessId="e1"
        questions={questions}
      >
        <div>body</div>
      </PendingApprovalEntry>
    </ApprovalFormProvider>
  );

const clickOption = (label: string) => {
  const button = screen
    .getAllByRole('button')
    .find((b) => b.textContent?.includes(label));
  expect(button, `no button for ${label}`).toBeTruthy();
  fireEvent.click(button!);
};

afterEach(() => {
  cleanup();
  respond.mockClear();
  resetServerClockForTests();
});

describe('answering a question from the conversation', () => {
  it('posts the chosen option as an answer, not an approval', async () => {
    renderEntry([authQuestion]);
    clickOption('JWT');

    expect(respond).toHaveBeenCalledTimes(1);
    const [approvalId, body] = respond.mock.calls[0];
    expect(approvalId).toBe('approval-1');
    expect(body.status).toEqual({
      status: 'answered',
      answers: [
        { header: 'Auth method', selected: ['JWT'], free_text: undefined },
      ],
    });
  });

  it('waits for every question in a batch before posting', async () => {
    renderEntry([authQuestion, storageQuestion]);

    // First question: answering it must advance, not submit.
    clickOption('JWT');
    expect(respond).not.toHaveBeenCalled();

    // The box now shows the second question's options.
    expect(screen.getByText(/Storage \(2\/2\)/)).toBeTruthy();

    // Second question is multi-select: accumulate, then submit explicitly.
    clickOption('Postgres');
    clickOption('Redis');
    expect(respond).not.toHaveBeenCalled();

    clickOption('Submit');
    expect(respond).toHaveBeenCalledTimes(1);
    expect(respond.mock.calls[0][1].status).toEqual({
      status: 'answered',
      answers: [
        { header: 'Auth method', selected: ['JWT'], free_text: undefined },
        {
          header: 'Storage',
          selected: ['Postgres', 'Redis'],
          free_text: undefined,
        },
      ],
    });
  });

  it('sends typed text as the answer rather than a denial reason', async () => {
    renderEntry([authQuestion]);

    clickOption('Other');
    const box = screen.getByRole('textbox');
    fireEvent.change(box, { target: { value: 'neither, use OAuth' } });
    clickOption('Send answer');

    expect(respond).toHaveBeenCalledTimes(1);
    const body = respond.mock.calls[0][1];
    // Regression: this used to post status 'denied', which the agent reads as a
    // refusal rather than an answer.
    expect(body.status.status).toBe('answered');
    expect(body.status.answers[0].free_text).toBe('neither, use OAuth');
  });

  it('still approves and denies when the tool is not a question', async () => {
    renderEntry(undefined);

    // No question means the approve/deny controls, and the prompt wording to match.
    expect(screen.getByText('Would you like to approve this?')).toBeTruthy();
    const approve = screen
      .getAllByRole('button')
      .find((b) => b.getAttribute('aria-label') === 'Approve');
    expect(approve).toBeTruthy();
    fireEvent.click(approve!);

    expect(respond).toHaveBeenCalledTimes(1);
    expect(respond.mock.calls[0][1].status).toEqual({ status: 'approved' });
  });
});

describe('the approval timeout', () => {
  const SEVEN_HOURS = 7 * 3600_000;
  const approve = () =>
    screen.getByRole('button', { name: 'Approve' }) as HTMLButtonElement;

  const renderTimingOutIn = (msOnServerClock: number) => {
    // The server set the timeout on its own clock.
    const serverNow = Date.now() - SEVEN_HOURS;
    render(
      <ApprovalFormProvider>
        <PendingApprovalEntry
          pendingStatus={{
            ...pendingStatus,
            requested_at: new Date(serverNow - 1000).toISOString(),
            timeout_at: new Date(serverNow + msOnServerClock).toISOString(),
          }}
          executionProcessId="e1"
        >
          <div>body</div>
        </PendingApprovalEntry>
      </ApprovalFormProvider>
    );
  };

  it('is measured on the server clock, not the browser one', () => {
    // A server seven hours slow: by the browser's clock this approval timed
    // out hours ago, but the server will still take an answer for an hour.
    resetServerClockForTests(-SEVEN_HOURS);
    renderTimingOutIn(3600_000);

    expect(approve().disabled).toBe(false);
  });

  it('still disables the buttons once it has passed', () => {
    resetServerClockForTests(-SEVEN_HOURS);
    renderTimingOutIn(-1000);

    expect(approve().disabled).toBe(true);
  });
});

describe('denying a request', () => {
  const button = (name: string) =>
    screen.getByRole('button', { name }) as HTMLButtonElement;
  const reasonBox = () => screen.getByRole('textbox');

  it('sends the typed reason with the denial', () => {
    renderEntry(undefined);
    fireEvent.click(button('Deny'));
    expect(screen.queryByText('Would you like to approve this?')).toBeNull();
    fireEvent.change(reasonBox(), { target: { value: '  use pnpm  ' } });
    // The form's own Deny button submits.
    fireEvent.click(screen.getByText('Deny', { selector: 'button' }));

    expect(respond).toHaveBeenCalledWith('approval-1', {
      execution_process_id: 'e1',
      status: { status: 'denied', reason: 'use pnpm' },
    });
  });

  it('falls back to a stock reason when none is typed', () => {
    renderEntry(undefined);
    fireEvent.click(button('Deny'));
    fireEvent.click(screen.getByText('Deny', { selector: 'button' }));
    expect(respond.mock.calls[0][1].status).toEqual({
      status: 'denied',
      reason: 'User denied this tool use request.',
    });
  });

  it('goes back to approve/deny on cancel without responding', () => {
    renderEntry(undefined);
    fireEvent.click(button('Deny'));
    fireEvent.click(button('Cancel'));
    expect(screen.getByText('Would you like to approve this?')).toBeTruthy();
    expect(respond).not.toHaveBeenCalled();
  });

  it('shows a failed response and lets the user try again', async () => {
    const err = vi.spyOn(console, 'error').mockImplementation(() => {});
    respond.mockRejectedValueOnce(new Error('server gone'));
    renderEntry(undefined);
    await act(async () => {
      fireEvent.click(button('Approve'));
    });
    expect(screen.getByRole('alert').textContent).toBe('server gone');
    expect(button('Approve').disabled).toBe(false);

    await act(async () => {
      fireEvent.click(button('Approve'));
    });
    expect(respond).toHaveBeenCalledTimes(2);
    expect(screen.queryByRole('alert')).toBeNull();
    // Answered: the buttons lock.
    expect(button('Approve').disabled).toBe(true);
    err.mockRestore();
  });

  it('uses a generic message when the failure is not an Error', async () => {
    const err = vi.spyOn(console, 'error').mockImplementation(() => {});
    respond.mockRejectedValueOnce('nope');
    renderEntry(undefined);
    await act(async () => {
      fireEvent.click(button('Approve'));
    });
    expect(screen.getByRole('alert').textContent).toBe(
      'Failed to send response'
    );
    err.mockRestore();
  });

  it('refuses to respond without an execution process', () => {
    render(
      <ApprovalFormProvider>
        <PendingApprovalEntry pendingStatus={pendingStatus}>
          <div>body</div>
        </PendingApprovalEntry>
      </ApprovalFormProvider>
    );
    fireEvent.click(button('Approve'));
    expect(screen.getByRole('alert').textContent).toBe(
      'Missing executionProcessId'
    );
    expect(respond).not.toHaveBeenCalled();
  });
});

describe('question edge cases', () => {
  it('deselects a multi-select option clicked twice', () => {
    renderEntry([storageQuestion]);
    const submit = () =>
      screen.getByRole('button', { name: 'Submit' }) as HTMLButtonElement;
    expect(submit().disabled).toBe(true);
    clickOption('Postgres');
    expect(submit().disabled).toBe(false);
    clickOption('Postgres');
    expect(submit().disabled).toBe(true);
  });

  it('shows a failed answer', async () => {
    const err = vi.spyOn(console, 'error').mockImplementation(() => {});
    respond.mockRejectedValueOnce(new Error('too late'));
    renderEntry([authQuestion]);
    await act(async () => {
      clickOption('JWT');
    });
    expect(screen.getByRole('alert').textContent).toBe('too late');
    err.mockRestore();
  });

  it('refuses to answer without an execution process', () => {
    render(
      <ApprovalFormProvider>
        <PendingApprovalEntry
          pendingStatus={pendingStatus}
          questions={[authQuestion]}
        >
          <div>body</div>
        </PendingApprovalEntry>
      </ApprovalFormProvider>
    );
    clickOption('JWT');
    expect(screen.getByRole('alert').textContent).toBe(
      'Missing executionProcessId'
    );
  });

  it('never times out a question', () => {
    vi.useFakeTimers();
    try {
      render(
        <ApprovalFormProvider>
          <PendingApprovalEntry
            pendingStatus={{
              ...pendingStatus,
              timeout_at: new Date(Date.now() - 1000).toISOString(),
            }}
            executionProcessId="e1"
            questions={[authQuestion]}
          >
            <div>body</div>
          </PendingApprovalEntry>
        </ApprovalFormProvider>
      );
      act(() => {
        vi.advanceTimersByTime(5000);
      });
      clickOption('JWT');
      expect(respond).toHaveBeenCalledTimes(1);
    } finally {
      vi.useRealTimers();
    }
  });
});

describe('the approval countdown', () => {
  it('disables the buttons when the timeout passes while on screen', () => {
    vi.useFakeTimers();
    try {
      render(
        <ApprovalFormProvider>
          <PendingApprovalEntry
            pendingStatus={{
              ...pendingStatus,
              timeout_at: new Date(Date.now() + 2500).toISOString(),
            }}
            executionProcessId="e1"
          >
            <div>body</div>
          </PendingApprovalEntry>
        </ApprovalFormProvider>
      );
      const approve = () =>
        screen.getByRole('button', { name: 'Approve' }) as HTMLButtonElement;
      expect(approve().disabled).toBe(false);
      act(() => {
        vi.advanceTimersByTime(1000);
      });
      expect(approve().disabled).toBe(false);
      act(() => {
        vi.advanceTimersByTime(2000);
      });
      expect(approve().disabled).toBe(true);
    } finally {
      vi.useRealTimers();
    }
  });
});

describe('keyboard', () => {
  function Scopes() {
    const { activeScopes } = useHotkeysContext();
    return <output data-testid="scopes">{activeScopes.join(' ')}</output>;
  }
  const scopes = () => screen.getByTestId('scopes').textContent!.split(' ');

  const tree = (initial: string[], showEntry: boolean) => (
    <HotkeysProvider initiallyActiveScopes={initial}>
      <Scopes />
      <ApprovalFormProvider>
        {showEntry && (
          <PendingApprovalEntry
            pendingStatus={pendingStatus}
            executionProcessId="e1"
          >
            <div>body</div>
          </PendingApprovalEntry>
        )}
      </ApprovalFormProvider>
    </HotkeysProvider>
  );
  const renderWithHotkeys = (initial = ['kanban']) =>
    render(tree(initial, true));

  it('takes over the keyboard from the board while awaiting an answer', () => {
    renderWithHotkeys();
    expect(scopes()).toContain('approvals');
    expect(scopes()).not.toContain('kanban');
  });

  it('approves on Enter and hands the keyboard back', async () => {
    renderWithHotkeys();
    await act(async () => {
      fireEvent.keyDown(document.body, { key: 'Enter', code: 'Enter' });
    });
    expect(respond).toHaveBeenCalledWith('approval-1', {
      execution_process_id: 'e1',
      status: { status: 'approved' },
    });
    expect(scopes()).not.toContain('approvals');
    expect(scopes()).toContain('kanban');
  });

  it('submits the denial on Cmd+Enter while typing a reason', async () => {
    renderWithHotkeys();
    fireEvent.click(screen.getByRole('button', { name: 'Deny' }));
    fireEvent.change(screen.getByRole('textbox'), {
      target: { value: 'not now' },
    });
    await act(async () => {
      fireEvent.keyDown(screen.getByRole('textbox'), {
        key: 'Enter',
        code: 'Enter',
        metaKey: true,
      });
    });
    expect(respond.mock.calls[0][1].status).toEqual({
      status: 'denied',
      reason: 'not now',
    });
  });

  it('leaves the keyboard alone while a dialog is open', () => {
    renderWithHotkeys(['dialog']);
    expect(scopes()).not.toContain('approvals');
  });

  it('gives the keyboard back to the board when it goes away', () => {
    const { rerender } = renderWithHotkeys();
    expect(scopes()).toContain('approvals');
    rerender(tree(['kanban'], false));
    expect(scopes()).not.toContain('approvals');
    expect(scopes()).toContain('kanban');
  });
});
