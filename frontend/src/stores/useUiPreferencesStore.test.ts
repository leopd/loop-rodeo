import { act, renderHook } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';

import {
  PERSIST_KEYS,
  useUiPreferencesStore,
  usePaneSize,
  usePersistedCollapsedPaths,
  usePersistedExpanded,
  useRepoAction,
  useWorkspacePanelState,
} from './useUiPreferencesStore';

// The store is a plain zustand store; its contents are mirrored to the
// backend by `useUiPreferencesScratch` (tested separately). These tests pin
// the rules the actions encode, which is what ends up persisted.

const initialState = useUiPreferencesStore.getState();
const originalInnerWidth = window.innerWidth;

function setInnerWidth(width: number) {
  Object.defineProperty(window, 'innerWidth', {
    configurable: true,
    writable: true,
    value: width,
  });
}

const store = () => useUiPreferencesStore.getState();

beforeEach(() => {
  useUiPreferencesStore.setState(initialState, true);
  setInnerWidth(1280);
});

afterEach(() => {
  setInnerWidth(originalInnerWidth);
});

describe('expanded state', () => {
  it('toggles from the supplied default when the key was never set', () => {
    store().toggleExpanded('a');
    store().toggleExpanded('b', false);
    expect(store().expanded).toEqual({ a: false, b: true });
  });

  it('toggles from the stored value once one exists', () => {
    store().setExpanded('a', false);
    store().toggleExpanded('a');
    expect(store().expanded.a).toBe(true);
  });

  it('setExpandedAll sets every listed key and keeps the others', () => {
    store().setExpanded('keep', true);
    store().setExpandedAll(['x', 'y'], false);
    expect(store().expanded).toEqual({ keep: true, x: false, y: false });
  });

  it('usePersistedExpanded sets explicitly or toggles from its default', () => {
    const key = PERSIST_KEYS.repoCard('r1');
    const { result } = renderHook(() => usePersistedExpanded(key, false));
    expect(result.current[0]).toBe(false);

    act(() => result.current[1]());
    expect(result.current[0]).toBe(true);
    expect(store().expanded[key]).toBe(true);

    act(() => result.current[1](true));
    expect(result.current[0]).toBe(true);

    act(() => result.current[1](false));
    expect(result.current[0]).toBe(false);
  });
});

describe('per-key preferences', () => {
  it('useRepoAction falls back to the default and stores per repo', () => {
    const { result } = renderHook(() => useRepoAction('repo-1'));
    expect(result.current[0]).toBe('pull-request');

    act(() => result.current[1]('merge'));
    expect(result.current[0]).toBe('merge');
    expect(store().repoActions).toEqual({ 'repo-1': 'merge' });
  });

  it('usePaneSize falls back to the default and stores per key', () => {
    const { result } = renderHook(() =>
      usePaneSize(PERSIST_KEYS.rightMainPanel, '40%')
    );
    expect(result.current[0]).toBe('40%');

    act(() => result.current[1](320));
    expect(result.current[0]).toBe(320);
    expect(store().paneSizes).toEqual({ 'right-main-panel': 320 });
  });

  it('usePersistedCollapsedPaths stores a workspace-scoped array', () => {
    const { result } = renderHook(() => usePersistedCollapsedPaths('ws-1'));
    expect(result.current[0].size).toBe(0);

    act(() => result.current[1](new Set(['src', 'src/lib'])));
    expect(store().collapsedPaths).toEqual({
      'file-tree:ws-1': ['src', 'src/lib'],
    });
    expect([...result.current[0]]).toEqual(['src', 'src/lib']);
  });

  it('usePersistedCollapsedPaths ignores writes without a workspace', () => {
    const { result } = renderHook(() => usePersistedCollapsedPaths(undefined));
    act(() => result.current[1](new Set(['src'])));
    expect(store().collapsedPaths).toEqual({});
  });
});

