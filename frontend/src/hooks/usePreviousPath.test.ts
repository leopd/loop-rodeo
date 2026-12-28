import { createElement, type ReactNode } from 'react';
import { afterEach, describe, expect, it } from 'vitest';
import { act, cleanup, renderHook } from '@testing-library/react';
import { MemoryRouter, useLocation, useNavigate } from 'react-router-dom';
import { usePreviousPath } from './usePreviousPath';

afterEach(cleanup);

// The visited list is module-global (it outlives any one component), so each
// test starts from a path no other test uses.
function mount(initial: string) {
  const wrapper = ({ children }: { children: ReactNode }) =>
    createElement(MemoryRouter, { initialEntries: [initial] }, children);
  return renderHook(
    () => ({
      back: usePreviousPath(),
      navigate: useNavigate(),
      pathname: useLocation().pathname,
    }),
    { wrapper }
  );
}

describe('usePreviousPath', () => {
  it('goes back to the last page that was not a settings page', () => {
    const { result } = mount('/local-projects/p1/tasks');
    act(() => {
      void result.current.navigate('/settings/general');
    });
    act(() => {
      void result.current.navigate('/settings/agents');
    });
    act(() => result.current.back());
    expect(result.current.pathname).toBe('/local-projects/p1/tasks');
  });

  it('remembers across components', () => {
    const first = mount('/local-projects/p2/tasks');
    first.unmount();
    const { result } = mount('/settings/mcp');
    act(() => result.current.back());
    expect(result.current.pathname).toBe('/local-projects/p2/tasks');
  });
});
