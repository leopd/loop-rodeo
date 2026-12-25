import { act, cleanup, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeAll, describe, expect, it, vi } from 'vitest';
import { VirtuosoMockContext } from 'react-virtuoso';
import {
  BaseCodingAgent,
  ExecutionProcessStatus,
  type ExecutionProcess,
  type PatchType,
  type TaskWithAttemptStatus,
} from 'shared/types';
import type { StreamOptions } from '@/utils/streamJsonPatchEntries';
import type { WorkspaceWithSession } from '@/types/attempt';

// Everything between the log streams and the DOM is real here: the history
// hook, the conversation list, the collapse store, the message-list shim,
// react-virtuoso, the prompt's toggle and the header's collapse buttons. Only
// the network (the two stream utilities, the process list) and the heavyweight
// row renderer are stood in for.
//
// The unit tests next door each stub the layer below them, which is how the
// bug this file exists for got through: every layer was right on its own, and
// the failure was in how two conversations' worth of them shared one store.

// --- the server ---------------------------------------------------------

/** The process list the context reports for the conversation on screen. */
const processes = { current: [] as ExecutionProcess[] };

vi.mock('@/contexts/ExecutionProcessesContext', () => ({
  useExecutionProcessesContext: () => ({
    executionProcessesVisible: processes.current,
    executionProcessesByIdAll: Object.fromEntries(
      processes.current.map((p) => [p.id, p])
    ),
  }),
}));

/** Stored logs of finished processes, by process id. */
const history = new Map<string, PatchType[]>();

vi.mock('@/utils/streamEntriesUntilIdle', () => ({
  streamEntriesUntilIdle: ({ url }: { url: string }) => {
    const id = url.split('/').at(-3)!;
    return Promise.resolve({
      entries: history.get(id) ?? [],
      reason: 'finished',
    });
  },
}));

/** Live log streams of running processes; the test plays the agent. */
const liveStreams = new Map<
  string,
  { opts: StreamOptions<PatchType>; closed: boolean }
>();

vi.mock('@/utils/streamJsonPatchEntries', () => ({
  streamJsonPatchEntries: (url: string, opts: StreamOptions<PatchType>) => {
    const stream = { opts, closed: false };
    liveStreams.set(url.split('/').at(-3)!, stream);
    return {
      getEntries: () => [],
      getSnapshot: () => ({ entries: [] }),
      isConnected: () => !stream.closed,
      onChange: () => () => {},
      close: () => {
        stream.closed = true;
      },
    };
  },
}));

// Retries of a live stream are spaced half a second apart in the app.
vi.mock('@/hooks/useConversationHistory/constants', async (importOriginal) => ({
  ...(await importOriginal<
    typeof import('@/hooks/useConversationHistory/constants')
  >()),
  runningStreamRetryDelayMs: () => 1,
}));

// --- the parts of the app that have nothing to do with turns -------------

vi.mock('@/contexts/ApprovalFormContext', async () => {
  const React = await import('react');
  return {
    ApprovalFormProvider: ({ children }: { children: React.ReactNode }) =>
      React.createElement(React.Fragment, null, children),
  };
});

vi.mock('@/contexts/ConversationScrollContext', () => ({
  useConversationScroll: () => undefined,
}));

vi.mock('react-i18next', () => ({
  useTranslation: () => ({ t: (key: string) => key }),
}));

vi.mock('posthog-js/react', () => ({ usePostHog: () => undefined }));

vi.mock('@/components/ui/actions-dropdown', () => ({
  ActionsDropdown: () => null,
}));

vi.mock('@/components/dialogs/tasks/OpenFileDialog', () => ({
  OpenFileDialog: { show: () => {} },
}));