describe('workspace panels', () => {
  it('ignores panel actions with no workspace id', () => {
    const before = store();
    store().toggleLeftMainPanel();
    store().toggleRightMainPanelMode('changes');
    store().setRightMainPanelMode('logs');
    store().setLeftMainPanelVisible(false);
    expect(store().workspacePanelStates).toBe(before.workspacePanelStates);
    expect(store().isLeftSidebarVisible).toBe(true);
  });

  it('will not hide the left main panel while nothing is open on the right', () => {
    store().toggleLeftMainPanel('ws');
    expect(store().getWorkspacePanelState('ws')).toEqual({
      rightMainPanelMode: null,
      isLeftMainPanelVisible: true,
    });

    store().setRightMainPanelMode('changes', 'ws');
    store().toggleLeftMainPanel('ws');
    expect(store().getWorkspacePanelState('ws').isLeftMainPanelVisible).toBe(
      false
    );

    // Hidden can always be shown again.
    store().toggleLeftMainPanel('ws');
    expect(store().getWorkspacePanelState('ws').isLeftMainPanelVisible).toBe(
      true
    );
  });

  it('opening a right panel hides the sidebar on a normal screen; closing restores it', () => {
    store().toggleRightMainPanelMode('changes', 'ws');
    expect(store().getWorkspacePanelState('ws').rightMainPanelMode).toBe(
      'changes'
    );
    expect(store().isLeftSidebarVisible).toBe(false);

    // Same mode again closes it and brings the sidebar back.
    store().toggleRightMainPanelMode('changes', 'ws');
    expect(store().getWorkspacePanelState('ws').rightMainPanelMode).toBeNull();
    expect(store().isLeftSidebarVisible).toBe(true);
  });

  it('switching to a different right panel mode keeps it open', () => {
    store().toggleRightMainPanelMode('changes', 'ws');
    store().toggleRightMainPanelMode('logs', 'ws');
    expect(store().getWorkspacePanelState('ws').rightMainPanelMode).toBe(
      'logs'
    );
  });

  it('keeps the sidebar as it was on a wide screen', () => {
    setInnerWidth(2560);
    store().toggleRightMainPanelMode('preview', 'ws');
    expect(store().isLeftSidebarVisible).toBe(true);

    store().setLeftSidebarVisible(false);
    store().setRightMainPanelMode('logs', 'ws');
    expect(store().isLeftSidebarVisible).toBe(false);
  });

  it('setRightMainPanelMode(null) leaves the sidebar alone', () => {
    store().setLeftSidebarVisible(false);
    store().setRightMainPanelMode(null, 'ws');
    expect(store().isLeftSidebarVisible).toBe(false);

    store().setLeftSidebarVisible(true);
    store().setRightMainPanelMode('changes', 'ws');
    expect(store().isLeftSidebarVisible).toBe(false);
  });

  it('keeps panel state separate per workspace', () => {
    store().setRightMainPanelMode('changes', 'a');
    store().setWorkspacePanelState('b', { isLeftMainPanelVisible: false });

    expect(store().getWorkspacePanelState('a')).toEqual({
      rightMainPanelMode: 'changes',
      isLeftMainPanelVisible: true,
    });
    expect(store().getWorkspacePanelState('b')).toEqual({
      rightMainPanelMode: null,
      isLeftMainPanelVisible: false,
    });
    expect(store().getWorkspacePanelState('c')).toEqual({
      rightMainPanelMode: null,
      isLeftMainPanelVisible: true,
    });
  });

  it('useWorkspacePanelState binds its actions to the workspace', () => {
    const { result } = renderHook(() => useWorkspacePanelState('ws'));
    expect(result.current.rightMainPanelMode).toBeNull();

    act(() => result.current.toggleRightMainPanelMode('logs'));
    expect(result.current.rightMainPanelMode).toBe('logs');
    expect(result.current.isLeftSidebarVisible).toBe(false);

    act(() => result.current.setLeftMainPanelVisible(false));
    expect(result.current.isLeftMainPanelVisible).toBe(false);

    act(() => result.current.setRightMainPanelMode(null));
    expect(result.current.rightMainPanelMode).toBeNull();

    // Another workspace is untouched.
    expect(store().getWorkspacePanelState('other')).toEqual({
      rightMainPanelMode: null,
      isLeftMainPanelVisible: true,
    });
  });

  it('useWorkspacePanelState without a workspace reports defaults', () => {
    store().setRightMainPanelMode('changes', 'ws');
    const { result } = renderHook(() => useWorkspacePanelState(undefined));
    expect(result.current.rightMainPanelMode).toBeNull();
    expect(result.current.isLeftMainPanelVisible).toBe(true);
  });
});

describe('global layout', () => {
  it('toggles layout mode between workspaces and kanban', () => {
    store().toggleLayoutMode();
    expect(store().layoutMode).toBe('kanban');
    store().toggleLayoutMode();
    expect(store().layoutMode).toBe('workspaces');
    store().setLayoutMode('migrate');
    store().toggleLayoutMode();
    expect(store().layoutMode).toBe('workspaces');
  });

  it('toggles sidebars and terminal and bumps the preview refresh key', () => {
    store().toggleLeftSidebar();
    store().toggleRightSidebar();
    store().toggleTerminal();
    expect(store().isLeftSidebarVisible).toBe(false);
    expect(store().isRightSidebarVisible).toBe(false);
    expect(store().isTerminalVisible).toBe(false);

    store().setTerminalVisible(true);
    expect(store().isTerminalVisible).toBe(true);

    store().triggerPreviewRefresh();
    store().triggerPreviewRefresh();
    expect(store().previewRefreshKey).toBe(2);
  });
});

describe('kanban filters', () => {
  it('updates each filter independently and clears back to defaults', () => {
    const defaults = store().kanbanFilters;
    store().setKanbanSearchQuery('bug');
    store().setKanbanPriorities(['high']);
    store().setKanbanAssignees(['unassigned']);
    store().setKanbanTags(['t1']);
    store().setKanbanSort('priority', 'desc');

    expect(store().kanbanFilters).toEqual({
      searchQuery: 'bug',
      priorities: ['high'],
      assigneeIds: ['unassigned'],
      tagIds: ['t1'],
      sortField: 'priority',
      sortDirection: 'desc',
    });

    store().clearKanbanFilters();
    expect(store().kanbanFilters).toEqual(defaults);
  });

  it('stores view mode, status filter and sub-issue visibility', () => {
    store().setKanbanViewMode('list');
    store().setListViewStatusFilter('todo');
    store().setShowSubIssues('p1', true);
    store().setShowSubIssues('p2', false);
    expect(store().kanbanViewMode).toBe('list');
    expect(store().listViewStatusFilter).toBe('todo');
    expect(store().showSubIssuesByProject).toEqual({ p1: true, p2: false });
  });
});
