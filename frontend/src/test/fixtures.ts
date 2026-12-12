import type { TaskWithAttemptStatus } from 'shared/types';

/** A task with plausible defaults; override whatever the test cares about. */
export function makeTask(
  overrides: Partial<TaskWithAttemptStatus> = {}
): TaskWithAttemptStatus {
  const id = overrides.id ?? 'task-1';
  return {
    id,
    project_id: 'project-1',
    title: `Task ${id}`,
    description: null,
    status: 'todo',
    parent_workspace_id: null,
    position: 0,
    status_summary: null,
    created_at: '2026-01-01T00:00:00Z',
    updated_at: '2026-01-01T00:00:00Z',
    has_in_progress_attempt: false,
    last_attempt_failed: false,
    has_scheduled_follow_up: false,
    executor: 'CLAUDE_CODE',
    last_activity_at: null,
    ...overrides,
  };
}
