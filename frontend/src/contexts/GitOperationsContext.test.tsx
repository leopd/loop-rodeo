import { afterEach, describe, expect, it } from 'vitest';
import { act, cleanup, renderHook } from '@testing-library/react';
import type { ReactNode } from 'react';
import {
  GitOperationsProvider,
  useGitOperationsError,
} from './GitOperationsContext';

afterEach(cleanup);

describe('GitOperationsProvider', () => {
  it('holds an error until the attempt changes', () => {
    let attemptId = 'a1';
    const { result, rerender } = renderHook(() => useGitOperationsError(), {
      wrapper: ({ children }: { children: ReactNode }) => (
        <GitOperationsProvider attemptId={attemptId}>
          {children}
        </GitOperationsProvider>
      ),
    });
    expect(result.current.error).toBeNull();

    act(() => result.current.setError('merge conflict'));
    rerender();
    expect(result.current.error).toBe('merge conflict');

    attemptId = 'a2';
    rerender();
    expect(result.current.error).toBeNull();
  });

  it('throws outside the provider', () => {
    expect(() => renderHook(() => useGitOperationsError())).toThrow(
      /within GitOperationsProvider/
    );
  });
});
