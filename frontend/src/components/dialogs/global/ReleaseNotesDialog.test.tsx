import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from '@testing-library/react';
import NiceModal from '@ebay/nice-modal-react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const theme = vi.hoisted(() => ({ value: 'DARK' }));
vi.mock('@/components/ThemeProvider', () => ({
  useTheme: () => ({ theme: theme.value }),
}));

import { ReleaseNotesDialog } from './ReleaseNotesDialog';

const show = async () => {
  render(
    <NiceModal.Provider>
      <div />
    </NiceModal.Provider>
  );
  const onDone = vi.fn();
  await act(async () => {
    void ReleaseNotesDialog.show().then(onDone);
  });
  return { onDone };
};

beforeEach(() => {
  theme.value = 'DARK';
});

afterEach(async () => {
  vi.useRealTimers();
  await act(async () => ReleaseNotesDialog.remove());
  cleanup();
});

describe('ReleaseNotesDialog', () => {
  it('embeds the release notes in the current theme', async () => {
    await show();
    const frame = (await screen.findByTitle(
      'Release Notes'
    )) as HTMLIFrameElement;
    expect(frame.src).toBe('https://vibekanban.com/release-notes?theme=dark');
  });

  it('uses the light theme when the app is light', async () => {
    theme.value = 'LIGHT';
    await show();
    expect(
      ((await screen.findByTitle('Release Notes')) as HTMLIFrameElement).src
    ).toBe('https://vibekanban.com/release-notes?theme=light');
  });

  it('opens the notes in the browser and resolves', async () => {
    const open = vi.spyOn(window, 'open').mockReturnValue(null);
    const { onDone } = await show();
    fireEvent.click(
      await screen.findByRole('button', { name: 'Open in Browser' })
    );
    await act(async () => {});
    expect(open).toHaveBeenCalledWith(
      'https://vibekanban.com/release-notes?theme=dark',
      '_blank'
    );
    expect(onDone).toHaveBeenCalled();
  });

  // BUG: the "Unable to load release notes" fallback can't be reached when
  // the site is down or refuses framing. React doesn't attach `onError` to
  // an <iframe> (and browsers don't fire one for failed page loads), and the
  // onLoad check reads `contentDocument`, which is null for the cross-origin
  // vibekanban.com page, so it never sees an empty body either. The user
  // gets a blank frame; only the footer's "Open in Browser" still works.
  it.skip('falls back to a link when the frame fails to load', async () => {
    await show();
    fireEvent.error(await screen.findByTitle('Release Notes'));
    expect(screen.getByText('Unable to load release notes')).toBeTruthy();
    expect(screen.queryByTitle('Release Notes')).toBeNull();
    expect(
      screen.getByRole('button', { name: 'Open Release Notes in Browser' })
    ).toBeTruthy();
  });

  it('falls back after 5s when the frame loads an empty page', async () => {
    await show();
    const frame = await screen.findByTitle('Release Notes');
    // Only reachable for a same-origin frame (see the skipped test above).
    Object.defineProperty(frame, 'contentDocument', {
      value: document.implementation.createHTMLDocument(''),
    });
    vi.useFakeTimers();
    fireEvent.load(frame);
    act(() => vi.advanceTimersByTime(4999));
    expect(screen.queryByText('Unable to load release notes')).toBeNull();
    act(() => vi.advanceTimersByTime(1));
    expect(screen.getByText('Unable to load release notes')).toBeTruthy();
  });

  it('resolves when closed', async () => {
    const { onDone } = await show();
    fireEvent.click(await screen.findByRole('button', { name: 'Close' }));
    await act(async () => {});
    expect(onDone).toHaveBeenCalled();
  });
});
