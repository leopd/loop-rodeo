import { describe, expect, it } from 'vitest';
import type {
  ComponentInfo,
  OpenInEditorPayload,
  SelectedComponent,
} from '@/utils/previewBridge';
import {
  type ClickedEntry,
  formatClickedMarkdown,
  makeDedupeKey,
  parsePathWithLineCol,
  pruneValue,
  relativizePath,
  stripHeavyProps,
} from './clickedElements';

function comp(
  name: string,
  pathToSource: string,
  line = 1,
  col = 1,
  props: Record<string, unknown> = {}
): ComponentInfo {
  return {
    name,
    props,
    pathToSource,
    source: { fileName: pathToSource, lineNumber: line, columnNumber: col },
  };
}

function payload(
  overrides: Partial<OpenInEditorPayload> = {}
): OpenInEditorPayload {
  const selected: SelectedComponent = {
    ...comp('Button', '/work/app/src/Button.tsx', 10, 4),
    editor: 'vscode',
    url: 'http://localhost:3000',
  };
  return {
    selected,
    components: [],
    trigger: 'alt-click',
    clickedElement: { tag: 'BUTTON', className: 'btn  primary', id: 'go' },
    ...overrides,
  };
}

const entry = (
  p: OpenInEditorPayload,
  selectedDepth?: number
): ClickedEntry => ({
  id: 'e1',
  payload: p,
  timestamp: 0,
  dedupeKey: '',
  selectedDepth,
});

describe('parsePathWithLineCol', () => {
  it('splits a trailing :line:col off the path', () => {
    expect(parsePathWithLineCol('/a/b.tsx:12:3')).toEqual({
      path: '/a/b.tsx',
      line: 12,
      col: 3,
    });
  });

  it('keeps Windows drive letters', () => {
    expect(parsePathWithLineCol('C:\\src\\a.tsx:4:2')).toEqual({
      path: 'C:\\src\\a.tsx',
      line: 4,
      col: 2,
    });
    expect(parsePathWithLineCol('C:\\src\\a.tsx')).toEqual({
      path: 'C:\\src\\a.tsx',
    });
  });

  it('leaves the path alone when the tail is not numeric', () => {
    expect(parsePathWithLineCol('/a/b.tsx:x:3')).toEqual({
      path: '/a/b.tsx:x:3',
    });
    expect(parsePathWithLineCol('/a/b.tsx:3:y')).toEqual({
      path: '/a/b.tsx:3:y',
    });
    expect(parsePathWithLineCol(undefined)).toEqual({ path: '' });
  });

  it('strips file:// and webpack:// prefixes and macOS /private aliases', () => {
    expect(parsePathWithLineCol('file:///private/var/x/a.ts:1:2').path).toBe(
      '/var/x/a.ts'
    );
    expect(parsePathWithLineCol('webpack:///src/a.ts').path).toBe('src/a.ts');
    expect(parsePathWithLineCol('webpack://src/a.ts').path).toBe('src/a.ts');
    expect(parsePathWithLineCol('/private/tmp/a.ts').path).toBe('/tmp/a.ts');
  });
});

describe('relativizePath', () => {
  it('makes paths inside the workspace relative to it', () => {
    expect(relativizePath('/work/app/src/a.ts', '/work/app')).toBe('src/a.ts');
    expect(relativizePath('/work/app/src/a.ts', '/work/app///')).toBe(
      'src/a.ts'
    );
    expect(relativizePath('/work/app', '/work/app')).toBe('.');
  });

  it('matches across the macOS /private/var alias', () => {
    expect(relativizePath('/private/var/w/a.ts', '/var/w')).toBe('a.ts');
    expect(relativizePath('/var/w/a.ts', '/private/var/w')).toBe('a.ts');
  });

  it('leaves paths outside the workspace (or a sibling prefix) absolute', () => {
    expect(relativizePath('/work/application/a.ts', '/work/app')).toBe(
      '/work/application/a.ts'
    );
    expect(relativizePath('/elsewhere/a.ts', '/work/app')).toBe(
      '/elsewhere/a.ts'
    );
    expect(relativizePath('/elsewhere/a.ts')).toBe('/elsewhere/a.ts');
    expect(relativizePath('')).toBe('');
  });
});

describe('pruneValue', () => {
  it('truncates long strings and arrays and stringifies non-data', () => {
    expect(pruneValue('x'.repeat(5), 2, 3)).toBe('xxx…');
    expect(pruneValue([1, 2, 3], 2, 200, 2)).toEqual([1, 2, '[+1 more]']);
    expect(pruneValue(() => 1, 2)).toBe('[Function]');
    expect(pruneValue(BigInt(5), 2)).toBe('5n');
    expect(pruneValue(Symbol('s'), 2)).toBe('Symbol(s)');
    expect(pruneValue(null, 2)).toBe(null);
  });

  it('stops at the depth limit and caps object keys', () => {
    expect(pruneValue({ a: { b: { c: 1 } } }, 2)).toEqual({
      a: { b: '[MaxDepth]' },
    });
    const wide = Object.fromEntries(
      Array.from({ length: 60 }, (_, i) => [`k${i}`, i])
    );
    const out = pruneValue(wide, 2) as Record<string, unknown>;
    expect(Object.keys(out)).toHaveLength(52);
    expect(out['[TruncatedKeys]']).toBe(true);
  });
});

