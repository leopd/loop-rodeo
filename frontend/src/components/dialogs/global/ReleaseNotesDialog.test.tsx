import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from '@testing-library/react';
import NiceModal from '@ebay/nice-modal-react';
import {
  afterEach,
  beforeEach,
  describe,
  expect,
  it,
  vi,
  type MockInstance,
} from 'vitest';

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

// The dialog probes the URL to detect an unreachable page; never let a test
// reach the real network.
let probe: MockInstance<typeof fetch>;

beforeEach(() => {
  theme.value = 'DARK';
  probe = vi
    .spyOn(globalThis, 'fetch')
    .mockResolvedValue(new Response(null, { status: 200 }));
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

  // A cross-origin frame never reports a failed load (no `error` event, null
  // contentDocument), so the dialog probes the URL with a no-cors fetch, which
  // rejects only when the page is unreachable.
  it('falls back to a link when the page is unreachable', async () => {
    probe.mockRejectedValue(new TypeError('Failed to fetch'));
    await show();
    expect(
      await screen.findByText('Unable to load release notes')
    ).toBeTruthy();
    expect(probe).toHaveBeenCalledWith(
      'https://vibekanban.com/release-notes?theme=dark',
      expect.objectContaining({ mode: 'no-cors' })
    );
    expect(screen.queryByTitle('Release Notes')).toBeNull();
    expect(
      screen.getByRole('button', { name: 'Open Release Notes in Browser' })
    ).toBeTruthy();
  });

  it('keeps the frame when the page is reachable', async () => {
    await show();
    await act(async () => {});
    expect(probe).toHaveBeenCalled();
    expect(screen.getByTitle('Release Notes')).toBeTruthy();
    expect(screen.queryByText('Unable to load release notes')).toBeNull();
  });

  it('falls back after 5s when the frame loads an empty page', async () => {
    await show();
    const frame = await screen.findByTitle('Release Notes');
    // Only reachable for a same-origin frame (see the probe test above).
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
