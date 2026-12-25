import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { TapRevealActions } from './tap-reveal-actions';

afterEach(cleanup);

const setup = () => {
  const onCopy = vi.fn();
  const onOuterClick = vi.fn();
  render(
    <div onClick={onOuterClick}>
      <TapRevealActions actions={<button onClick={onCopy}>Copy</button>}>
        <p>Message text</p>
      </TapRevealActions>
    </div>
  );
  return { onCopy, onOuterClick };
};

const actions = () => screen.getByTestId('tap-reveal-actions');
const tapMessage = () => fireEvent.click(screen.getByText('Message text'));

describe('TapRevealActions', () => {
  it('keeps the actions out of reach on touch until the message is tapped', () => {
    setup();
    // Invisible, not just transparent: a transparent button still takes taps.
    expect(actions().className).toContain('touch:invisible');
    expect(actions().className).not.toContain('touch:opacity-100');
    expect(actions().dataset.revealed).toBe('false');
  });

  it('still reveals on hover for a mouse', () => {
    setup();
    expect(actions().className).toContain('opacity-0');
    expect(actions().className).toContain('group-hover:opacity-100');
  });

  it('shows the actions when the message is tapped', () => {
    setup();
    tapMessage();
    expect(actions().className).toContain('touch:opacity-100');
    expect(actions().className).not.toContain('touch:invisible');
    expect(actions().dataset.revealed).toBe('true');
  });

  it('hides them again on a second tap', () => {
    setup();
    tapMessage();
    tapMessage();
    expect(actions().className).toContain('touch:invisible');
  });

  it('runs an action without hiding the actions', () => {
    const { onCopy } = setup();
    tapMessage();

    fireEvent.click(screen.getByRole('button', { name: 'Copy' }));

    expect(onCopy).toHaveBeenCalledTimes(1);
    expect(actions().dataset.revealed).toBe('true');
  });

  it('lets taps on the message through to whatever contains it', () => {
    const { onOuterClick } = setup();
    tapMessage();
    expect(onOuterClick).toHaveBeenCalledTimes(1);
  });

  it('renders the content it wraps', () => {
    setup();
    expect(screen.queryByText('Message text')).not.toBeNull();
  });
});