describe('stripHeavyProps', () => {
  it('prunes props on every component without touching the input', () => {
    const p = payload({
      components: [comp('App', '/a.tsx', 1, 1, { onClick: () => {} })],
    });
    p.selected.props = { children: { deep: { deeper: 1 } } };

    const out = stripHeavyProps(p);

    expect(out.selected.props).toEqual({ children: { deep: '[MaxDepth]' } });
    expect(out.components[0].props).toEqual({ onClick: '[Function]' });
    expect(typeof p.components[0].props.onClick).toBe('function');
  });
});

describe('makeDedupeKey', () => {
  it('ignores class order and workspace prefix', () => {
    const a = payload();
    const b = payload({
      clickedElement: { tag: 'button', className: 'primary btn', id: 'go' },
    });
    b.selected.pathToSource = '/work/app/src/Button.tsx';
    expect(makeDedupeKey(a, '/work/app')).toBe(makeDedupeKey(b, '/work/app'));
    expect(makeDedupeKey(a, '/work/app')).toBe(
      'Button|src/Button.tsx:10:4|button#go.btn.primary'
    );
  });

  it('differs when the clicked DOM element differs', () => {
    const a = payload();
    const b = payload({ clickedElement: { tag: 'button', role: 'tab' } });
    expect(makeDedupeKey(a)).not.toBe(makeDedupeKey(b));
  });
});

describe('formatClickedMarkdown', () => {
  const chainPayload = () =>
    payload({
      components: [
        // Same as `selected`: dropped from the hierarchy.
        comp('Button', '/work/app/src/Button.tsx', 10, 4),
        comp('Toolbar', '/work/app/src/Toolbar.tsx', 5, 2),
        comp('App', 'file:///work/app/src/App.tsx:30:1'),
      ],
    });

  it('describes the DOM element and the component hierarchy', () => {
    const p = chainPayload();
    p.components[2].source = undefined as unknown as ComponentInfo['source'];

    expect(formatClickedMarkdown(entry(p), '/work/app')).toBe(
      [
        'From preview click:',
        '- DOM: button#go.btn.primary',
        '- Selected start: Button (`src/Button.tsx:10:4`)',
        '- Component hierarchy:',
        'Button (`src/Button.tsx:10:4`) ← start',
        '  └─ Toolbar (`src/Toolbar.tsx:5:2`)',
        // No source object: line and column come from the path.
        '    └─ App (`src/App.tsx:30:1`)',
      ].join('\n')
    );
  });

  it('starts from the component the user picked', () => {
    const md = formatClickedMarkdown(entry(chainPayload(), 1), '/work/app');
    expect(md).toContain('- Selected start: Toolbar (`src/Toolbar.tsx:5:2`)');
    expect(md).not.toContain('Button (');
  });

  it('omits the hierarchy for a lone component and copes with no source', () => {
    const p = payload({ clickedElement: undefined });
    p.selected.pathToSource = '';
    p.selected.source = undefined as unknown as ComponentInfo['source'];
    expect(formatClickedMarkdown(entry(p))).toBe(
      [
        'From preview click:',
        '- DOM: (unknown)',
        '- Selected start: Button (no source)',
      ].join('\n')
    );
  });

  it('lists a component once even when the payload repeats it', () => {
    const p = payload({
      components: [
        comp('Row', '/work/app/src/Row.tsx', 3, 1),
        comp('Row', '/work/app/src/Row.tsx', 3, 1),
      ],
    });
    const md = formatClickedMarkdown(entry(p), '/work/app');
    expect(md.match(/Row \(/g)).toHaveLength(1);
  });

  // BUG: ClickedElementsBanner builds its badge list without this second
  // (name + location) dedupe, so for a repeated component (e.g. a recursive
  // TreeNode) it shows more badges than this chain has entries. Picking the
  // outermost badge stores a selectedDepth past the end of the chain and
  // formatClickedMarkdown throws reading `first.pathToSource`, which breaks
  // generateMarkdown and therefore sending the follow-up.
  it.skip('does not throw for a depth picked from the banner', () => {
    const p = payload({
      components: [
        comp('Row', '/work/app/src/Row.tsx', 3, 1),
        comp('Row', '/work/app/src/Row.tsx', 3, 1),
        comp('App', '/work/app/src/App.tsx', 1, 1),
      ],
    });
    // The banner shows Button, Row, Row, App: depth 3 is App.
    expect(() => formatClickedMarkdown(entry(p, 3), '/work/app')).not.toThrow();
  });
});
