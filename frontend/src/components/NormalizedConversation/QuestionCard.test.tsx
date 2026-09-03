import { cleanup, render, screen } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { NormalizedEntry, QuestionSpec } from 'shared/types';

import DisplayConversationEntry from './DisplayConversationEntry';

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

const questionEntry = (questions: QuestionSpec[]): NormalizedEntry => ({
  timestamp: null,
  content: questions.map((q) => q.question).join('\n'),
  entry_type: {
    type: 'tool_use',
    tool_name: 'AskUserQuestion',
    action_type: { action: 'user_question', questions },
    status: { status: 'created' },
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

const renderEntry = (entry: NormalizedEntry) =>
  render(
    <DisplayConversationEntry
      entry={entry}
      expansionKey="k1"
      executionProcessId="e1"
    />
  );

// Globals are disabled in this repo, so Testing Library's automatic cleanup
// never registers and renders would otherwise leak between tests.
afterEach(cleanup);

describe('user_question rendering in the classic conversation', () => {
  it('shows the question text and every option', () => {
    renderEntry(questionEntry([authQuestion]));

    expect(
      screen.getByText('Which authentication approach do you want?')
    ).toBeTruthy();
    expect(screen.getByText('JWT')).toBeTruthy();
    expect(screen.getByText('Session cookies')).toBeTruthy();
    // Descriptions matter: they are how the user tells the options apart.
    expect(screen.getByText(/Stateless tokens/)).toBeTruthy();
  });

  it('shows every question in a batched call, not just the first', () => {
    renderEntry(questionEntry([authQuestion, storageQuestion]));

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
