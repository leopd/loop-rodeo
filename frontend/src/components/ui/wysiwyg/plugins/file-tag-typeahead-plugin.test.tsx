import { act, cleanup, fireEvent, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import {
  KEY_ARROW_DOWN_COMMAND,
  KEY_ENTER_COMMAND,
  type LexicalEditor,
} from 'lexical';
import type { SearchResultItem } from '@/lib/searchTagsAndFiles';
import {
  editorParagraphs,
  renderLexical,
  setEditorText,
  stubTypeaheadLayout,
  typeaheadMenuItems as menuItems,
} from '@/test/LexicalHarness';

import { FileTagTypeaheadPlugin } from './file-tag-typeahead-plugin';

// The real Lexical editor and typeahead plugin, with only the search request
// stubbed.

const search = vi.hoisted(() => ({ fn: vi.fn() }));
vi.mock('@/lib/searchTagsAndFiles', () => ({
  searchTagsAndFiles: search.fn,
}));

function tag(name: string, content: string): SearchResultItem {
  return {
    type: 'tag',
    tag: { id: name, tag_name: name, content, created_at: '', updated_at: '' },
  };
}

function file(path: string): SearchResultItem {
  return {
    type: 'file',
    file: {
      path,
      name: path.split('/').pop()!,
      is_file: true,
      match_type: 'FileName',
      score: BigInt(1),
    },
  };
}

let editor: LexicalEditor;
let typeaheadOpen: () => boolean;

function renderEditor(props: { repoIds?: string[]; projectId?: string } = {}) {
  ({ editor, typeaheadOpen } = renderLexical(
    <FileTagTypeaheadPlugin {...props} />
  ));
}

const setText = (...paragraphs: string[]) =>
  setEditorText(editor, ...paragraphs);
const documentText = () => editorParagraphs(editor);

beforeEach(() => {
  search.fn.mockReset();
  stubTypeaheadLayout();
});

afterEach(cleanup);

describe('FileTagTypeaheadPlugin', () => {
  it('searches for the text after @ with the given scope and lists results', async () => {
    search.fn.mockResolvedValue([
      tag('review', 'Please review carefully'),
      file('src/main.ts'),
    ]);
    renderEditor({ repoIds: ['r1'] });
    await setText('look at @mai');

    await waitFor(() => expect(menuItems()).toHaveLength(2));
    expect(search.fn).toHaveBeenLastCalledWith('mai', {
      repoIds: ['r1'],
      projectId: undefined,
    });
    expect(menuItems().map((m) => m.textContent)).toEqual([
      '@reviewPlease review carefully',
      'main.tssrc/main.ts',
    ]);
    expect(typeaheadOpen()).toBe(true);
  });

  it('does not open for an @ inside a word', async () => {
    search.fn.mockResolvedValue([file('src/main.ts')]);
    renderEditor();
    await setText('me@mai');
    await act(async () => {});
    expect(search.fn).not.toHaveBeenCalled();
    expect(menuItems()).toHaveLength(0);
  });

  it('selecting a file inserts its name as code and appends its path', async () => {
    search.fn.mockResolvedValue([file('src/lib/main.ts')]);
    renderEditor();
    await setText('see @mai', 'more');

    await waitFor(() => expect(menuItems()).toHaveLength(1));
    await act(async () => {
      fireEvent.click(menuItems()[0]);
    });

    expect(documentText()).toEqual([
      'see `main.ts` ',
      'more',
      '`src/lib/main.ts` ',
    ]);
    expect(typeaheadOpen()).toBe(false);
  });

  it('arrow keys and Enter pick an option from the keyboard', async () => {
    search.fn.mockResolvedValue([file('a/one.ts'), file('b/two.ts')]);
    renderEditor();
    await setText('@o');
    await waitFor(() => expect(menuItems()).toHaveLength(2));

    await act(async () => {
      editor.dispatchCommand(
        KEY_ARROW_DOWN_COMMAND,
        new KeyboardEvent('keydown', { key: 'ArrowDown' })
      );
    });
    expect(menuItems()[1].className).toContain('bg-secondary');
    await act(async () => {
      editor.dispatchCommand(
        KEY_ENTER_COMMAND,
        new KeyboardEvent('keydown', { key: 'Enter' })
      );
    });

    expect(documentText()).toEqual(['`two.ts` ', '`b/two.ts` ']);
  });

  it('does not append a path that is already in the document', async () => {
    search.fn.mockResolvedValue([file('src/lib/main.ts')]);
    renderEditor();
    await setText('and @mai', '`src/lib/main.ts`');
    await waitFor(() => expect(menuItems()).toHaveLength(1));
    await act(async () => {
      fireEvent.click(menuItems()[0]);
    });
    expect(documentText()).toEqual(['and `main.ts` ', '`src/lib/main.ts`']);
  });

  it('selecting a tag inserts its content as plain text', async () => {
    search.fn.mockResolvedValue([tag('review', 'Please review carefully.')]);
    renderEditor();
    await setText('Note: @rev');

    await waitFor(() => expect(menuItems()).toHaveLength(1));
    await act(async () => {
      fireEvent.click(menuItems()[0]);
    });
    expect(documentText()).toEqual(['Note: Please review carefully.']);
  });

  it('shows the empty state when nothing matches', async () => {
    search.fn.mockResolvedValue([]);
    renderEditor();
    await setText('@zzz');
    await waitFor(() =>
      expect(document.body.textContent).toContain('typeahead.noTagsOrFiles')
    );
    expect(menuItems()).toHaveLength(0);
  });

  it('logs a failed search and shows no results', async () => {
    const error = vi.spyOn(console, 'error').mockImplementation(() => {});
    search.fn.mockRejectedValue(new Error('offline'));
    renderEditor();
    await setText('@zzz');
    await waitFor(() => expect(error).toHaveBeenCalled());
    expect(menuItems()).toHaveLength(0);
  });
});