// The real row renderer pulls in the editor, diff viewer and half the app.
// This one keeps the only part that matters here: a prompt reads its turn
// through the real hook and renders the real toggle semantics.
vi.mock('../NormalizedConversation/DisplayConversationEntry', async () => {
  const React = await import('react');
  const { useTurnCollapse } = await import('@/contexts/TurnCollapseContext');

  const Prompt = ({ turnKey, text }: { turnKey: string; text: string }) => {
    const turn = useTurnCollapse(turnKey);
    return React.createElement(
      'div',
      { 'data-prompt': text },
      turn.isCollapsible
        ? React.createElement(
            'button',
            {
              type: 'button',
              'aria-expanded': !turn.collapsed,
              'aria-label': `toggle ${text}`,
              'data-hidden': turn.hiddenCount,
              onClick: turn.toggle,
            },
            turn.collapsed ? `${turn.hiddenCount} hidden` : 'collapse'
          )
        : null,
      text
    );
  };

  return {
    default: ({
      entry,
      expansionKey,
    }: {
      entry: { entry_type: { type: string }; content: string };
      expansionKey: string;
    }) => {
      const type = entry.entry_type.type;
      if (type === 'user_message') {
        return React.createElement(Prompt, {
          turnKey: expansionKey,
          text: entry.content,
        });
      }
      if (type === 'next_action' || type === 'loading') {
        return React.createElement('div', { 'data-status': type });
      }
      return React.createElement('div', { 'data-reply': entry.content });
    },
  };
});

import VirtualizedList from './VirtualizedList';
import { AttemptHeaderActions } from '@/components/panels/AttemptHeaderActions';
import { EntriesProvider } from '@/contexts/EntriesContext';
import { useTurnCollapseStore } from '@/stores/useTurnCollapseStore';

// --- fixtures --------------------------------------------------------------

const makeProcess = (
  id: string,
  prompt: string,
  minute: number,
  status: ExecutionProcessStatus = ExecutionProcessStatus.completed
): ExecutionProcess => ({
  id,
  session_id: 'session',
  run_reason: 'codingagent',
  executor_action: {
    typ: {
      type:
        minute === 0
          ? 'CodingAgentInitialRequest'
          : 'CodingAgentFollowUpRequest',
      prompt,
      executor_profile_id: {
        executor: BaseCodingAgent.CLAUDE_CODE,
        variant: null,
      },
      working_dir: null,
      ...(minute === 0 ? {} : { session_id: 'agent-session' }),
    },
    next_action: null,
  } as ExecutionProcess['executor_action'],
  status,
  exit_code: null,
  dropped: false,
  started_at: `2026-01-01T00:${String(minute).padStart(2, '0')}:00Z`,
  completed_at:
    status === ExecutionProcessStatus.running
      ? null
      : `2026-01-01T00:${String(minute).padStart(2, '0')}:30Z`,
  created_at: `2026-01-01T00:${String(minute).padStart(2, '0')}:00Z`,
  updated_at: `2026-01-01T00:${String(minute).padStart(2, '0')}:30Z`,
});

const reply = (content: string): PatchType => ({
  type: 'NORMALIZED_ENTRY',
  content: {
    entry_type: { type: 'assistant_message' },
    content,
    timestamp: null,
  },
});

const replies = (prefix: string, count: number) =>
  Array.from({ length: count }, (_, i) => reply(`${prefix}.${i + 1}`));

/** A finished conversation: `turns` prompts, each answered with `perTurn` entries. */
const finishedConversation = (name: string, turns: number, perTurn: number) => {
  const list: ExecutionProcess[] = [];
  for (let t = 1; t <= turns; t++) {
    const id = `${name}-p${t}`;
    list.push(makeProcess(id, `${name} prompt ${t}`, t - 1));
    history.set(id, replies(`${name} answer ${t}`, perTurn));
  }
  return list;
};

const attemptFor = (id: string) => ({ id }) as WorkspaceWithSession;
const task = { id: 'task' } as TaskWithAttemptStatus;

// Tall enough, at 20px a row, for the longest conversation below.
const VIEWPORT_HEIGHT = 8000;

/** The attempt panel, as far as the conversation is concerned. */
const Panel = ({ attempt }: { attempt: WorkspaceWithSession }) => (
  // Rows are all the same height and the viewport tall enough to show the
  // lot: jsdom lays nothing out, and without this react-virtuoso renders none.
  <VirtuosoMockContext.Provider
    value={{ viewportHeight: VIEWPORT_HEIGHT, itemHeight: 20 }}
  >
    <AttemptHeaderActions onClose={() => {}} task={task} />
    <EntriesProvider key={attempt.id}>
      <VirtualizedList key={attempt.id} attempt={attempt} />
    </EntriesProvider>
  </VirtuosoMockContext.Provider>
);

