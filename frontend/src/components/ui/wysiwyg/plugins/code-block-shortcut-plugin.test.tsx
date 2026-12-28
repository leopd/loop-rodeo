import { cleanup } from '@testing-library/react';
import { afterEach, describe, expect, it } from 'vitest';
import { $getRoot } from 'lexical';
import { $isCodeNode } from '@lexical/code';
import { CARET, renderLexical, setRawEditorText } from '@/test/LexicalHarness';
import { EDITOR_NODES } from '@/components/ui/wysiwyg/editor-config';

import { CodeBlockShortcutPlugin } from './code-block-shortcut-plugin';

afterEach(cleanup);

function setup() {
  const { editor } = renderLexical(<CodeBlockShortcutPlugin />, {
    nodes: EDITOR_NODES,
  });
  /** Top-level blocks as [type, language?, text]. */
  const blocks = () =>
    editor.getEditorState().read(() =>
      $getRoot()
        .getChildren()
        .map((n) =>
          $isCodeNode(n)
            ? ['code', n.getLanguage() ?? null, n.getTextContent()]
            : [n.getType(), n.getTextContent()]
        )
    );
  return { editor, blocks };
}

describe('CodeBlockShortcutPlugin', () => {
  it('turns the lines between ``` fences into a code block when the closing fence is typed', async () => {
    const { editor, blocks } = setup();
    await setRawEditorText(
      editor,
      'before',
      '```ts',
      'const a = 1;',
      'const b = 2;',
      '```' + CARET
    );
    expect(blocks()).toEqual([
      ['paragraph', 'before'],
      ['code', 'ts', 'const a = 1;\nconst b = 2;'],
    ]);
  });

  it('makes an empty block with no language from back-to-back fences', async () => {
    const { editor, blocks } = setup();
    await setRawEditorText(editor, '```', '```' + CARET);
    expect(blocks()).toEqual([['code', null, '']]);
  });

  it('pairs the closing fence with the nearest opening one', async () => {
    const { editor, blocks } = setup();
    await setRawEditorText(editor, '```js', 'a', '```py', 'b', '```' + CARET);
    expect(blocks()).toEqual([
      ['paragraph', '```js'],
      ['paragraph', 'a'],
      ['code', 'py', 'b'],
    ]);
  });

  it('leaves a lone fence alone', async () => {
    const { editor, blocks } = setup();
    await setRawEditorText(editor, 'text', '```' + CARET);
    expect(blocks()).toEqual([
      ['paragraph', 'text'],
      ['paragraph', '```'],
    ]);
  });

  it('only fires on the line the cursor is in', async () => {
    const { editor, blocks } = setup();
    await setRawEditorText(editor, '```' + CARET, 'code', '```');
    expect(blocks().map((b) => b[0])).toEqual([
      'paragraph',
      'paragraph',
      'paragraph',
    ]);
  });
});
