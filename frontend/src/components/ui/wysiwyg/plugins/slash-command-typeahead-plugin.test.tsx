import { act, cleanup, fireEvent, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { LexicalEditor } from 'lexical';
import { BaseCodingAgent, type SlashCommandDescription } from 'shared/types';
import {
  editorParagraphs,
  renderLexical,
  setEditorText,
  stubTypeaheadLayout,
  typeaheadMenuItems as menuItems,
} from '@/test/LexicalHarness';
import { TaskAttemptContext } from '@/components/ui/wysiwyg/context/task-attempt-context';

import { SlashCommandTypeaheadPlugin } from './slash-command-typeahead-plugin';

// The real Lexical editor and typeahead plugin; only the command stream
// (a websocket behind `useSlashCommands`) is stubbed.

const slash = vi.hoisted(() => ({
  state: {
    commands: [] as SlashCommandDescription[],
    discovering: false,
    isInitialized: true,
  },
  calls: [] as unknown[][],
}));

vi.mock('@/hooks/useSlashCommands', () => ({
  useSlashCommands: (...args: unknown[]) => {
    slash.calls.push(args);
    return { ...slash.state, error: null, isConnected: true };
  },
}));

const COMMANDS: SlashCommandDescription[] = [
  { name: 'review', description: 'Review the diff' },
  { name: 'compact', description: null },
  { name: 'pr-review' },
];

let editor: LexicalEditor;
let rerenderPlugins: (plugins: React.ReactNode) => void;
let typeaheadOpen: () => boolean;

function plugin(agent: BaseCodingAgent | null = BaseCodingAgent.CLAUDE_CODE) {
  return (
    <TaskAttemptContext.Provider value="attempt-1">
      <SlashCommandTypeaheadPlugin agent={agent} repoId="repo-1" />
    </TaskAttemptContext.Provider>
  );
}

function renderEditor(agent?: BaseCodingAgent | null) {
  ({ editor, typeaheadOpen, rerenderPlugins } = renderLexical(plugin(agent)));
}

const setText = (...p: string[]) => setEditorText(editor, ...p);
const rows = () => menuItems().map((m) => m.textContent);
const menuText = () => document.body.textContent ?? '';

beforeEach(() => {
  stubTypeaheadLayout();
  slash.state = { commands: COMMANDS, discovering: false, isInitialized: true };
  slash.calls = [];
});

afterEach(cleanup);

describe('SlashCommandTypeaheadPlugin', () => {
  it('asks for the agent commands scoped to the attempt and repo', () => {
    renderEditor();
    expect(slash.calls[0]).toEqual([
      BaseCodingAgent.CLAUDE_CODE,
      { workspaceId: 'attempt-1', repoId: 'repo-1' },
    ]);
  });

  it('lists every command for a bare slash, filtered as you type', async () => {
    renderEditor();
    await setText('/');
    await waitFor(() => expect(rows()).toHaveLength(3));
    expect(rows()).toEqual([
      '/reviewReview the diff',
      '/compact',
      '/pr-review',
    ]);
    expect(typeaheadOpen()).toBe(true);

    await setText('/rev');
    await waitFor(() =>
      expect(rows()).toEqual(['/reviewReview the diff', '/pr-review'])
    );
  });

  it('only triggers at the start of the message', async () => {
    renderEditor();
    await setText('please /rev');
    await act(async () => {});
    expect(rows()).toEqual([]);
  });

  it('inserts the command and a space when one is picked', async () => {
    renderEditor();
    await setText('/comp');
    await waitFor(() => expect(rows()).toHaveLength(1));
    await act(async () => {
      fireEvent.click(menuItems()[0]);
    });
    expect(editorParagraphs(editor)).toEqual(['/compact ']);
    expect(typeaheadOpen()).toBe(false);
  });

  it('shows nothing without an agent', async () => {
    renderEditor(null);
    await setText('/');
    await act(async () => {});
    expect(rows()).toEqual([]);
    expect(menuText()).not.toContain('typeahead.commands');
  });

  it('hides the menu when a typed query matches nothing', async () => {
    renderEditor();
    await setText('/zzz');
    await act(async () => {});
    expect(menuText()).not.toContain('typeahead.commands');
  });

  it('says so when the agent has no commands', async () => {
    slash.state.commands = [];
    renderEditor();
    await setText('/');
    await waitFor(() => expect(menuText()).toContain('typeahead.noCommands'));
  });

  it('shows a loading row until the stream is ready, then the commands', async () => {
    slash.state = { commands: [], discovering: false, isInitialized: false };
    renderEditor();
    await setText('/rev');
    await waitFor(() => expect(menuText()).toContain('Loading commands…'));

    slash.state = {
      commands: COMMANDS,
      discovering: true,
      isInitialized: true,
    };
    rerenderPlugins(plugin());
    await waitFor(() => expect(menuText()).toContain('Discovering commands…'));
    expect(rows()).toEqual(['/reviewReview the diff', '/pr-review']);
  });
});
