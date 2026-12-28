import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, renderHook } from '@testing-library/react';
import { EditorType, type Project } from 'shared/types';
import { ProjectEditorSelectionDialog } from '@/components/dialogs/projects/ProjectEditorSelectionDialog';
import { useOpenProjectInEditor } from './useOpenProjectInEditor';

vi.mock('@/components/dialogs/projects/ProjectEditorSelectionDialog', () => ({
  ProjectEditorSelectionDialog: { show: vi.fn() },
}));

const fetchMock = vi.fn();
const project = { id: 'p1', name: 'P' } as Project;
const fail = () => new Response('{}', { status: 500 });

beforeEach(() => {
  vi.stubGlobal('fetch', fetchMock);
  vi.spyOn(console, 'error').mockImplementation(() => {});
  vi.spyOn(window, 'open').mockImplementation(() => null);
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  fetchMock.mockReset();
  vi.mocked(ProjectEditorSelectionDialog.show).mockReset();
});

describe('useOpenProjectInEditor', () => {
  it('opens the project, following a returned URL', async () => {
    fetchMock.mockResolvedValue(
      new Response(JSON.stringify({ success: true, data: { url: 'x://y' } }))
    );
    const { result } = renderHook(() => useOpenProjectInEditor(project));
    await result.current(EditorType.VS_CODE);
    expect(fetchMock.mock.calls[0][0]).toBe('/api/projects/p1/open-editor');
    expect(JSON.parse(fetchMock.mock.calls[0][1].body)).toEqual({
      editor_type: 'VS_CODE',
      file_path: null,
    });
    expect(window.open).toHaveBeenCalledWith('x://y', '_blank');
  });

  it('offers a choice of editor when the default fails', async () => {
    fetchMock.mockResolvedValue(fail());
    const { result } = renderHook(() => useOpenProjectInEditor(project));
    await result.current();
    expect(ProjectEditorSelectionDialog.show).toHaveBeenCalledWith({
      selectedProject: project,
    });
  });

  it('uses the caller’s dialog, and stays quiet for an explicit editor', async () => {
    fetchMock.mockImplementation(async () => fail());
    const onShow = vi.fn();
    const { result } = renderHook(() =>
      useOpenProjectInEditor(project, onShow)
    );
    await result.current(EditorType.ZED);
    expect(onShow).not.toHaveBeenCalled();
    await result.current();
    expect(onShow).toHaveBeenCalledTimes(1);
    expect(ProjectEditorSelectionDialog.show).not.toHaveBeenCalled();
  });

  it('does nothing without a project', async () => {
    const { result } = renderHook(() => useOpenProjectInEditor(null));
    await result.current();
    expect(fetchMock).not.toHaveBeenCalled();
  });
});
