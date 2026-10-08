import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { NormalizedEntry, QuestionSpec } from 'shared/types';

import DisplayConversationEntry from './DisplayConversationEntry';
import { ApprovalFormProvider } from '@/contexts/ApprovalFormContext';

// The bug this guards against was never in the question logic — it was that the
// classic renderer had no branch for `user_question` at all, so the question fell
// through to the generic tool card and the text was effectively invisible. So the
// thing worth asserting is that the question and its options actually reach the
// DOM through the real renderer, not that some card component works in isolation.

vi.mock('react-i18next', async (importOriginal) => ({
  ...(await importOriginal<typeof import('react-i18next')>()),
  useTranslation: () => ({ t: (key: string) => key }),
}));

// WYSIWYGEditor pulls in a heavy editor stack that has nothing to do with this.
// It stands in as a plain textarea so the free-text answer path is drivable.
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
      aria-label={placeholder ?? 'editor'}
      value={value ?? ''}
      onChange={(e) => onChange?.(e.target.value)}
    />
  ),
}));

vi.mock('@/contexts/ProjectContext', () => ({
  useProject: () => ({ projectId: 'p1' }),
}));

const api = vi.hoisted(() => ({ respond: vi.fn() }));

vi.mock('@/lib/api', () => ({
  approvalsApi: { respond: api.respond },
}));

const questionEntry = (
  questions: QuestionSpec[],
  status: NormalizedEntry['entry_type'] extends never ? never : any = {
    status: 'created',
  }
): NormalizedEntry => ({
  timestamp: null,
  content: questions.map((q) => q.question).join('\n'),
  entry_type: {
    type: 'tool_use',
    tool_name: 'AskUserQuestion',
    action_type: { action: 'user_question', questions },
    status,
  },
});

const authQuestion: QuestionSpec = {
  header: 'Auth method',
  question: 'Which authentication approach do you want?',
  options: [
    { label: 'JWT', description: 'Stateless tokens' },
    { label: 'Session cookies' },
  ],
  multi_select: false,
};

const storageQuestion: QuestionSpec = {
  header: 'Storage',
  question: 'Which datastores should we use?',
  options: [{ label: 'Postgres' }],
  multi_select: true,
};

// Expansion state is keyed by entry and lives in a module-level store, so each
// test needs its own key or a collapse in one leaks into the next.
const renderEntry = (entry: NormalizedEntry, expansionKey = 'k1') =>
  render(
    <ApprovalFormProvider>
      <DisplayConversationEntry
        entry={entry}
        expansionKey={expansionKey}
        executionProcessId="e1"
      />
    </ApprovalFormProvider>
  );

const pending = {
  status: 'pending_approval',
  approval_id: 'a1',
  requested_at: new Date().toISOString(),
  timeout_at: new Date(Date.now() + 3600_000).toISOString(),
};

/** The option buttons the answer form renders, labelled "1. JWT" etc. */
const option = (label: string) =>
  screen.getByRole('button', { name: new RegExp(`\\d+\\. ${label}$`) });

// Globals are disabled in this repo, so Testing Library's automatic cleanup
// never registers and renders would otherwise leak between tests.
afterEach(() => {
  cleanup();
  api.respond.mockReset();
});

