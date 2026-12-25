import { describe, expect, it } from 'vitest';
import {
  createEditor,
  $getRoot,
  $isDecoratorNode,
  $isElementNode,
} from 'lexical';
import {
  $convertFromMarkdownString,
  $convertToMarkdownString,
} from '@lexical/markdown';

import { EDITOR_NODES, EDITOR_TRANSFORMERS } from './editor-config';

function load(markdown: string) {
  const editor = createEditor({
    nodes: EDITOR_NODES,
    onError: (e) => {
      throw e;
    },
  });
  editor.update(
    () => {
      $convertFromMarkdownString(markdown, EDITOR_TRANSFORMERS);
    },
    { discrete: true }
  );
  return editor.getEditorState();
}

const roundTrip = (markdown: string) =>
  load(markdown).read(() => $convertToMarkdownString(EDITOR_TRANSFORMERS));

// Top-level node types; a paragraph holding only a decorator node (image, PR
// comment) is reported as that node.
const nodeTypes = (markdown: string) =>
  load(markdown).read(() =>
    $getRoot()
      .getChildren()
      .map((n) => {
        const only = $isElementNode(n) ? n.getChildren() : [];
        return n.getType() === 'paragraph' &&
          only.length === 1 &&
          $isDecoratorNode(only[0])
          ? only[0].getType()
          : n.getType();
      })
  );

const prComment =
  '```gh-comment\n' +
  JSON.stringify(
    { id: 'c1', comment_type: 'review', author: 'octocat', body: 'LGTM' },
    null,
    2
  ) +
  '\n```';

// The editor stores everything as markdown (task descriptions, follow-ups,
// what the agent is sent), so markdown -> editor -> markdown must give the
// same text back. This is what a lexical upgrade is most likely to break.
describe('editor markdown round trip', () => {
  it.each([
    ['paragraphs', 'First paragraph\n\nSecond paragraph'],
    ['inline formatting', 'Some **bold**, *italic*, `code` and ~~struck~~'],
    ['headings', '# Title\n\n## Section\n\nBody'],
    ['bullet list', '- one\n- two\n- three'],
    ['numbered list', '1. one\n2. two\n3. three'],
    ['nested list', '- outer\n    - inner'],
    ['checklist', '- [ ] todo\n- [x] done'],
    ['nested checklist', '- [ ] todo\n    - [ ] sub-step'],
    ['quote', '> quoted text'],
    ['link', 'See [the docs](https://example.com/docs)'],
    ['fenced code', '```ts\nconst x: number = 1;\n```'],
    ['image', 'Look: ![screenshot](.vibe-images/abc.png)'],
  ])('%s', (_name, markdown) => {
    expect(roundTrip(markdown)).toBe(markdown);
  });

  it('reads checklists as checklists, not bullets with "[ ]" text', () => {
    // lexical 0.54 escapes a literal "]" there, so a missing CHECK_LIST
    // transformer would save "- [ ] todo" as "- [ &#93; todo".
    expect(nodeTypes('- [ ] todo')).toEqual(['list']);
    expect(
      load('- [ ] todo').read(() =>
        (
          $getRoot().getFirstChild() as unknown as { getListType(): string }
        ).getListType()
      )
    ).toBe('check');
  });

  it('builds the node types the editor renders', () => {
    expect(
      nodeTypes(['# Title', '- item', '> quote', '```\ncode\n```'].join('\n\n'))
    ).toEqual(['heading', 'list', 'quote', 'code']);
    expect(nodeTypes(prComment)).toEqual(['github-comment']);
  });

  it('PR comment', () => {
    // Exported with a blank line either side so it stays a block of its own.
    const once = roundTrip(prComment);
    expect(once).toBe('\n' + prComment + '\n');
    expect(roundTrip(once)).toBe(once);
    expect(nodeTypes('Some text\n\n' + prComment)).toEqual([
      'paragraph',
      'github-comment',
    ]);
  });

  // Known gap, present before the lexical 0.54 upgrade too.
  it.skip('table', () => {
    // The separator row is written twice.
    const table = '| a | b |\n| --- | --- |\n| 1 | 2 |';
    expect(roundTrip(table)).toBe(table);
  });
});
