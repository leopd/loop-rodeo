import { cleanup, renderHook } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';

import { installMatchMedia, type FakeMatchMedia } from '@/test/matchMedia';
import { PHONE_QUERY, useIsPhone } from './useIsPhone';

let media: FakeMatchMedia;

beforeEach(() => {
  media = installMatchMedia();
});

afterEach(() => {
  cleanup();
  media.restore();
});

describe('useIsPhone', () => {
  it('stops just short of the sm breakpoint, where max-sm: classes do', () => {
    expect(PHONE_QUERY).toBe('(max-width: 639px)');
  });

  it('is false on a wide screen', () => {
    const { result } = renderHook(() => useIsPhone());
    expect(result.current).toBe(false);
  });

  it('is true from the first render on a phone', () => {
    media.set(PHONE_QUERY, true);
    const seen: boolean[] = [];
    renderHook(() => {
      const value = useIsPhone();
      seen.push(value);
      return value;
    });
    // No flash of the desktop layout before an effect corrects it.
    expect(seen[0]).toBe(true);
  });

  it('follows the viewport as it is resized or rotated', () => {
    const { result } = renderHook(() => useIsPhone());

    media.set(PHONE_QUERY, true);
    expect(result.current).toBe(true);

    media.set(PHONE_QUERY, false);
    expect(result.current).toBe(false);
  });

  it('ignores other media queries changing', () => {
    const { result } = renderHook(() => useIsPhone());
    media.set('(min-width: 1280px)', true);
    expect(result.current).toBe(false);
  });

  it('stops listening when unmounted', () => {
    const { unmount } = renderHook(() => useIsPhone());
    expect(media.listenerCount(PHONE_QUERY)).toBe(1);
    unmount();
    expect(media.listenerCount(PHONE_QUERY)).toBe(0);
  });
});
