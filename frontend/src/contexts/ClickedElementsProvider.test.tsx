import { afterEach, describe, expect, it } from 'vitest';
import { act, cleanup, renderHook } from '@testing-library/react';
import type { ReactNode } from 'react';
import type { Workspace } from 'shared/types';
import type { OpenInEditorPayload } from '@/utils/previewBridge';
import {
  ClickedElementsProvider,
  useClickedElements,
} from './ClickedElementsProvider';

afterEach(cleanup);

function click(name: string, tag = 'div'): OpenInEditorPayload {
  const path = `/work/app/src/${name}.tsx`;
  return {
    selected: {
      name,
      props: { big: 'x'.repeat(500) },
      pathToSource: path,
      source: { fileName: path, lineNumber: 1, columnNumber: 1 },
      editor: 'vscode',
      url: 'http://localhost:3000',
    },
    components: [
      {
        name: 'App',
        props: {},
        pathToSource: '/work/app/src/App.tsx',
        source: {
          fileName: '/work/app/src/App.tsx',
          lineNumber: 9,
          columnNumber: 2,
        },
      },
    ],
    trigger: 'alt-click',
    clickedElement: { tag },
  };
}

const attempt = (id: string) =>
  ({ id, container_ref: '/work/app' }) as unknown as Workspace;

// renderHook's wrapper doesn't receive initialProps, so the attempt is
// read from here and changed before a rerender.
let currentAttempt: Workspace | null = null;

function setup(initial: Workspace | null = attempt('a1')) {
  currentAttempt = initial;
  const hook = renderHook(() => useClickedElements(), {
    wrapper: ({ children }: { children: ReactNode }) => (
      <ClickedElementsProvider attempt={currentAttempt}>
        {children}
      </ClickedElementsProvider>
    ),
  });
  return {
    ...hook,
    switchAttempt(next: Workspace | null) {
      currentAttempt = next;
      hook.rerender();
    },
  };
}

describe('ClickedElementsProvider', () => {
  it('throws when used outside the provider', () => {
    expect(() => renderHook(() => useClickedElements())).toThrow(
      /within a ClickedElementsProvider/
    );
  });

  it('stores clicks with their props pruned', () => {
    const { result } = setup();
    act(() => result.current.addElement(click('Button')));

    expect(result.current.elements).toHaveLength(1);
    const [e] = result.current.elements;
    expect(e.dedupeKey).toBe('Button|src/Button.tsx:1:1|div');
    expect((e.payload.selected.props.big as string).length).toBe(201);
  });

  it('skips a click identical to the previous one, but not an older one', () => {
    const { result } = setup();
    act(() => {
      result.current.addElement(click('Button'));
      result.current.addElement(click('Button'));
    });
    expect(result.current.elements).toHaveLength(1);

    act(() => {
      result.current.addElement(click('Button', 'span'));
      result.current.addElement(click('Button'));
    });
    expect(result.current.elements).toHaveLength(3);
  });

  it('keeps only the 20 most recent clicks', () => {
    const { result } = setup();
    act(() => {
      for (let i = 0; i < 25; i++) result.current.addElement(click(`C${i}`));
    });
    const names = result.current.elements.map((e) => e.payload.selected.name);
    expect(names).toHaveLength(20);
    expect(names[0]).toBe('C5');
    expect(names[19]).toBe('C24');
  });

  it('removes and clears entries', () => {
    const { result } = setup();
    act(() => {
      result.current.addElement(click('A'));
      result.current.addElement(click('B'));
    });
    const [a] = result.current.elements;
    act(() => result.current.removeElement(a.id));
    expect(result.current.elements.map((e) => e.payload.selected.name)).toEqual(
      ['B']
    );

    act(() => result.current.clearElements());
    expect(result.current.elements).toEqual([]);
  });

  it('generates Markdown relative to the attempt worktree', () => {
    const { result } = setup();
    expect(result.current.generateMarkdown()).toBe('');

    act(() => {
      result.current.addElement(click('A'));
      result.current.addElement(click('B'));
    });
    const md = result.current.generateMarkdown();
    expect(md.startsWith('## Clicked Elements (2)\n\n')).toBe(true);
    expect(md).toContain('- Selected start: A (`src/A.tsx:1:1`)');
    expect(md).toContain('- Selected start: B (`src/B.tsx:1:1`)');
  });

  it('selectComponent moves the start of one entry up the hierarchy', () => {
    const { result } = setup();
    act(() => {
      result.current.addElement(click('A'));
      result.current.addElement(click('B'));
    });
    const [a] = result.current.elements;
    act(() => result.current.selectComponent(a.id, 1));

    expect(result.current.elements.map((e) => e.selectedDepth)).toEqual([
      1,
      undefined,
    ]);
    const md = result.current.generateMarkdown();
    expect(md).toContain('- Selected start: App (`src/App.tsx:9:2`)');
    expect(md).toContain('- Selected start: B (');
  });

  it('starts empty again when the attempt changes', () => {
    const { result, switchAttempt } = setup();
    act(() => result.current.addElement(click('A')));

    switchAttempt(attempt('a1'));
    expect(result.current.elements).toHaveLength(1);

    switchAttempt(attempt('a2'));
    expect(result.current.elements).toEqual([]);
  });
});
