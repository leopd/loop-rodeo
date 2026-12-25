import { cleanup, renderHook } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { APP_HEIGHT_VAR } from '@/utils/appHeight';
import { useAppHeight } from './useAppHeight';

/** A stand-in for `window.visualViewport`, which jsdom lacks. */
class FakeViewport extends EventTarget {
  height = 844;
  offsetTop = 0;
  scale = 1;

  change(next: Partial<Pick<FakeViewport, 'height' | 'offsetTop' | 'scale'>>) {
    Object.assign(this, next);
    this.dispatchEvent(new Event('resize'));
  }
}

const appHeight = () =>
  document.documentElement.style.getPropertyValue(APP_HEIGHT_VAR);

const setViewport = (viewport: FakeViewport | undefined) =>
  Object.defineProperty(window, 'visualViewport', {
    configurable: true,
    value: viewport,
  });

let viewport: FakeViewport;
let scrollTo: ReturnType<typeof vi.fn>;
let shell: HTMLDivElement;
let field: HTMLInputElement;

const mount = () => {
  const ref = { current: shell as HTMLElement | null };
  return renderHook(() => useAppHeight(ref));
};

beforeEach(() => {
  viewport = new FakeViewport();
  setViewport(viewport);
  scrollTo = vi.fn();
  window.scrollTo = scrollTo as unknown as typeof window.scrollTo;

  shell = document.createElement('div');
  field = document.createElement('input');
  shell.appendChild(field);
  document.body.appendChild(shell);
});

afterEach(() => {
  cleanup();
  shell.remove();
  setViewport(undefined);
  document.documentElement.style.removeProperty(APP_HEIGHT_VAR);
});

describe('useAppHeight', () => {
  it('publishes the visible height as soon as it mounts', () => {
    mount();
    expect(appHeight()).toBe('844px');
  });

  it('follows the viewport when the keyboard opens and closes', () => {
    mount();

    viewport.change({ height: 508 });
    expect(appHeight()).toBe('508px');

    viewport.change({ height: 844 });
    expect(appHeight()).toBe('844px');
  });

  it('keeps the last height while the page is pinch-zoomed', () => {
    mount();
    viewport.change({ height: 422, scale: 2 });
    expect(appHeight()).toBe('844px');
  });

  it('scrolls the page back when iOS moves it to reveal a field in the shell', () => {
    mount();
    field.focus();

    viewport.height = 508;
    viewport.offsetTop = 200;
    viewport.dispatchEvent(new Event('scroll'));

    expect(appHeight()).toBe('508px');
    expect(scrollTo).toHaveBeenCalledWith(0, 0);
  });

  it('does not fight the browser over a field outside the shell', () => {
    // e.g. an input in a dialog, which is portalled beside the shell.
    const dialogField = document.createElement('input');
    document.body.appendChild(dialogField);
    mount();
    dialogField.focus();

    viewport.change({ height: 508, offsetTop: 200 });

    expect(scrollTo).not.toHaveBeenCalled();
    dialogField.remove();
  });

  it('does not scroll when nothing is focused', () => {
    mount();
    viewport.change({ height: 700, offsetTop: 50 });
    expect(scrollTo).not.toHaveBeenCalled();
  });

  it('stops listening and clears the variable when unmounted', () => {
    const { unmount } = mount();
    unmount();
    expect(appHeight()).toBe('');

    viewport.change({ height: 300 });
    expect(appHeight()).toBe('');
  });

  it('leaves the CSS fallback in charge where visualViewport is missing', () => {
    setViewport(undefined);
    expect(() => mount()).not.toThrow();
    expect(appHeight()).toBe('');
  });
});
