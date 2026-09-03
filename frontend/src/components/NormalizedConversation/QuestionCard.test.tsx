import { cleanup, fireEvent, render, screen } from '@testing-library/react';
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
vi.mock('@/components/ui/wysiwyg', () => ({
  default: ({ value }: { value?: string }) => <div>{value}</div>,
}));

vi.mock('@/contexts/ProjectContext', () => ({
  useProject: () => ({ projectId: 'p1' }),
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

// Globals are disabled in this repo, so Testing Library's automatic cleanup
// never registers and renders would otherwise leak between tests.
afterEach(cleanup);

describe('user_question rendering in the classic conversation', () => {
  it('shows the question text and every option', () => {
    renderEntry(questionEntry([authQuestion]), 'single');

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
    const first = renderEntry(questionEntry([authQuestion]), 'collapse-me');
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
    renderEntry(questionEntry([authQuestion, storageQuestion]), 'batch');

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
