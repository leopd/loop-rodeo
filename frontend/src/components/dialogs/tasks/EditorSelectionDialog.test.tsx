import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from '@testing-library/react';
import NiceModal from '@ebay/nice-modal-react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { EditorType } from 'shared/types';

const openEditor = vi.hoisted(() => vi.fn());
vi.mock('@/components/ui/select', () => import('@/test/SelectStub'));
// The real useOpenInEditor runs; only the request is stubbed.
vi.mock('@/lib/api', () => ({ attemptsApi: { openEditor } }));

import { EditorSelectionDialog } from './EditorSelectionDialog';

const show = async () => {
  render(
    <NiceModal.Provider>
      <div />
    </NiceModal.Provider>
  );
  let result!: Promise<EditorType | null>;
  await act(async () => {
    result = EditorSelectionDialog.show({
      selectedAttemptId: 'a1',
      filePath: 'src/main.rs',
    });
  });
  await screen.findByText('Choose Editor');
  // Wrapped: returning the promise itself would wait for the dialog to close.
  return { result };
};

beforeEach(() => {
  openEditor.mockReset();
  openEditor.mockResolvedValue({ url: null });
});

afterEach(async () => {
  await act(async () => EditorSelectionDialog.remove());
  cleanup();
});

describe('EditorSelectionDialog', () => {
  it('opens the file in VS Code by default', async () => {
    const { result } = await show();
    fireEvent.click(screen.getByRole('button', { name: 'Open Editor' }));
    expect(await result).toBe(EditorType.VS_CODE);
    expect(openEditor).toHaveBeenCalledWith('a1', {
      editor_type: EditorType.VS_CODE,
      file_path: 'src/main.rs',
    });
  });

  it('opens the file in the editor picked from every known editor', async () => {
    const { result } = await show();
    const select = screen.getByRole('combobox') as HTMLSelectElement;
    // Every editor type is offered (plus the stub's blank option).
    expect(select.options).toHaveLength(Object.values(EditorType).length + 1);
    fireEvent.change(select, { target: { value: EditorType.ZED } });
    fireEvent.click(screen.getByRole('button', { name: 'Open Editor' }));
    expect(await result).toBe(EditorType.ZED);
    expect(openEditor).toHaveBeenCalledWith('a1', {
      editor_type: EditorType.ZED,
      file_path: 'src/main.rs',
    });
  });

  it('Cancel resolves null without opening anything', async () => {
    const { result } = await show();
    fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));
    expect(await result).toBeNull();
    expect(openEditor).not.toHaveBeenCalled();
  });
});
