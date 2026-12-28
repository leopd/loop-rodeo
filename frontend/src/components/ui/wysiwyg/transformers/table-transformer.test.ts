import { describe, expect, it } from 'vitest';
import {
  $createParagraphNode,
  $createTextNode,
  $getRoot,
  createEditor,
} from 'lexical';
import {
  $convertFromMarkdownString,
  $convertToMarkdownString,
  TRANSFORMERS,
} from '@lexical/markdown';
import {
  $createTableCellNode,
  $createTableNode,
  $createTableRowNode,
  $isTableCellNode,
  $isTableNode,
  TableCellHeaderStates,
  type TableNode,
} from '@lexical/table';

import { EDITOR_NODES } from '../editor-config';
import { TABLE_TRANSFORMER } from './table-transformer';

const transformers = [TABLE_TRANSFORMER, ...TRANSFORMERS];

function newEditor() {
  return createEditor({
    nodes: EDITOR_NODES,
    onError: (e) => {
      throw e;
    },
  });
}

/** Import markdown; return each table as rows of [cell text, isHeader]. */
function importTables(markdown: string) {
  const editor = newEditor();
  editor.update(() => $convertFromMarkdownString(markdown, transformers), {
    discrete: true,
  });
  return editor.getEditorState().read(() =>
    $getRoot()
      .getChildren()
      .map((block) =>
        $isTableNode(block)
          ? block
              .getChildren()
              .map((row) =>
                (row as TableNode)
                  .getChildren()
                  .map((cell) =>
                    $isTableCellNode(cell)
                      ? cell.getHeaderStyles() ===
                        TableCellHeaderStates.NO_STATUS
                        ? cell.getTextContent()
                        : `#${cell.getTextContent()}`
                      : '?'
                  )
              )
          : block.getType()
      )
  );
}

const roundTrip = (markdown: string) => {
  const editor = newEditor();
  editor.update(() => $convertFromMarkdownString(markdown, transformers), {
    discrete: true,
  });
  return editor
    .getEditorState()
    .read(() => $convertToMarkdownString(transformers));
};

/** Build a table from rows of cell text ('#' prefix = header) and export it. */
function exportTable(rows: string[][]) {
  const editor = newEditor();
  editor.update(
    () => {
      const table = $createTableNode();
      for (const cells of rows) {
        const row = $createTableRowNode();
        for (const text of cells) {
          const header = text.startsWith('#');
          const cell = $createTableCellNode(
            header ? TableCellHeaderStates.ROW : TableCellHeaderStates.NO_STATUS
          );
          for (const line of (header ? text.slice(1) : text).split('\n')) {
            cell.append($createParagraphNode().append($createTextNode(line)));
          }
          row.append(cell);
        }
        table.append(row);
      }
      $getRoot().clear().append(table);
    },
    { discrete: true }
  );
  return editor
    .getEditorState()
    .read(() => $convertToMarkdownString(transformers));
}

describe('TABLE_TRANSFORMER import', () => {
  it('collects consecutive rows into one table', () => {
    expect(importTables('| a | b |\n| 1 | 2 |')).toEqual([
      [
        ['a', 'b'],
        ['1', '2'],
      ],
    ]);
  });

  it('starts a new table after other content', () => {
    expect(importTables('| a |\n\ntext\n\n| b |')).toEqual([
      [['a']],
      'paragraph',
      [['b']],
    ]);
  });

  it('parses inline markdown and escaped newlines inside cells', () => {
    const editor = newEditor();
    editor.update(
      () =>
        $convertFromMarkdownString('| **bold** | one\\ntwo |', transformers),
      { discrete: true }
    );
    const cells = editor.getEditorState().read(() => {
      const table = $getRoot().getFirstChild() as TableNode;
      const row = table.getFirstChild() as TableNode;
      return row.getChildren().map((cell) => ({
        text: cell.getTextContent(),
        html: (cell as TableNode)
          .getAllTextNodes()
          .map((t) => [t.getTextContent(), t.hasFormat('bold')]),
      }));
    });
    expect(cells[0].html).toEqual([['bold', true]]);
    expect(cells[1].text).toContain('one');
    expect(cells[1].text).toContain('two');
    expect(cells[1].text).not.toContain('\\n');
  });

  it('ignores a row with no cell content', () => {
    expect(importTables('|  |  |')).toEqual(['paragraph']);
  });

  // BUG (also the skipped 'table' round trip in editor-config.test.ts): on
  // import, `replace` reads the divider line from `parentNode.getTextContent()`,
  // but Lexical's `$importBlocks` strips the matched text out of the paragraph
  // before calling `replace`, so it is always empty and the check never
  // matches. The divider becomes a row of "---" cells and no header is marked.
  it.skip('turns the divider line into a header row', () => {
    expect(importTables('| a | b |\n| --- | --- |\n| 1 | 2 |')).toEqual([
      [
        ['#a', '#b'],
        ['1', '2'],
      ],
    ]);
  });
});

describe('TABLE_TRANSFORMER export', () => {
  it('writes a divider after the header row', () => {
    expect(
      exportTable([
        ['#a', '#b'],
        ['1', '2'],
      ])
    ).toBe('| a | b |\n| --- | --- |\n| 1 | 2 |');
  });

  it('treats the first row as the header of a multi-row table', () => {
    expect(exportTable([['a'], ['1']])).toBe('| a |\n| --- |\n| 1 |');
  });

  it('round-trips a table without a divider line', () => {
    expect(roundTrip('| a | b |')).toBe('| a | b |');
  });

  it('writes a lone non-header row without a divider', () => {
    expect(exportTable([['a', 'b']])).toBe('| a | b |');
    expect(exportTable([['#a']])).toBe('| a |\n| --- |');
  });

  // BUG: a cell holding more than one paragraph (which is what importing
  // `one\ntwo` produces) is exported with the paragraphs run together, so a
  // multi-line cell loses its line break on the first save. `export` only
  // escapes newlines inside a single text, and `traverseChildren` joins the
  // cell's paragraphs with nothing.
  it.skip('keeps a line break inside a cell', () => {
    expect(exportTable([['one\ntwo']])).toBe('| one\\ntwo |');
    expect(roundTrip('| one\\ntwo |')).toBe('| one\\ntwo |');
  });
});
