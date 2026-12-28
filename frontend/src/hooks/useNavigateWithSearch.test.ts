import { createElement, type ReactNode } from 'react';
import { afterEach, describe, expect, it } from 'vitest';
import { act, cleanup, renderHook } from '@testing-library/react';
import { MemoryRouter, useLocation, type To } from 'react-router-dom';
import { useNavigateWithSearch } from './useNavigateWithSearch';

afterEach(cleanup);

function mount(initial = '/tasks?view=preview') {
  const wrapper = ({ children }: { children: ReactNode }) =>
    createElement(MemoryRouter, { initialEntries: [initial] }, children);
  const { result } = renderHook(
    () => ({ navigate: useNavigateWithSearch(), location: useLocation() }),
    { wrapper }
  );
  const go = (to: To | number) =>
    act(() => {
      if (typeof to === 'number') void result.current.navigate(to);
      else void result.current.navigate(to);
    });
  const where = () => {
    const { pathname, search, hash } = result.current.location;
    return `${pathname}${search}${hash}`;
  };
  return { result, go, where };
}

describe('useNavigateWithSearch', () => {
  it.each([
    [
      'keeps the current search on a bare path',
      '/projects/1',
      '/projects/1?view=preview',
    ],
    [
      'lets a path’s own search win',
      '/projects/1?tab=settings',
      '/projects/1?tab=settings',
    ],
    [
      'keeps the search and adds a hash',
      '/projects/1#top',
      '/projects/1?view=preview#top',
    ],
    ['lets search and hash both win', '/p?tab=a#b', '/p?tab=a#b'],
  ])('string: %s', (_name, to, expected) => {
    const { go, where } = mount();
    go(to);
    expect(where()).toBe(expected);
  });

  it('string: adds nothing when there is no current search', () => {
    const { go, where } = mount('/tasks');
    go('/projects/1');
    expect(where()).toBe('/projects/1');
  });

  it('object: changes only the search, staying on the page', () => {
    const { go, where } = mount();
    go({ search: '?view=diffs' });
    expect(where()).toBe('/tasks?view=diffs');
  });

  it('object: keeps the current search when none is given', () => {
    const { go, where } = mount();
    go({ pathname: '/projects/2', hash: '#h' });
    expect(where()).toBe('/projects/2?view=preview#h');
  });

  it('object: an explicit pathname and search win', () => {
    const { go, where } = mount();
    go({ pathname: '/projects/2', search: '?tab=x' });
    expect(where()).toBe('/projects/2?tab=x');
  });

  it('passes options through, e.g. replace', () => {
    const { result, go, where } = mount();
    go('/a');
    act(() => {
      void result.current.navigate('/b', { replace: true });
    });
    expect(where()).toBe('/b?view=preview');
    go(-1);
    // `/a` was replaced, so back lands on the first entry.
    expect(where()).toBe('/tasks?view=preview');
  });
});
