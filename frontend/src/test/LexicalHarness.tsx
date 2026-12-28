import { act, render, type RenderResult } from '@testing-library/react';
import type { ReactNode } from 'react';
import { LexicalComposer } from '@lexical/react/LexicalComposer';
import { ContentEditable } from '@lexical/react/LexicalContentEditable';
import { LexicalErrorBoundary } from '@lexical/react/LexicalErrorBoundary';
import { RichTextPlugin } from '@lexical/react/LexicalRichTextPlugin';
import { useLexicalComposerContext } from '@lexical/react/LexicalComposerContext';
import {
  $createParagraphNode,
  $createTextNode,
  $getRoot,
  $isTextNode,
  type Klass,
  type LexicalEditor,
  type LexicalNode,
  type TextNode,
} from 'lexical';
import {
  TypeaheadOpenProvider,
  useTypeaheadOpen,
} from '@/components/ui/wysiwyg/context/typeahead-open-context';

// A bare Lexical rich-text editor for testing a WYSIWYG plugin against the
// real editor. jsdom can't type into a contenteditable, so tests set the
// document and selection with `setEditorText` and dispatch key commands with
// `editor.dispatchCommand`.

export interface LexicalHarness extends RenderResult {
  editor: LexicalEditor;
  /** Whether a typeahead menu has reported itself open. */
  typeaheadOpen: () => boolean;
  /** Re-render with new plugins, keeping the same editor. */
  rerenderPlugins: (plugins: ReactNode) => void;
}

export function renderLexical(
  plugins: ReactNode,
  { nodes = [] }: { nodes?: Klass<LexicalNode>[] } = {}
): LexicalHarness {
  let editor: LexicalEditor | null = null;
  let typeaheadOpen = false;

  function Capture() {
    [editor] = useLexicalComposerContext();
    typeaheadOpen = useTypeaheadOpen().isOpen;
    return null;
  }

  const initialConfig = {
    namespace: 'test',
    nodes,
    onError: (e: Error) => {
      throw e;
    },
  };
  const tree = (children: ReactNode) => (
    <LexicalComposer initialConfig={initialConfig}>
      <TypeaheadOpenProvider>
        <RichTextPlugin
          contentEditable={<ContentEditable />}
          ErrorBoundary={LexicalErrorBoundary}
        />
        {children}
        <Capture />
      </TypeaheadOpenProvider>
    </LexicalComposer>
  );
  const result = render(tree(plugins));

  if (!editor) throw new Error('editor did not mount');
  return {
    ...result,
    editor,
    typeaheadOpen: () => typeaheadOpen,
    rerenderPlugins: (next) => result.rerender(tree(next)),
  };
}

/** Marks where `setEditorText` puts the cursor. */
export const CARET = '‸';

/**
 * Replace the document with `paragraphs` (`backticks` mark inline code). The
 * cursor goes at the `CARET` marker if there is one, else at the end of the
 * first paragraph.
 */
export function setEditorText(editor: LexicalEditor, ...paragraphs: string[]) {
  return fillEditor(editor, paragraphs, true);
}

/** `setEditorText` without the inline-code markup: backticks are literal. */
export function setRawEditorText(
  editor: LexicalEditor,
  ...paragraphs: string[]
) {
  return fillEditor(editor, paragraphs, false);
}

async function fillEditor(
  editor: LexicalEditor,
  paragraphs: string[],
  inlineCode: boolean
) {
  await act(async () => {
    editor.update(() => {
      const root = $getRoot();
      root.clear();
      let cursor: [TextNode, number] | null = null;
      let firstEnd: [TextNode, number] | null = null;
      for (const p of paragraphs) {
        const para = $createParagraphNode();
        (inlineCode ? p.split('`') : [p]).forEach((segment, i) => {
          if (!segment) return;
          const caretAt = segment.indexOf(CARET);
          const text = $createTextNode(segment.replace(CARET, ''));
          if (i % 2 === 1) text.toggleFormat('code');
          para.append(text);
          if (caretAt >= 0) cursor = [text, caretAt];
        });
        root.append(para);
        const last = para.getLastChild() as TextNode | null;
        if (!firstEnd && last) firstEnd = [last, last.getTextContentSize()];
      }
      const target = cursor ?? firstEnd;
      if (target) target[0].select(target[1], target[1]);
      else root.selectStart();
    });
  });
}

/** Top-level blocks as text, with inline code wrapped in backticks. */
export function editorParagraphs(editor: LexicalEditor): string[] {
  return editor.getEditorState().read(() =>
    $getRoot()
      .getChildren()
      .map((p) =>
        'getChildren' in p
          ? (p as unknown as { getChildren(): LexicalNode[] })
              .getChildren()
              .map((n) =>
                $isTextNode(n) && n.hasFormat('code')
                  ? `\`${n.getTextContent()}\``
                  : n.getTextContent()
              )
              .join('')
          : p.getTextContent()
      )
  );
}

/** Rows of an open `TypeaheadMenu` (they carry no role). */
export function typeaheadMenuItems(): HTMLElement[] {
  return Array.from(
    document.body.querySelectorAll<HTMLElement>('div.cursor-pointer')
  );
}

/**
 * Layout APIs jsdom lacks that Lexical's typeahead and the Radix popover it
 * renders into call. Call from `beforeEach`.
 */
export function stubTypeaheadLayout() {
  globalThis.ResizeObserver ??= class {
    observe() {}
    unobserve() {}
    disconnect() {}
  } as unknown as typeof ResizeObserver;
  Range.prototype.getBoundingClientRect ??= () => new DOMRect();
  Range.prototype.getClientRects ??= () => [] as unknown as DOMRectList;
  Element.prototype.scrollIntoView ??= () => {};
}
