import { afterEach, describe, expect, it } from 'vitest';
import { act, cleanup, fireEvent, render } from '@testing-library/react';
import type { Workspace } from 'shared/types';
import type { ComponentInfo, OpenInEditorPayload } from '@/utils/previewBridge';
import {
  ClickedElementsProvider,
  useClickedElements,
} from '@/contexts/ClickedElementsProvider';
import { ClickedElementsBanner } from './ClickedElementsBanner';

afterEach(cleanup);

function comp(name: string, line: number): ComponentInfo {
  const path = `/work/app/src/${name}.tsx`;
  return {
    name,
    props: {},
    pathToSource: path,
    source: { fileName: path, lineNumber: line, columnNumber: 1 },
  };
}

// A recursive TreeNode: the payload lists the same component twice.
const treeClick: OpenInEditorPayload = {
  selected: { ...comp('Leaf', 1), editor: 'vscode', url: 'http://x' },
  components: [comp('TreeNode', 3), comp('TreeNode', 3), comp('App', 9)],
  trigger: 'alt-click',
  clickedElement: { tag: 'span' },
};

const attempt = { id: 'a1', container_ref: '/work/app' } as Workspace;

let ctx: ReturnType<typeof useClickedElements>;
function Probe() {
  ctx = useClickedElements();
  return null;
}

function setup() {
  const view = render(
    <ClickedElementsProvider attempt={attempt}>
      <Probe />
      <ClickedElementsBanner />
    </ClickedElementsProvider>
  );
  act(() => ctx.addElement(treeClick));
  return view;
}

const badges = (container: HTMLElement) =>
  Array.from(container.querySelectorAll('button[aria-pressed]'));

describe('ClickedElementsBanner', () => {
  it('lists a repeated component once, matching the Markdown', () => {
    const { container } = setup();
    expect(badges(container).map((b) => b.textContent)).toEqual([
      '<Leaf/>',
      '<TreeNode/>',
      '<App/>',
    ]);
  });

  it('picking the outermost badge starts the Markdown there', () => {
    const { container } = setup();
    const app = badges(container).at(-1)!;
    fireEvent.click(app);

    expect(app.getAttribute('aria-pressed')).toBe('true');
    expect(ctx.generateMarkdown()).toContain(
      '- Selected start: App (`src/App.tsx:9:1`)'
    );
  });

  it('deletes an entry', () => {
    const { container, getByLabelText } = setup();
    fireEvent.click(getByLabelText('Delete entry'));
    expect(ctx.elements).toEqual([]);
    expect(container.innerHTML).toBe('');
  });
});
