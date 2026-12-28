import { act, cleanup } from '@testing-library/react';
import { useEffect } from 'react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import {
  KEY_ENTER_COMMAND,
  KEY_MODIFIER_COMMAND,
  type LexicalEditor,
} from 'lexical';
import { TRANSFORMERS } from '@lexical/markdown';
import type { SendMessageShortcut } from 'shared/types';
import { renderLexical, setEditorText } from '@/test/LexicalHarness';
import { useTypeaheadOpen } from '@/components/ui/wysiwyg/context/typeahead-open-context';

import { KeyboardCommandsPlugin } from './keyboard-commands-plugin';

afterEach(cleanup);

function OpenTypeahead() {
  const { setIsOpen } = useTypeaheadOpen();
  useEffect(() => setIsOpen(true), [setIsOpen]);
  return null;
}

function setup({
  sendShortcut,
  withShift = true,
  typeaheadOpen = false,
}: {
  sendShortcut?: SendMessageShortcut;
  withShift?: boolean;
  typeaheadOpen?: boolean;
} = {}) {
  const calls: string[] = [];
  const onCmdEnter = vi.fn(() => calls.push('submit'));
  const onShiftCmdEnter = vi.fn(() => calls.push('shift-submit'));
  const onChange = vi.fn((md: string) => calls.push(`change:${md}`));
  const { editor } = renderLexical(
    <>
      <KeyboardCommandsPlugin
        onCmdEnter={onCmdEnter}
        onShiftCmdEnter={withShift ? onShiftCmdEnter : undefined}
        onChange={onChange}
        transformers={TRANSFORMERS}
        sendShortcut={sendShortcut}
      />
      {typeaheadOpen && <OpenTypeahead />}
    </>
  );
  return { editor, calls, onCmdEnter, onShiftCmdEnter };
}

type Mods = { metaKey?: boolean; ctrlKey?: boolean; shiftKey?: boolean };

/**
 * Lexical routes a keydown to KEY_MODIFIER_COMMAND when a modifier is held
 * and to KEY_ENTER_COMMAND for Enter; dispatch both the way it would.
 * Returns whether a handler claimed the key.
 */
function pressEnter(editor: LexicalEditor, mods: Mods = {}): boolean {
  const event = new KeyboardEvent('keydown', { key: 'Enter', ...mods });
  let handled = false;
  act(() => {
    if (mods.metaKey || mods.ctrlKey) {
      handled = editor.dispatchCommand(KEY_MODIFIER_COMMAND, event);
    }
    if (!handled) handled = editor.dispatchCommand(KEY_ENTER_COMMAND, event);
  });
  return handled;
}

describe('KeyboardCommandsPlugin', () => {
  describe('default (Cmd/Ctrl+Enter sends)', () => {
    it('flushes the markdown, then submits, on Cmd+Enter and Ctrl+Enter', async () => {
      const { editor, calls } = setup();
      await setEditorText(editor, 'hello `x`');

      expect(pressEnter(editor, { metaKey: true })).toBe(true);
      expect(pressEnter(editor, { ctrlKey: true })).toBe(true);
      expect(calls).toEqual([
        'change:hello `x`',
        'submit',
        'change:hello `x`',
        'submit',
      ]);
    });

    it('leaves plain Enter to the editor', () => {
      const { editor, onCmdEnter } = setup();
      expect(pressEnter(editor)).toBe(false);
      expect(pressEnter(editor, { shiftKey: true })).toBe(false);
      expect(onCmdEnter).not.toHaveBeenCalled();
    });

    it('Cmd+Shift+Enter runs the alternate action', () => {
      const { editor, calls } = setup();
      expect(pressEnter(editor, { metaKey: true, shiftKey: true })).toBe(true);
      expect(calls).toEqual(['shift-submit']);
    });

    it('swallows Cmd+Shift+Enter without an alternate action', () => {
      // No newline gets inserted, and nothing is sent.
      const { editor, calls } = setup({ withShift: false });
      expect(pressEnter(editor, { metaKey: true, shiftKey: true })).toBe(true);
      expect(calls).toEqual([]);
    });
  });

  describe('Enter sends', () => {
    it('submits on plain Enter', () => {
      const { editor, calls } = setup({ sendShortcut: 'Enter' });
      expect(pressEnter(editor)).toBe(true);
      expect(calls).toEqual(['change:', 'submit']);
    });

    it('leaves Shift+Enter and Cmd+Enter to insert a newline', () => {
      const { editor, onCmdEnter } = setup({ sendShortcut: 'Enter' });
      expect(pressEnter(editor, { shiftKey: true })).toBe(false);
      expect(pressEnter(editor, { metaKey: true })).toBe(false);
      expect(pressEnter(editor, { ctrlKey: true })).toBe(false);
      expect(onCmdEnter).not.toHaveBeenCalled();
    });

    it('lets an open typeahead menu have Enter', () => {
      const { editor, onCmdEnter } = setup({
        sendShortcut: 'Enter',
        typeaheadOpen: true,
      });
      expect(pressEnter(editor)).toBe(false);
      expect(onCmdEnter).not.toHaveBeenCalled();
    });
  });

  it('does nothing without submit handlers', () => {
    const { editor } = renderLexical(<KeyboardCommandsPlugin />);
    expect(pressEnter(editor, { metaKey: true })).toBe(false);
  });
});
