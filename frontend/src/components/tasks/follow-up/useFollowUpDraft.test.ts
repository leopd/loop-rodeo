import { act, cleanup, renderHook } from '@testing-library/react';
import { afterEach, describe, expect, it } from 'vitest';
import { useFollowUpDraft } from './useFollowUpDraft';

type Props = {
  remoteMessage: string | undefined;
  isRemoteLoading: boolean;
  isFocused: boolean;
};

function setup(initial: Partial<Props> = {}) {
  const props: Props = {
    remoteMessage: undefined,
    isRemoteLoading: false,
    isFocused: false,
    ...initial,
  };
  return renderHook((p: Props) => useFollowUpDraft(p), {
    initialProps: props,
  });
}

afterEach(cleanup);

describe('useFollowUpDraft', () => {
  it('adopts the remote draft once it loads', () => {
    const { result, rerender } = setup({ isRemoteLoading: true });
    expect(result.current.message).toBe('');
    rerender({
      remoteMessage: 'saved draft',
      isRemoteLoading: false,
      isFocused: false,
    });
    expect(result.current.message).toBe('saved draft');
  });

  it('keeps unsaved typing when focus leaves the editor (Tab to Send)', () => {
    const { result, rerender } = setup({
      remoteMessage: 'hello',
      isFocused: true,
    });
    act(() => result.current.editMessage('hello world'));

    // Focus moves to the Send button before the debounced save lands
    rerender({
      remoteMessage: 'hello',
      isRemoteLoading: false,
      isFocused: false,
    });
    expect(result.current.message).toBe('hello world');
  });

  it('ignores a stale echo of an earlier save after blur', () => {
    const { result, rerender } = setup({ isFocused: true });
    act(() => result.current.editMessage('abc'));
    act(() => result.current.editMessage('abcdef'));
    rerender({
      remoteMessage: undefined,
      isRemoteLoading: false,
      isFocused: false,
    });

    // Save of "abc" echoes back, then the save of "abcdef"
    rerender({
      remoteMessage: 'abc',
      isRemoteLoading: false,
      isFocused: false,
    });
    expect(result.current.message).toBe('abcdef');
    rerender({
      remoteMessage: 'abcdef',
      isRemoteLoading: false,
      isFocused: false,
    });
    expect(result.current.message).toBe('abcdef');
  });

  it('follows remote changes again once the edit has been echoed', () => {
    const { result, rerender } = setup({ isFocused: true });
    act(() => result.current.editMessage('mine'));
    rerender({
      remoteMessage: 'mine',
      isRemoteLoading: false,
      isFocused: true,
    });
    rerender({
      remoteMessage: 'mine',
      isRemoteLoading: false,
      isFocused: false,
    });

    // e.g. edited in another tab
    rerender({
      remoteMessage: 'theirs',
      isRemoteLoading: false,
      isFocused: false,
    });
    expect(result.current.message).toBe('theirs');
  });

  it('does not overwrite while focused', () => {
    const { result, rerender } = setup({
      remoteMessage: 'a',
      isFocused: false,
    });
    rerender({ remoteMessage: 'a', isRemoteLoading: false, isFocused: true });
    rerender({ remoteMessage: 'b', isRemoteLoading: false, isFocused: true });
    expect(result.current.message).toBe('a');
  });

  it('syncFromRemote clears the message after markSaved', () => {
    const { result } = setup();
    act(() => result.current.editMessage('queued text'));
    act(() => result.current.syncFromRemote(''));
    expect(result.current.message).toBe('queued text');

    act(() => result.current.markSaved());
    act(() => result.current.syncFromRemote(''));
    expect(result.current.message).toBe('');
  });

  it('resetMessage discards the unsaved edit', () => {
    const { result, rerender } = setup({ isFocused: true });
    act(() => result.current.editMessage('sent'));
    act(() => result.current.resetMessage(''));
    expect(result.current.message).toBe('');

    rerender({
      remoteMessage: 'other',
      isRemoteLoading: false,
      isFocused: false,
    });
    expect(result.current.message).toBe('other');
  });

  it('applies functional edits to the latest message', () => {
    const { result } = setup({ remoteMessage: 'base' });
    act(() => result.current.editMessage((prev) => `${prev} + image`));
    expect(result.current.message).toBe('base + image');
  });
});
