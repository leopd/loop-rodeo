import { act, cleanup, fireEvent } from '@testing-library/react';
import { afterEach, beforeAll, describe, expect, it } from 'vitest';
import { $getRoot, PASTE_COMMAND, type LexicalEditor } from 'lexical';
import {
  CARET,
  editorParagraphs,
  renderLexical,
  setEditorText,
} from '@/test/LexicalHarness';
import {
  EDITOR_NODES,
  EDITOR_TRANSFORMERS,
} from '@/components/ui/wysiwyg/editor-config';

import { PasteMarkdownPlugin } from './paste-markdown-plugin';

// jsdom has no ClipboardEvent (the plugin only reads `clipboardData`), nor
// the DragEvent Lexical's own paste handler checks for.
beforeAll(() => {
  if (typeof globalThis.ClipboardEvent === 'undefined') {
    class FakeClipboardEvent extends Event {
      clipboardData: DataTransfer | null = null;
    }
    globalThis.ClipboardEvent =
      FakeClipboardEvent as unknown as typeof ClipboardEvent;
  }
  if (typeof globalThis.DragEvent === 'undefined') {
    globalThis.DragEvent =
      class extends Event {} as unknown as typeof DragEvent;
  }
});

afterEach(cleanup);

/** Dispatch a paste and let the editor commit (Lexical updates are async). */
async function paste(
  editor: LexicalEditor,
  data: Record<string, string>
): Promise<{ handled: boolean; prevented: boolean }> {
  const event = new ClipboardEvent('paste', { cancelable: true });
  Object.defineProperty(event, 'clipboardData', {
    value: {
      types: Object.keys(data),
      files: [],
      getData: (type: string) => data[type] ?? '',
    },
  });
  let handled = false;
  await act(async () => {
    handled = editor.dispatchCommand(PASTE_COMMAND, event);
  });
  return { handled, prevented: event.defaultPrevented };
}

function setup() {
  const harness = renderLexical(
    <PasteMarkdownPlugin transformers={EDITOR_TRANSFORMERS} />,
    { nodes: EDITOR_NODES }
  );
  const root = harness.container.querySelector(
    '[contenteditable]'
  ) as HTMLElement;
  return { ...harness, root };
}

/** Text with bold runs wrapped in ** (so formatting is visible). */
function boldMarkup(editor: LexicalEditor) {
  return editor.getEditorState().read(() =>
    $getRoot()
      .getAllTextNodes()
      .map((n) =>
        n.hasFormat('bold') ? `**${n.getTextContent()}**` : n.getTextContent()
      )
      .join('')
  );
}

describe('PasteMarkdownPlugin', () => {
  it('converts pasted markdown into formatted text at the cursor', async () => {
    const { editor } = setup();
    await setEditorText(editor, `say ${CARET}!`);
    const result = await paste(editor, { 'text/plain': '**hi** there' });

    expect(result).toEqual({ handled: true, prevented: true });
    expect(editorParagraphs(editor)).toEqual(['say hi there!']);
    expect(boldMarkup(editor)).toBe('say **hi** there!');
  });

  it('inserts block markdown as blocks', async () => {
    const { editor } = setup();
    await setEditorText(editor, '');
    await paste(editor, { 'text/plain': '- one\n- two' });
    const types = editor.getEditorState().read(() =>
      $getRoot()
        .getChildren()
        .map((n) => n.getType())
    );
    expect(types).toContain('list');
    expect(editorParagraphs(editor).join('\n')).toContain('one');
    expect(editorParagraphs(editor).join('\n')).toContain('two');
  });

  it('Cmd+Shift+V pastes the raw text', async () => {
    const { editor, root } = setup();
    await setEditorText(editor, '');
    fireEvent.keyDown(root, { key: 'V', metaKey: true, shiftKey: true });
    await paste(editor, { 'text/plain': '**hi**' });
    expect(editorParagraphs(editor)).toEqual(['**hi**']);

    // Releasing the keys goes back to converting.
    fireEvent.keyUp(root, { key: 'Shift' });
    await setEditorText(editor, '');
    await paste(editor, { 'text/plain': '**hi**' });
    expect(boldMarkup(editor)).toBe('**hi**');
    expect(editorParagraphs(editor)).toEqual(['hi']);
  });

  it('leaves HTML pastes to Lexical', async () => {
    const { editor } = setup();
    await setEditorText(editor, '');
    const result = await paste(editor, {
      'text/html': '<b>hi</b>',
      'text/plain': '*hi*',
    });
    // Lexical's own handler took it: the HTML's bold, not the markdown's
    // italics.
    expect(result.handled).toBe(true);
    expect(boldMarkup(editor)).toBe('**hi**');
  });

  it('ignores a paste with no text', async () => {
    const { editor } = setup();
    await setEditorText(editor, 'x');
    await paste(editor, { 'text/plain': '' });
    expect(editorParagraphs(editor)).toEqual(['x']);
  });
});
