import { act, renderHook } from '@testing-library/react';
import { describe, expect, it } from 'vitest';

import { useTaskStopping } from './useTaskDetailsUiStore';

// Only `useTaskStopping` is exported; the store itself is module-private, so
// each test uses its own task ids rather than resetting shared state.

describe('useTaskStopping', () => {
  it('defaults to not stopping', () => {
    const { result } = renderHook(() => useTaskStopping('task-default'));
    expect(result.current.isStopping).toBe(false);
  });

  it('tracks the stopping flag per task', () => {
    const a = renderHook(() => useTaskStopping('task-a'));
    const b = renderHook(() => useTaskStopping('task-b'));

    act(() => a.result.current.setIsStopping(true));
    expect(a.result.current.isStopping).toBe(true);
    expect(b.result.current.isStopping).toBe(false);

    act(() => a.result.current.setIsStopping(false));
    expect(a.result.current.isStopping).toBe(false);
  });

  it('re-renders when the task id changes', () => {
    const first = renderHook(() => useTaskStopping('task-x'));
    act(() => first.result.current.setIsStopping(true));

    const { result, rerender } = renderHook(({ id }) => useTaskStopping(id), {
      initialProps: { id: 'task-x' },
    });
    expect(result.current.isStopping).toBe(true);
    rerender({ id: 'task-y' });
    expect(result.current.isStopping).toBe(false);
  });
});
