import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, renderHook, waitFor } from '@testing-library/react';
import { EditorType } from 'shared/types';
import { useEditorAvailability } from './useEditorAvailability';

const fetchMock = vi.fn();
const ok = (data: unknown) =>
  new Response(JSON.stringify({ success: true, data }));

beforeEach(() => {
  vi.stubGlobal('fetch', fetchMock);
  vi.spyOn(console, 'error').mockImplementation(() => {});
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  fetchMock.mockReset();
});

describe('useEditorAvailability', () => {
  it('does not check a custom editor, or none', () => {
    expect(
      renderHook(() => useEditorAvailability(EditorType.CUSTOM)).result.current
    ).toBeNull();
    expect(
      renderHook(() => useEditorAvailability(undefined)).result.current
    ).toBeNull();
    expect(fetchMock).not.toHaveBeenCalled();
  });

  it.each([
    [true, 'available'],
    [false, 'unavailable'],
  ])('reports available=%s as %s', async (available, state) => {
    fetchMock.mockResolvedValue(ok({ available }));
    const { result } = renderHook(() => useEditorAvailability(EditorType.ZED));
    expect(result.current).toBe('checking');
    await waitFor(() => expect(result.current).toBe(state));
    expect(fetchMock.mock.calls[0][0]).toBe(
      '/api/editors/check-availability?editor_type=ZED'
    );
  });

  it('goes back to unknown when the check fails', async () => {
    fetchMock.mockResolvedValue(new Response('{}', { status: 500 }));
    const { result } = renderHook(() =>
      useEditorAvailability(EditorType.VS_CODE)
    );
    expect(result.current).toBe('checking');
    await waitFor(() => expect(result.current).toBeNull());
  });

  it('clears the state when switched to a custom editor', async () => {
    fetchMock.mockResolvedValue(ok({ available: true }));
    const { result, rerender } = renderHook(
      ({ editor }) => useEditorAvailability(editor),
      { initialProps: { editor: EditorType.CURSOR } }
    );
    await waitFor(() => expect(result.current).toBe('available'));
    rerender({ editor: EditorType.CUSTOM });
    expect(result.current).toBeNull();
  });

  it('shows the result for the editor selected now, not a slower earlier one', async () => {
    let answerZed!: (r: Response) => void;
    fetchMock.mockImplementation((url: string) =>
      url.includes('ZED')
        ? new Promise<Response>((r) => (answerZed = r))
        : Promise.resolve(ok({ available: false }))
    );
    const { result, rerender } = renderHook(
      ({ editor }) => useEditorAvailability(editor),
      { initialProps: { editor: EditorType.ZED } }
    );
    rerender({ editor: EditorType.CURSOR });
    await waitFor(() => expect(result.current).toBe('unavailable'));

    answerZed(ok({ available: true }));
    await new Promise((r) => setTimeout(r, 10));
    expect(result.current).toBe('unavailable');
  });

  it('stays cleared when a check finishes after switching to a custom editor', async () => {
    let answer!: (r: Response) => void;
    fetchMock.mockImplementation(
      () => new Promise<Response>((r) => (answer = r))
    );
    const { result, rerender } = renderHook(
      ({ editor }) => useEditorAvailability(editor),
      { initialProps: { editor: EditorType.CURSOR } }
    );
    rerender({ editor: EditorType.CUSTOM });
    answer(ok({ available: true }));
    await new Promise((r) => setTimeout(r, 10));
    expect(result.current).toBeNull();
  });
});