// --- reading the screen ----------------------------------------------------

const prompts = () =>
  [...document.querySelectorAll<HTMLElement>('[data-prompt]')].map(
    (el) => el.dataset.prompt
  );
const shownReplies = () =>
  [...document.querySelectorAll<HTMLElement>('[data-reply]')].map(
    (el) => el.dataset.reply
  );
const caret = (prompt: string) =>
  document.querySelector<HTMLButtonElement>(`[data-prompt="${prompt}"] button`);
const headerButton = (name: 'collapseAll' | 'expandAll') =>
  screen.queryByRole('button', { name: `attemptHeaderActions.${name}` });

/**
 * What a user would check: every prompt of the conversation is there, and
 * each one either shows its whole response or says how much is hidden and
 * offers to show it. Never a bare prompt over a missing response.
 */
const expectCoherent = (name: string, turns: number, perTurn: number) => {
  const shown = new Set(shownReplies());
  for (let t = 1; t <= turns; t++) {
    const prompt = `${name} prompt ${t}`;
    expect(prompts(), `${prompt} is on screen`).toContain(prompt);
    const response = replies(`${name} answer ${t}`, perTurn).map(
      (r) => (r.content as { content: string }).content
    );
    const visible = response.filter((r) => shown.has(r));
    const button = caret(prompt);
    expect(button, `${prompt} has a caret`).not.toBeNull();
    if (button!.getAttribute('aria-expanded') === 'true') {
      expect(visible, `${prompt} shows its response`).toEqual(response);
    } else {
      expect(visible, `${prompt} hides its response`).toEqual([]);
      expect(button!.dataset.hidden).toBe(String(perTurn));
    }
  }
};

const openConversation = async (turns: number) => {
  await waitFor(() => expect(prompts()).toHaveLength(turns));
  // ...and the trailing "history is complete" emit has gone through.
  await act(() => new Promise<void>((resolve) => setTimeout(resolve, 150)));
};

beforeAll(() => {
  // jsdom lays nothing out, so the real list has to be told it has room.
  // `VirtuosoMockContext` (see `Panel`) covers the rows; the scroller itself
  // must also report a height, or react-virtuoso refuses to scroll to its
  // initial location and never renders past it. One viewport's worth of
  // content means "nothing to scroll", which keeps every row mounted.
  const isScroller = (el: Element) => el.hasAttribute('data-virtuoso-scroller');
  for (const property of ['offsetHeight', 'scrollHeight'] as const) {
    Object.defineProperty(HTMLElement.prototype, property, {
      configurable: true,
      get(this: HTMLElement) {
        return isScroller(this) ? VIEWPORT_HEIGHT : 0;
      },
    });
  }
  // ...and jsdom has no element scrolling at all.
  Element.prototype.scrollTo = function (this: Element, options?: unknown) {
    const top = (options as ScrollToOptions | undefined)?.top;
    if (typeof top === 'number') this.scrollTop = top;
  } as Element['scrollTo'];
  Element.prototype.scrollBy = function (this: Element, options?: unknown) {
    const top = (options as ScrollToOptions | undefined)?.top;
    if (typeof top === 'number') this.scrollTop += top;
  } as Element['scrollBy'];
});

afterEach(() => {
  cleanup();
  processes.current = [];
  history.clear();
  liveStreams.clear();
  act(() => useTurnCollapseStore.getState().reset());
});

