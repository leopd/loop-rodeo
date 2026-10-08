import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { BaseCodingAgent } from 'shared/types';
import type { AgentDiscoveryDiff, DiscoverySummary } from 'shared/types';
import { ModelDiscoveryCard } from './ModelDiscoveryCard';
import type { DiscoveryRunState } from '@/utils/modelDiscovery';

// The card is a thin view over the hook, so the hook is stubbed and the test
// asserts on what each run phase actually puts in front of the user — in
// particular that the confirmation question and the revert path are shown
// before anything is applied.
const hookState = {
  phase: 'idle' as DiscoveryRunState['phase'],
  log: [] as DiscoveryRunState['log'],
  summary: null as DiscoverySummary | null,
  error: null as string | null,
  isCommitting: false,
  start: vi.fn(),
  accept: vi.fn(),
  discard: vi.fn(),
};

vi.mock('@/hooks/useModelDiscoveryRun', () => ({
  useModelDiscoveryRun: () => hookState,
}));

function diff(overrides: Partial<AgentDiscoveryDiff> = {}): AgentDiscoveryDiff {
  return {
    executor: BaseCodingAgent.CLAUDE_CODE,
    added: [],
    removed: [],
    unchanged: 0,
    probed: true,
    error: null,
    ...overrides,
  } as AgentDiscoveryDiff;
}

function summary(overrides: Partial<DiscoverySummary> = {}): DiscoverySummary {
  return {
    run_id: 'run-1',
    agents: [],
    total_added: 0,
    total_removed: 0,
    total_unchanged: 0,
    is_noop: true,
    backup_path: null,
    ...overrides,
  } as DiscoverySummary;
}

beforeEach(() => {
  // jsdom has no scrollIntoView; the card uses it to follow the log tail.
  Element.prototype.scrollIntoView = vi.fn();
  Object.assign(hookState, {
    phase: 'idle',
    log: [],
    summary: null,
    error: null,
    isCommitting: false,
  });
  hookState.start.mockReset();
  hookState.accept.mockReset();
  hookState.discard.mockReset();
});

afterEach(cleanup);

