import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { FileChange } from 'shared/types';

import FileChangeRenderer from './FileChangeRenderer';

// Drives the real FileChangeRenderer -> EditDiffRenderer / FileContentView
// stack, including @git-diff-view's parser, so the +/- counts and the fallback
// for unparseable diffs are what the user would actually see. Only DiffView
// itself is stubbed: it measures text on a <canvas>, which jsdom lacks.

const diffView = vi.hoisted(() => vi.fn());

vi.mock('@git-diff-view/react', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@git-diff-view/react')>()),
  DiffView: (props: Record<string, unknown>) => {
    diffView(props);
    return <div data-testid="diff-view" />;
  },
}));

vi.mock('@/components/ConfigProvider', () => ({
  useUserSystem: () => ({ config: { theme: 'DARK' } }),
}));

afterEach(() => {
  cleanup();
  diffView.mockClear();
});

let keySeq = 0;
const freshKey = () => `fcr-${++keySeq}`;

const renderChange = (
  change: FileChange,
  props: Partial<Parameters<typeof FileChangeRenderer>[0]> = {}
) =>
  render(
    <FileChangeRenderer
      path="src/app.ts"
      change={change}
      expansionKey={freshKey()}
      {...props}
    />
  );

const diff = [
  '--- a/src/app.ts',
  '+++ b/src/app.ts',
  '@@ -1,3 +1,3 @@',
  ' const a = 1;',
  '-const b = 2;',
  '+const b = 3;',
  '+const c = 4;',
  '',
].join('\n');

const edit = (unified_diff: string, has_line_numbers = true): FileChange => ({
  action: 'edit',
  unified_diff,
  has_line_numbers,
});

const title = () => screen.getByText(/src\/app\.ts/);

describe('edit changes', () => {
  it('shows +/- counts from the diff while collapsed', () => {
    const { container } = renderChange(edit(diff));
    expect(title().textContent).toBe('src/app.ts +2 -1');
    expect(container.querySelector('.border')).toBeNull();
  });

  it('expands to the rendered diff on click and collapses again', () => {
    const { container } = renderChange(edit(diff));
    fireEvent.click(title());
    const body = container.querySelector('.mt-2.border')!;
    expect(body).not.toBeNull();
    expect(body.className).not.toContain('edit-diff-hide-nums');
    expect(screen.getByTestId('diff-view')).toBeTruthy();
    expect(diffView).toHaveBeenLastCalledWith(
      expect.objectContaining({
        diffViewTheme: 'dark',
        data: {
          hunks: [diff],
          oldFile: { fileName: 'src/app.ts', fileLang: 'typescript' },
          newFile: { fileName: 'src/app.ts', fileLang: 'typescript' },
        },
      })
    );

    fireEvent.click(title());
    expect(container.querySelector('.mt-2.border')).toBeNull();
  });

  it('hides line numbers when the backend says they are unreliable', () => {
    const { container } = renderChange(edit(diff, false), {
      defaultExpanded: true,
    });
    expect(container.querySelector('.edit-diff-hide-nums')).not.toBeNull();
  });

  it('falls back to the raw text when the diff has no hunks', () => {
    const raw = 'not a diff at all';
    const { container } = renderChange(edit(raw), { forceExpanded: true });
    expect(title().textContent).toBe('src/app.ts +0 -0');
    expect(container.querySelector('pre')!.textContent).toBe(raw);
    expect(screen.queryByTestId('diff-view')).toBeNull();
  });

  it('stays open when force-expanded even after a click', () => {
    const { container } = renderChange(edit(diff), { forceExpanded: true });
    fireEvent.click(title());
    expect(container.querySelector('.mt-2.border')).not.toBeNull();
  });
});

describe('write, delete and rename', () => {
  it('shows a written file collapsed, and its content when clicked', () => {
    const { container } = renderChange({
      action: 'write',
      content: 'export const x = 42;',
    });
    expect(
      container.querySelector('svg.lucide-file-plus2, svg.lucide-file-plus-2')
    ).not.toBeNull();
    expect(screen.queryByTestId('diff-view')).toBeNull();
    fireEvent.click(title());
    // FileContentView renders the content as the "new" side of a diff file.
    const { diffFile, diffViewTheme } = diffView.mock.lastCall![0] as {
      diffFile: { _newFileContent: string; _newFileLang: string };
      diffViewTheme: string;
    };
    expect(diffFile._newFileContent).toBe('export const x = 42;');
    expect(diffFile._newFileLang).toBe('typescript');
    expect(diffViewTheme).toBe('dark');
  });

  it('shows a deleted file without making it expandable', () => {
    const { container } = renderChange({ action: 'delete' });
    expect(
      container.querySelector('svg.lucide-trash2, svg.lucide-trash-2')
    ).not.toBeNull();
    const before = container.innerHTML;
    fireEvent.click(title());
    expect(container.innerHTML).toBe(before);
  });

  it('describes a rename with both paths', () => {
    const { container } = renderChange({
      action: 'rename',
      new_path: 'src/main.ts',
    });
    expect(container.textContent).toBe('Rename src/app.ts to src/main.ts');
  });

  it('renders nothing for an unknown change type', () => {
    const { container } = renderChange({
      action: 'mystery',
    } as unknown as FileChange);
    expect(container.innerHTML).toBe('');
  });
});

describe('denied and timed-out changes', () => {
  it.each([
    ['denied', 'lucide-file-x'],
    ['timed_out', 'lucide-file-clock'],
  ] as const)(
    'shows only the path with a %s icon, never the diff',
    (statusAppearance, icon) => {
      const { container } = renderChange(edit(diff), {
        statusAppearance,
        forceExpanded: true,
      });
      expect(container.querySelector(`svg.${icon}`)).not.toBeNull();
      expect(container.textContent).toBe('src/app.ts');
    }
  );
});
