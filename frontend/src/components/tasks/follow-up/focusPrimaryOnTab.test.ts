import { describe, expect, it, vi } from 'vitest';
import { focusPrimaryOnTab } from './focusPrimaryOnTab';

function tabEvent(overrides: Partial<KeyboardEvent> = {}) {
  return {
    key: 'Tab',
    shiftKey: false,
    altKey: false,
    metaKey: false,
    ctrlKey: false,
    defaultPrevented: false,
    preventDefault: vi.fn(),
    ...overrides,
  };
}

describe('focusPrimaryOnTab', () => {
  it('focuses an enabled primary button on Tab', () => {
    const button = document.createElement('button');
    const focus = vi.spyOn(button, 'focus');
    const event = tabEvent();

    expect(focusPrimaryOnTab(event, button)).toBe(true);
    expect(event.preventDefault).toHaveBeenCalledOnce();
    expect(focus).toHaveBeenCalledOnce();
  });

  it('leaves Shift+Tab and already-handled Tab alone', () => {
    const button = document.createElement('button');
    const shift = tabEvent({ shiftKey: true });
    const handled = tabEvent({ defaultPrevented: true });

    expect(focusPrimaryOnTab(shift, button)).toBe(false);
    expect(focusPrimaryOnTab(handled, button)).toBe(false);
    expect(shift.preventDefault).not.toHaveBeenCalled();
    expect(handled.preventDefault).not.toHaveBeenCalled();
  });

  it('does not focus a disabled or missing button', () => {
    const button = document.createElement('button');
    button.disabled = true;
    const event = tabEvent();

    expect(focusPrimaryOnTab(event, button)).toBe(false);
    expect(focusPrimaryOnTab(event, null)).toBe(false);
    expect(event.preventDefault).not.toHaveBeenCalled();
  });
});
