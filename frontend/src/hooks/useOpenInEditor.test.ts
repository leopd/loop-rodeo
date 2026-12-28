import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, renderHook } from '@testing-library/react';
import { EditorType } from 'shared/types';
import { EditorSelectionDialog } from '@/components/dialogs/tasks/EditorSelectionDialog';
import { useOpenInEditor } from './useOpenInEditor';

vi.mock('@/components/dialogs/tasks/EditorSelectionDialog', () => ({
  EditorSelectionDialog: { show: vi.fn() },
}));

const fetchMock = vi.fn();
const ok = (data: unknown) =>
  new Response(JSON.stringify({ success: true, data }));
const fail = () =>
  new Response(JSON.stringify({ success: false, message: 'no editor' }), {
    status: 400,
  });

beforeEach(() => {
  vi.stubGlobal('fetch', fetchMock);
  vi.spyOn(console, 'error').mockImplementation(() => {});
  vi.spyOn(window, 'open').mockImplementation(() => null);
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  fetchMock.mockReset();
  vi.mocked(EditorSelectionDialog.show).mockReset();
});

describe('useOpenInEditor', () => {
  it('asks the server to open the worktree, at a file if given', async () => {
    fetchMock.mockResolvedValue(ok({ url: null }));
    const { result } = renderHook(() => useOpenInEditor('a1'));
    await result.current({ editorType: EditorType.ZED, filePath: 'src/x.ts' });
    expect(fetchMock.mock.calls[0][0]).toBe(
      '/api/task-attempts/a1/open-editor'
    );
    expect(JSON.parse(fetchMock.mock.calls[0][1].body)).toEqual({
      editor_type: 'ZED',
      file_path: 'src/x.ts',
    });
    expect(window.open).not.toHaveBeenCalled();
  });

  it('opens a returned URL in a new tab (remote editors)', async () => {
    fetchMock.mockResolvedValue(ok({ url: 'vscode://open' }));
    const { result } = renderHook(() => useOpenInEditor('a1'));
    await result.current();
    expect(JSON.parse(fetchMock.mock.calls[0][1].body)).toEqual({
      editor_type: null,
      file_path: null,
    });
    expect(window.open).toHaveBeenCalledWith('vscode://open', '_blank');
  });

  it('lets the user pick an editor when the default one fails', async () => {
    fetchMock.mockResolvedValue(fail());
    const { result } = renderHook(() => useOpenInEditor('a1'));
    await result.current({ filePath: 'f' });
    expect(EditorSelectionDialog.show).toHaveBeenCalledWith({
      selectedAttemptId: 'a1',
      filePath: 'f',
    });
  });

  it('uses the caller’s dialog when given one', async () => {
    fetchMock.mockResolvedValue(fail());
    const onShow = vi.fn();
    const { result } = renderHook(() => useOpenInEditor('a1', onShow));
    await result.current();
    expect(onShow).toHaveBeenCalled();
    expect(EditorSelectionDialog.show).not.toHaveBeenCalled();
  });

  it('does not offer a choice when an explicitly chosen editor fails', async () => {
    fetchMock.mockResolvedValue(fail());
    const onShow = vi.fn();
    const { result } = renderHook(() => useOpenInEditor('a1', onShow));
    await result.current({ editorType: EditorType.CURSOR });
    expect(onShow).not.toHaveBeenCalled();
  });

  it('does nothing without an attempt', async () => {
    const { result } = renderHook(() => useOpenInEditor(undefined));
    await result.current();
    expect(fetchMock).not.toHaveBeenCalled();
  });
});
