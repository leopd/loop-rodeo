import { afterEach, describe, expect, it } from 'vitest';
import { act, cleanup, renderHook } from '@testing-library/react';
import type { ReactNode } from 'react';
import {
  ProcessSelectionProvider,
  useProcessSelection,
} from './ProcessSelectionContext';

afterEach(cleanup);

const setup = (initialProcessId?: string | null) =>
  renderHook(() => useProcessSelection(), {
    wrapper: ({ children }: { children: ReactNode }) => (
      <ProcessSelectionProvider initialProcessId={initialProcessId}>
        {children}
      </ProcessSelectionProvider>
    ),
  }).result;

describe('ProcessSelectionProvider', () => {
  it('starts from the initial process and can change it', () => {
    const r = setup('p1');
    expect(r.current.selectedProcessId).toBe('p1');
    act(() => r.current.setSelectedProcessId('p2'));
    expect(r.current.selectedProcessId).toBe('p2');
    act(() => r.current.setSelectedProcessId(null));
    expect(r.current.selectedProcessId).toBeNull();
  });

  it('starts with nothing selected by default', () => {
    expect(setup().current.selectedProcessId).toBeNull();
  });

  it('throws outside the provider', () => {
    expect(() => renderHook(() => useProcessSelection())).toThrow(
      /within ProcessSelectionProvider/
    );
  });
});