describe('a conversation, end to end', () => {
  it('opens with only the latest turn expanded', async () => {
    processes.current = finishedConversation('A', 4, 3);
    render(<Panel attempt={attemptFor('attempt-a')} />);
    await openConversation(4);

    expect(shownReplies()).toEqual([
      'A answer 4.1',
      'A answer 4.2',
      'A answer 4.3',
    ]);
    expectCoherent('A', 4, 3);
    expect(caret('A prompt 1')!.textContent).toBe('3 hidden');
    expect(caret('A prompt 4')!.getAttribute('aria-expanded')).toBe('true');
  });

  it('expands and collapses a turn from its prompt', async () => {
    processes.current = finishedConversation('A', 4, 3);
    render(<Panel attempt={attemptFor('attempt-a')} />);
    await openConversation(4);

    act(() => caret('A prompt 2')!.click());
    expect(shownReplies()).toEqual([
      'A answer 2.1',
      'A answer 2.2',
      'A answer 2.3',
      'A answer 4.1',
      'A answer 4.2',
      'A answer 4.3',
    ]);
    expectCoherent('A', 4, 3);

    act(() => caret('A prompt 2')!.click());
    act(() => caret('A prompt 4')!.click());
    expect(shownReplies()).toEqual([]);
    expectCoherent('A', 4, 3);
  });

  it('collapses and expands everything from the header', async () => {
    processes.current = finishedConversation('A', 4, 3);
    render(<Panel attempt={attemptFor('attempt-a')} />);
    await openConversation(4);

    act(() => headerButton('expandAll')!.click());
    expect(shownReplies()).toHaveLength(12);
    expectCoherent('A', 4, 3);

    act(() => headerButton('collapseAll')!.click());
    expect(shownReplies()).toEqual([]);
    expect(prompts()).toHaveLength(4);
    expectCoherent('A', 4, 3);
  });

  it('holds up for a long conversation', async () => {
    processes.current = finishedConversation('L', 30, 6);
    render(<Panel attempt={attemptFor('attempt-l')} />);
    await openConversation(30);

    expect(shownReplies()).toHaveLength(6);
    expectCoherent('L', 30, 6);

    act(() => headerButton('expandAll')!.click());
    expect(shownReplies()).toHaveLength(180);
    expectCoherent('L', 30, 6);

    act(() => headerButton('collapseAll')!.click());
    expect(shownReplies()).toHaveLength(0);
    expectCoherent('L', 30, 6);

    act(() => caret('L prompt 1')!.click());
    act(() => caret('L prompt 17')!.click());
    expect(shownReplies()).toHaveLength(12);
    expectCoherent('L', 30, 6);
  });
});

describe('leaving a conversation whose agent is still running', () => {
  // The scenario from the field: watch a running task, click over to another
  // one, and find that its prompts have no carets and Collapse All does
  // nothing — because the first task's log stream, never closed, is still
  // describing *its* turns to the store both conversations share.
  const runningConversation = () => {
    const list = finishedConversation('R', 1, 2);
    list.push(
      makeProcess('R-live', 'R prompt 2', 5, ExecutionProcessStatus.running)
    );
    return list;
  };

  const agentSays = (...lines: string[]) =>
    act(() => liveStreams.get('R-live')!.opts.onEntries?.(lines.map(reply)));

  const watchRunningThenSwitch = async () => {
    processes.current = runningConversation();
    const view = render(<Panel attempt={attemptFor('attempt-r')} />);
    await openConversation(2);
    await waitFor(() => expect(liveStreams.has('R-live')).toBe(true));
    agentSays('R working 1');
    expect(shownReplies()).toContain('R working 1');

    // Click over to another task: a different attempt, a different list.
    processes.current = finishedConversation('B', 3, 4);
    view.rerender(<Panel attempt={attemptFor('attempt-b')} />);
    await openConversation(3);
    return view;
  };

  it('closes the stream of the conversation that was left', async () => {
    await watchRunningThenSwitch();

    expect(liveStreams.get('R-live')!.closed).toBe(true);
  });

  it('leaves the new conversation’s carets alone as the old agent works on', async () => {
    await watchRunningThenSwitch();

    // The agent in the task we left keeps producing output.
    agentSays('R working 1', 'R working 2');
    agentSays('R working 1', 'R working 2', 'R working 3');

    expect(prompts()).toEqual(['B prompt 1', 'B prompt 2', 'B prompt 3']);
    expect(shownReplies()).not.toContain('R working 3');
    expectCoherent('B', 3, 4);
  });

  it('still collapses and expands the conversation on screen', async () => {
    await watchRunningThenSwitch();
    agentSays('R working 1', 'R working 2');

    act(() => headerButton('collapseAll')!.click());
    expect(shownReplies()).toEqual([]);
    expectCoherent('B', 3, 4);

    agentSays('R working 1', 'R working 2', 'R working 3');
    act(() => headerButton('expandAll')!.click());
    expect(shownReplies()).toHaveLength(12);
    expectCoherent('B', 3, 4);

    agentSays('R working 1', 'R working 2', 'R working 3', 'R working 4');
    act(() => caret('B prompt 1')!.click());
    expect(shownReplies()).toHaveLength(8);
    expectCoherent('B', 3, 4);
  });

  it('picks the running conversation up again on return', async () => {
    const view = await watchRunningThenSwitch();

    processes.current = runningConversation();
    view.rerender(<Panel attempt={attemptFor('attempt-r')} />);
    await openConversation(2);
    agentSays('R working 1', 'R working 2');

    // The latest turn — the one being worked on — is open, the older one shut.
    expect(shownReplies()).toEqual(['R working 1', 'R working 2']);
    expect(caret('R prompt 1')!.textContent).toBe('2 hidden');
  });
});

