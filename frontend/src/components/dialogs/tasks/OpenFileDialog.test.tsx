import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from '@testing-library/react';
import { QueryClientProvider } from '@tanstack/react-query';
import NiceModal from '@ebay/nice-modal-react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { makeQueryClient } from '@/test/render';

vi.mock('react-i18next', async (importOriginal) => ({
  ...(await importOriginal<typeof import('react-i18next')>()),
  useTranslation: () => ({
    t: (key: string, opts?: { path?: string }) =>
      opts?.path ? `${key}:${opts.path}` : key,
  }),
}));

const searchFiles = vi.hoisted(() => vi.fn());
vi.mock('@/lib/api', () => ({ attemptsApi: { searchFiles } }));

import { OpenFileDialog } from './OpenFileDialog';

const show = async () => {
  render(
    <QueryClientProvider client={makeQueryClient()}>
      <NiceModal.Provider>
        <div />
      </NiceModal.Provider>
    </QueryClientProvider>
  );
  await act(async () => {
    void OpenFileDialog.show({ attemptId: 'a1' });
  });
  return screen.findByRole('textbox', {
    name: 'openFileDialog.placeholder',
  });
};

beforeEach(() => {
  searchFiles.mockReset();
  searchFiles.mockResolvedValue(['repo/docs/report.md', 'repo/report.html']);
});

afterEach(async () => {
  await act(async () => OpenFileDialog.remove());
  cleanup();
  vi.restoreAllMocks();
});

describe('OpenFileDialog', () => {
  it('searches the attempt and links each result to the file route', async () => {
    const input = await show();
    fireEvent.change(input, { target: { value: 'report' } });

    const options = await screen.findAllByRole('option');
    expect(searchFiles).toHaveBeenCalledWith('a1', 'report', expect.anything());
    expect(
      options.map((o) => o.querySelector('a')!.getAttribute('href'))
    ).toEqual([
      '/api/task-attempts/a1/files/repo/docs/report.md',
      '/api/task-attempts/a1/files/repo/report.html',
    ]);
    expect(options[0].querySelector('a')!.target).toBe('_blank');
  });

  it('opens the selected entry with the keyboard, or the typed path', async () => {
    const open = vi.spyOn(window, 'open').mockReturnValue(null);
    const input = await show();
    fireEvent.change(input, { target: { value: 'out/report' } });
    // Two results, then the typed path.
    await waitFor(() => expect(screen.getAllByRole('option')).toHaveLength(3));
    expect(screen.getAllByRole('option')[2].textContent).toBe(
      'openFileDialog.openTyped:out/report'
    );

    fireEvent.keyDown(input, { key: 'ArrowDown' });
    fireEvent.keyDown(input, { key: 'ArrowDown' });
    fireEvent.keyDown(input, { key: 'Enter' });
    expect(open).toHaveBeenCalledWith(
      '/api/task-attempts/a1/view-file?path=out%2Freport',
      '_blank',
      'noopener,noreferrer'
    );
  });
});
