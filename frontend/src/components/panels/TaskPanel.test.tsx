import { cleanup, render, screen, waitFor } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { makeTask } from '@/test/fixtures';

vi.mock('react-i18next', () => ({
  useTranslation: () => ({ t: (key: string) => key }),
}));
vi.mock('@/contexts/ProjectContext', () => ({
  useProject: () => ({ projectId: 'project-1' }),
}));
vi.mock('@/hooks/useTaskAttempts', () => ({
  useTaskAttemptsWithSessions: () => ({ data: [], isLoading: false }),
}));
vi.mock('@/hooks/useTaskAttempt', () => ({
  useTaskAttemptWithSession: () => ({ data: undefined, isLoading: false }),
}));
vi.mock('@/hooks', () => ({ useNavigateWithSearch: () => vi.fn() }));
vi.mock('@/components/ConfigProvider', () => ({
  useUserSystem: () => ({ config: null }),
}));
vi.mock('@/components/dialogs/tasks/CreateAttemptDialog', () => ({
  CreateAttemptDialog: { show: vi.fn() },
}));

import TaskPanel from './TaskPanel';

afterEach(cleanup);

describe('TaskPanel', () => {
  it('shows the full status summary, with links, above the prompt', async () => {
    const pr = 'https://github.com/org/repo/pull/12';
    const { container } = render(
      <TaskPanel
        task={makeTask({
          description: 'The original prompt',
          status_summary: `PR open: [#12](${pr})\n\nCI green, awaiting review.`,
        })}
      />
    );

    await waitFor(() => {
      const link = container.querySelector(`a[href="${pr}"]`);
      expect(link?.textContent).toBe('#12');
    });
    const text = container.textContent!;
    expect(text).toContain('taskPanel.statusSummary');
    expect(text).toContain('CI green, awaiting review.');
    expect(text.indexOf('CI green')).toBeLessThan(
      text.indexOf('The original prompt')
    );
  });

  it('has no status section until an agent sets one', () => {
    render(<TaskPanel task={makeTask({ description: 'The prompt' })} />);

    expect(screen.queryByText('taskPanel.statusSummary')).toBeNull();
  });
});
