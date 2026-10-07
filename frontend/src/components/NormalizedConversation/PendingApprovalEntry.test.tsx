import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { QuestionSpec, ToolStatus } from 'shared/types';

import PendingApprovalEntry from './PendingApprovalEntry';
import { ApprovalFormProvider } from '@/contexts/ApprovalFormContext';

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