describe('user_question rendering in the classic conversation', () => {
  it('shows the question text and every option', () => {
    renderEntry(questionEntry([authQuestion], pending), 'single');

    expect(
      screen.getByText('Which authentication approach do you want?')
    ).toBeTruthy();
    expect(screen.getByText('JWT')).toBeTruthy();
    expect(screen.getByText('Session cookies')).toBeTruthy();
    // Descriptions matter: they are how the user tells the options apart.
    expect(screen.getByText(/Stateless tokens/)).toBeTruthy();
  });

  // The state that actually matters: a question is only worth reading while it
  // is awaiting an answer.
  it('shows the question while it is pending an answer', () => {
    renderEntry(
      questionEntry([authQuestion], {
        status: 'pending_approval',
        approval_id: 'a1',
        requested_at: new Date().toISOString(),
        timeout_at: new Date(Date.now() + 3600_000).toISOString(),
      })
    );

    expect(
      screen.getByText('Which authentication approach do you want?')
    ).toBeTruthy();
  });

  // A pending question is pinned open: it is the one thing on screen the user
  // has to act on, so no persisted collapse state may hide it. This is the
  // failure mode that survived two rounds of manual testing.
  it('shows a pending question even if its card was previously collapsed', () => {
    // Collapse the card through the UI first, which is what persists the
    // preference for this entry's key.
    const first = renderEntry(
      questionEntry([authQuestion], { status: 'answered', answer: 'JWT' }),
      'collapse-me'
    );
    const header = first.container.querySelector(
      '.rounded-sm > button'
    ) as HTMLElement;
    expect(header).toBeTruthy();
    fireEvent.click(header);
    expect(
      screen.queryByText('Which authentication approach do you want?')
    ).toBeNull();
    cleanup();

    // Now the same question comes back awaiting an answer.
    renderEntry(
      questionEntry([authQuestion], {
        status: 'pending_approval',
        approval_id: 'a1',
        requested_at: new Date().toISOString(),
        timeout_at: new Date(Date.now() + 3600_000).toISOString(),
      }),
      'collapse-me'
    );

    expect(
      screen.getByText('Which authentication approach do you want?')
    ).toBeTruthy();
  });

  // The first live failure: the question reached the UI as a generic permission
  // request with checkmark/X controls, and approving it discarded the answer.
  it('does not show a question card without the controls that answer it', () => {
    // Live failure: the question tool was normalized as user_question with
    // status created. The card showed the question and a numbered list of
    // options, and the option buttons never mounted.
    renderEntry(questionEntry([authQuestion]), 'created-no-buttons');

    // The description is only rendered by the question card's option list,
    // not by the tool-row summary. That list without a button is the bug.
    const sawOptionList = screen.queryByText(/Stateless tokens/);
    const answerButton = screen.queryByRole('button', { name: /JWT/ });
    expect(Boolean(sawOptionList) && !answerButton).toBe(false);
  });

  it('offers answer controls rather than approve/deny', () => {
    renderEntry(
      questionEntry([authQuestion], {
        status: 'pending_approval',
        approval_id: 'a1',
        requested_at: new Date().toISOString(),
        timeout_at: new Date(Date.now() + 3600_000).toISOString(),
      }),
      'controls'
    );

    expect(screen.queryByText('Would you like to approve this?')).toBeNull();
    // The options are offered as buttons to pick from.
    const buttons = screen.getAllByRole('button').map((b) => b.textContent);
    expect(buttons.some((t) => t?.includes('JWT'))).toBe(true);
    expect(buttons.some((t) => t?.includes('Session cookies'))).toBe(true);
  });

  it('offers no collapse control while an answer is outstanding', () => {
    const { container } = renderEntry(
      questionEntry([authQuestion], {
        status: 'pending_approval',
        approval_id: 'a1',
        requested_at: new Date().toISOString(),
        timeout_at: new Date(Date.now() + 3600_000).toISOString(),
      })
    );

    // The card header is a plain div, not a toggle, so the question cannot be
    // collapsed out of view while it is waiting on the user.
    expect(container.querySelector('.rounded-sm > button')).toBeNull();
  });

  it('shows every question in a batched call, not just the first', () => {
    renderEntry(
      questionEntry([authQuestion, storageQuestion], pending),
      'batch'
    );

    expect(
      screen.getByText('Which authentication approach do you want?')
    ).toBeTruthy();
    expect(screen.getByText('Which datastores should we use?')).toBeTruthy();
    // Both questions' options must be present, or the later ones are
    // unanswerable — the original batching bug.
    expect(screen.getByText('JWT')).toBeTruthy();
    expect(screen.getByText('Postgres')).toBeTruthy();
  });
});