describe('ModelDiscoveryCard', () => {
  it('offers the check button when idle and nothing else', () => {
    render(<ModelDiscoveryCard />);
    expect(
      screen.getByRole('button', { name: /check for new models/i })
    ).toBeDefined();
    expect(screen.queryByRole('log')).toBeNull();
    expect(screen.queryByText(/take the new config/i)).toBeNull();
  });

  it('starts a run when the button is clicked', () => {
    render(<ModelDiscoveryCard />);
    fireEvent.click(
      screen.getByRole('button', { name: /check for new models/i })
    );
    expect(hookState.start).toHaveBeenCalledOnce();
  });

  it('renders streamed log lines and disables the button while running', () => {
    hookState.phase = 'running';
    hookState.log = [
      { id: 0, level: 'info', message: 'CLAUDE_CODE: probing…' },
      { id: 1, level: 'warn', message: 'CURSOR_AGENT: not logged in' },
      { id: 2, level: 'error', message: 'CODEX: timed out after 45s' },
    ];
    render(<ModelDiscoveryCard />);

    const log = screen.getByRole('log');
    expect(log.textContent).toContain('CLAUDE_CODE: probing…');
    expect(log.textContent).toContain('CODEX: timed out after 45s');
    const button = screen.getByRole('button', {
      name: /checking/i,
    }) as HTMLButtonElement;
    expect(button.disabled).toBe(true);
  });

  it('asks the confirmation question with the diff and the revert path', () => {
    hookState.phase = 'awaiting-confirmation';
    hookState.summary = summary({
      total_added: 1,
      is_noop: false,
      backup_path: '/data/models_cache.20261008T033728Z.json',
      agents: [diff({ added: ['Fable High'] })],
    });
    render(<ModelDiscoveryCard />);

    expect(screen.getByText(/should we take the new config\?/i)).toBeDefined();
    expect(screen.getByText('1 added')).toBeDefined();
    expect(
      screen.getByText(/models_cache\.20261008T033728Z\.json/)
    ).toBeDefined();
  });

  it('says so when a run changed nothing', () => {
    hookState.phase = 'awaiting-confirmation';
    hookState.summary = summary();
    render(<ModelDiscoveryCard />);
    expect(screen.getByText(/already up to date/i)).toBeDefined();
  });

  it('warns before committing when some agents could not be probed', () => {
    // The user is about to accept a list that may be missing models; saying
    // nothing would make an incomplete result look authoritative.
    hookState.phase = 'awaiting-confirmation';
    hookState.summary = summary({
      total_added: 2,
      is_noop: false,
      agents: [
        diff({ added: ['Fable High', 'Fable Max'] }),
        diff({
          executor: BaseCodingAgent.CURSOR_AGENT,
          error: 'Authentication required',
        }),
      ],
    });
    render(<ModelDiscoveryCard />);

    expect(screen.getByText(/result may be incomplete/i)).toBeDefined();
    expect(screen.getByText(/Authentication required/)).toBeDefined();
  });

  it('accepts and discards through the hook', () => {
    hookState.phase = 'awaiting-confirmation';
    hookState.summary = summary({ total_added: 1, is_noop: false });
    render(<ModelDiscoveryCard />);

    fireEvent.click(
      screen.getByRole('button', { name: /take the new config/i })
    );
    expect(hookState.accept).toHaveBeenCalledOnce();

    fireEvent.click(screen.getByRole('button', { name: /discard/i }));
    expect(hookState.discard).toHaveBeenCalledOnce();
  });

  it('disables both decisions while committing', () => {
    // Double-clicking accept would POST the same run id twice; the second is
    // rejected by the server but the UI should not invite it.
    hookState.phase = 'awaiting-confirmation';
    hookState.summary = summary({ total_added: 1, is_noop: false });
    hookState.isCommitting = true;
    render(<ModelDiscoveryCard />);

    expect(
      (
        screen.getByRole('button', {
          name: /take the new config/i,
        }) as HTMLButtonElement
      ).disabled
    ).toBe(true);
    expect(
      (screen.getByRole('button', { name: /discard/i }) as HTMLButtonElement)
        .disabled
    ).toBe(true);
  });

  it('shows an error and no confirmation prompt on failure', () => {
    hookState.phase = 'failed';
    hookState.error = 'The connection closed before discovery finished.';
    render(<ModelDiscoveryCard />);

    expect(screen.getByText(/connection closed/i)).toBeDefined();
    expect(screen.queryByText(/should we take the new config/i)).toBeNull();
  });

  it('omits the revert line when there is no previous file to move', () => {
    // First ever run: there is nothing to back up, so promising a backup would
    // be a lie.
    hookState.phase = 'awaiting-confirmation';
    hookState.summary = summary({
      total_added: 3,
      is_noop: false,
      backup_path: null,
    });
    render(<ModelDiscoveryCard />);

    expect(screen.queryByText(/will be saved to/i)).toBeNull();
    expect(screen.getByText(/should we take the new config\?/i)).toBeDefined();
  });

  // ---------------------------------------------------------------------
  // Divergence: a newer backend
  // ---------------------------------------------------------------------

  it('renders a log level it does not recognise rather than dropping the line', () => {
    hookState.phase = 'running';
    hookState.log = [
      // A level added by a newer backend.
      { id: 0, level: 'trace' as never, message: 'CLAUDE_CODE: spawning' },
    ];
    render(<ModelDiscoveryCard />);
    expect(screen.getByRole('log').textContent).toContain(
      'CLAUDE_CODE: spawning'
    );
  });

  it('renders an agent name it does not recognise', () => {
    // A backend that gained a new executor must not blank the summary.
    hookState.phase = 'awaiting-confirmation';
    hookState.summary = summary({
      total_added: 1,
      is_noop: false,
      agents: [
        diff({
          executor: 'FUTURE_AGENT' as never,
          added: ['Some Model'],
        }),
      ],
    });
    render(<ModelDiscoveryCard />);

    expect(screen.getByText('FUTURE_AGENT')).toBeDefined();
    expect(screen.getByText(/should we take the new config\?/i)).toBeDefined();
  });
});