describe('when each turn ended', () => {
  /**
   * Prompts, replies and turn-end times, in the order they appear on screen.
   * Only the turn-end marker renders a bare `<time>` in this harness.
   */
  const screenOrder = () =>
    [
      ...document.querySelectorAll<HTMLElement>(
        '[data-prompt], [data-reply], time'
      ),
    ].map(
      (el) =>
        el.dataset.prompt ??
        el.dataset.reply ??
        `ended ${el.getAttribute('dateTime')}`
    );

  it('marks the end of each finished turn where it is shown', async () => {
    const list = finishedConversation('T', 2, 2);
    list.push(
      makeProcess('T-live', 'T prompt 3', 5, ExecutionProcessStatus.running)
    );
    processes.current = list;
    render(<Panel attempt={attemptFor('attempt-t')} />);
    await openConversation(3);
    await waitFor(() => expect(liveStreams.has('T-live')).toBe(true));
    act(() =>
      liveStreams.get('T-live')!.opts.onEntries?.([reply('T working')])
    );

    // The older turns open collapsed, which hides when they ended along with
    // their responses; the turn still running hasn't ended at all.
    await waitFor(() =>
      expect(screenOrder()).toEqual([
        'T prompt 1',
        'T prompt 2',
        'T prompt 3',
        'T working',
      ])
    );

    // Expanding a turn shows its end below the response.
    act(() => caret('T prompt 2')!.click());

    await waitFor(() =>
      expect(screenOrder()).toEqual([
        'T prompt 1',
        'T prompt 2',
        'T answer 2.1',
        'T answer 2.2',
        'ended 2026-01-01T00:01:30Z',
        'T prompt 3',
        'T working',
      ])
    );

    // Collapsing it again hides its end with the response.
    act(() => caret('T prompt 2')!.click());

    await waitFor(() =>
      expect(screenOrder()).toEqual([
        'T prompt 1',
        'T prompt 2',
        'T prompt 3',
        'T working',
      ])
    );
  });
});

describe('a turn whose log stream is slow to appear', () => {
  it('shows the response once the stream finally exists', async () => {
    // "Sometimes the very first prompt's response is hidden, with no caret":
    // the agent took longer to start than the stream was retried for, and the
    // prompt stayed bare for good.
    processes.current = [
      makeProcess('first', 'first prompt', 0, ExecutionProcessStatus.running),
    ];
    render(<Panel attempt={attemptFor('attempt-new')} />);
    await openConversation(1);
    expect(caret('first prompt')).toBeNull();

    // Well past the twenty tries the hook used to stop at.
    for (let i = 0; i < 40; i++) {
      await waitFor(() => expect(liveStreams.has('first')).toBe(true), {
        interval: 2,
      });
      const stream = liveStreams.get('first')!;
      liveStreams.delete('first');
      act(() => stream.opts.onError?.(new Error('no such stream yet')));
    }
    await waitFor(() => expect(liveStreams.has('first')).toBe(true));

    act(() => liveStreams.get('first')!.opts.onEntries?.([reply('here I am')]));

    await waitFor(() => expect(shownReplies()).toEqual(['here I am']));
    expect(caret('first prompt')).not.toBeNull();
  });
});