// Being able to *see* the question is only half of it: the card is useless if
// the answer never reaches the agent. These drive the form end to end, through
// the real renderer, and assert on the request that goes out.
describe('answering a pending question', () => {
  const sent = () => api.respond.mock.calls[0];

  it('sends the chosen option', async () => {
    renderEntry(questionEntry([authQuestion], pending), 'answer-single');

    await act(async () => option('JWT').click());

    expect(api.respond).toHaveBeenCalledTimes(1);
    expect(sent()[0]).toBe('a1');
    expect(sent()[1]).toMatchObject({
      execution_process_id: 'e1',
      status: {
        status: 'answered',
        answers: [{ header: 'Auth method', selected: ['JWT'] }],
      },
    });
  });

  it('stays answerable when the card was collapsed before the question came in', async () => {
    // The companion of the visibility case above. Pinning the card open is only
    // worth anything if the form underneath it still works.
    const first = renderEntry(
      questionEntry([authQuestion], { status: 'answered', answer: 'JWT' }),
      'answer-collapsed'
    );
    fireEvent.click(first.container.querySelector('.rounded-sm > button')!);
    cleanup();

    renderEntry(questionEntry([authQuestion], pending), 'answer-collapsed');
    await act(async () => option('JWT').click());

    expect(sent()[1].status.answers).toEqual([
      { header: 'Auth method', selected: ['JWT'], free_text: undefined },
    ]);
  });

  it('waits for Submit on a multi-select question', async () => {
    renderEntry(questionEntry([storageQuestion], pending), 'answer-multi');

    // Picking an option only selects it — a multi-select answer isn't complete
    // until the user says so.
    await act(async () => option('Postgres').click());
    expect(api.respond).not.toHaveBeenCalled();

    await act(async () =>
      screen.getByRole('button', { name: 'Submit' }).click()
    );

    expect(sent()[1].status.answers).toEqual([
      { header: 'Storage', selected: ['Postgres'], free_text: undefined },
    ]);
  });

  it('sends a typed answer through the "Other…" path', async () => {
    renderEntry(questionEntry([authQuestion], pending), 'answer-other');

    await act(async () =>
      screen.getByRole('button', { name: 'Other…' }).click()
    );
    fireEvent.change(screen.getByRole('textbox'), {
      target: { value: 'mTLS, actually' },
    });
    await act(async () =>
      screen.getByRole('button', { name: 'Send answer' }).click()
    );

    expect(sent()[1].status.answers).toEqual([
      { header: 'Auth method', selected: [], free_text: 'mTLS, actually' },
    ]);
  });

  it('collects a batch one question at a time and sends them together', async () => {
    renderEntry(
      questionEntry([authQuestion, storageQuestion], pending),
      'answer-batch'
    );

    expect(screen.getByText(/Auth method \(1\/2\)/)).toBeTruthy();
    await act(async () => option('JWT').click());

    // Answering the first must not report anything yet — the agent is waiting
    // on the whole batch.
    expect(api.respond).not.toHaveBeenCalled();
    expect(screen.getByText(/Storage \(2\/2\)/)).toBeTruthy();

    await act(async () => option('Postgres').click());
    await act(async () =>
      screen.getByRole('button', { name: 'Submit' }).click()
    );

    expect(api.respond).toHaveBeenCalledTimes(1);
    expect(sent()[1].status.answers).toEqual([
      { header: 'Auth method', selected: ['JWT'], free_text: undefined },
      { header: 'Storage', selected: ['Postgres'], free_text: undefined },
    ]);
  });

  it('offers no form once the question has been answered', () => {
    renderEntry(
      questionEntry([authQuestion], { status: 'answered', answer: 'JWT' }),
      'answered'
    );

    expect(screen.queryByRole('button', { name: /JWT/ })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Other…' })).toBeNull();
  });

  it('surfaces a failure instead of pretending the answer landed', async () => {
    api.respond.mockRejectedValueOnce(new Error('network is down'));
    renderEntry(questionEntry([authQuestion], pending), 'answer-fails');

    await act(async () => option('JWT').click());

    expect(screen.getByRole('alert').textContent).toContain('network is down');
  });
});
