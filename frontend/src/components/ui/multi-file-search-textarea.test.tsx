import { act, cleanup, fireEvent, render } from '@testing-library/react';
import { useState } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { SearchResult } from 'shared/types';

import { MultiFileSearchTextarea } from './multi-file-search-textarea';

const api = vi.hoisted(() => ({
  repoSearch: vi.fn(),
  projectSearch: vi.fn(),
}));

vi.mock('@/lib/api', () => ({
  repoApi: { searchFiles: api.repoSearch },
  projectsApi: { searchFiles: api.projectSearch },
}));

function result(path: string): SearchResult {
  return { path, is_file: true, match_type: 'FileName', score: BigInt(1) };
}

const RESULTS = [result('src/main.ts'), result('src/lib/util.ts')];

beforeEach(() => {
  vi.useFakeTimers();
  // jsdom has no layout, so no scrollIntoView.
  Element.prototype.scrollIntoView = vi.fn();
  api.repoSearch.mockReset().mockResolvedValue(RESULTS);
  api.projectSearch.mockReset().mockResolvedValue(RESULTS);
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

type Props = Partial<React.ComponentProps<typeof MultiFileSearchTextarea>>;

function Harness({
  initial = '',
  onValue,
  ...props
}: Props & { initial?: string; onValue: (v: string) => void }) {
  const [value, setValue] = useState(initial);
  return (
    <MultiFileSearchTextarea
      value={value}
      onChange={(v) => {
        setValue(v);
        onValue(v);
      }}
      {...props}
    />
  );
}

function setup(props: Props & { initial?: string } = {}) {
  const onValue = vi.fn();
  const utils = render(
    <Harness repoId="repo-1" onValue={onValue} {...props} />
  );
  const textarea = utils.container.querySelector(
    'textarea'
  ) as HTMLTextAreaElement;
  return { ...utils, textarea, onValue };
}

function type(textarea: HTMLTextAreaElement, value: string) {
  fireEvent.change(textarea, { target: { value } });
}

/** Let the 350ms debounce fire and the mocked request resolve. */
async function flush() {
  await act(async () => {
    await vi.advanceTimersByTimeAsync(350);
  });
}

function options() {
  return Array.from(
    document.body.querySelectorAll<HTMLDivElement>('.cursor-pointer')
  );
}

function selectedOption() {
  return options().findIndex((o) => o.className.includes('bg-blue-50'));
}

function key(textarea: HTMLTextAreaElement, k: string) {
  fireEvent.keyDown(textarea, { key: k });
}

describe('MultiFileSearchTextarea', () => {
  it('searches the repo for the entry under the cursor after a debounce', async () => {
    const { textarea } = setup({ initial: 'a.ts, ' });
    type(textarea, 'a.ts, sr');
    expect(api.repoSearch).not.toHaveBeenCalled();

    await flush();
    expect(api.repoSearch).toHaveBeenCalledTimes(1);
    expect(api.repoSearch).toHaveBeenCalledWith(
      'repo-1',
      'sr',
      'settings',
      expect.objectContaining({ signal: expect.any(AbortSignal) })
    );
    expect(options().map((o) => o.textContent)).toEqual([
      'main.tssrc/main.ts',
      'util.tssrc/lib/util.ts',
    ]);
  });

  it('searches the project when given a project id', async () => {
    const { textarea } = setup({ repoId: undefined, projectId: 'proj-1' });
    type(textarea, 'sr');
    await flush();
    expect(api.projectSearch).toHaveBeenCalledWith(
      'proj-1',
      'sr',
      'settings',
      expect.anything()
    );
    expect(api.repoSearch).not.toHaveBeenCalled();
  });

  it('does not search for entries shorter than two characters', async () => {
    const { textarea } = setup();
    type(textarea, 's');
    type(textarea, 'src, x');
    await flush();
    expect(api.repoSearch).not.toHaveBeenCalled();
    expect(options()).toHaveLength(0);
  });

  it('only sends the last query typed within the debounce window', async () => {
    const { textarea } = setup();
    type(textarea, 'sr');
    await act(async () => {
      await vi.advanceTimersByTimeAsync(200);
    });
    type(textarea, 'src');
    await flush();
    expect(api.repoSearch).toHaveBeenCalledTimes(1);
    expect(api.repoSearch.mock.calls[0][1]).toBe('src');
  });

  it('answers a repeated query from its cache', async () => {
    const { textarea } = setup();
    type(textarea, 'src');
    await flush();
    type(textarea, 'srcx');
    await flush();
    type(textarea, 'src');
    expect(options()).toHaveLength(2); // shown without waiting
    await flush();
    expect(api.repoSearch.mock.calls.map((c) => c[1])).toEqual(['src', 'srcx']);
  });

  it('drops a response that arrives after a newer query', async () => {
    let resolveFirst!: (r: SearchResult[]) => void;
    api.repoSearch.mockImplementationOnce(
      () => new Promise((resolve) => (resolveFirst = resolve))
    );
    const { textarea } = setup();
    type(textarea, 'sr');
    await flush(); // first request in flight
    api.repoSearch.mockResolvedValueOnce([result('src/new.ts')]);
    type(textarea, 'src');
    await flush();
    await act(async () => resolveFirst([result('src/stale.ts')]));
    expect(options().map((o) => o.textContent)).toEqual(['new.tssrc/new.ts']);
  });

  it('shows nothing when the search finds nothing or fails', async () => {
    const error = vi.spyOn(console, 'error').mockImplementation(() => {});
    api.repoSearch.mockResolvedValueOnce([]);
    const { textarea } = setup();
    type(textarea, 'zz');
    await flush();
    expect(options()).toHaveLength(0);

    api.repoSearch.mockRejectedValueOnce(new Error('boom'));
    type(textarea, 'zzz');
    await flush();
    expect(options()).toHaveLength(0);
    expect(error).toHaveBeenCalled();
  });

  it('arrow keys move the selection and wrap; Enter inserts it', async () => {
    const { textarea, onValue } = setup({ initial: 'a.ts, ' });
    type(textarea, 'a.ts, sr');
    await flush();

    expect(selectedOption()).toBe(-1);
    key(textarea, 'ArrowUp');
    expect(selectedOption()).toBe(1);
    key(textarea, 'ArrowDown');
    expect(selectedOption()).toBe(0);
    key(textarea, 'ArrowDown');
    expect(selectedOption()).toBe(1);
    key(textarea, 'ArrowDown');
    expect(selectedOption()).toBe(0);

    key(textarea, 'Enter');
    expect(onValue).toHaveBeenLastCalledWith('a.ts, src/main.ts, ');
    expect(textarea.value).toBe('a.ts, src/main.ts, ');
    expect(options()).toHaveLength(0);

    act(() => {
      vi.runAllTimers();
    });
    expect(document.activeElement).toBe(textarea);
    expect(textarea.selectionStart).toBe('a.ts, src/main.ts, '.length);
  });

  it('Tab inserts the selection too; clicking an option inserts it', async () => {
    const { textarea, onValue } = setup();
    type(textarea, 'sr');
    await flush();
    key(textarea, 'ArrowUp');
    key(textarea, 'Tab');
    expect(onValue).toHaveBeenLastCalledWith('src/lib/util.ts, ');

    type(textarea, 'src/lib/util.ts, sr');
    await flush();
    fireEvent.click(options()[0]);
    expect(onValue).toHaveBeenLastCalledWith('src/lib/util.ts, src/main.ts, ');
  });

  it('passes keys through when nothing is selected or the list is closed', async () => {
    const onKeyDown = vi.fn();
    const { textarea, onValue } = setup({ onKeyDown });
    type(textarea, 'sr');
    await flush();
    onValue.mockClear();

    key(textarea, 'Enter'); // open but nothing selected
    expect(onKeyDown).toHaveBeenCalledTimes(1);
    expect(onValue).not.toHaveBeenCalled();

    key(textarea, 'Escape'); // closes, swallowed
    expect(options()).toHaveLength(0);
    expect(onKeyDown).toHaveBeenCalledTimes(1);

    key(textarea, 'ArrowDown'); // closed: passed through
    expect(onKeyDown).toHaveBeenCalledTimes(2);
  });

  it('clears its results when the repo changes', async () => {
    const onValue = vi.fn();
    const { container, rerender } = render(
      <Harness repoId="repo-1" onValue={onValue} />
    );
    const textarea = container.querySelector('textarea')!;
    type(textarea, 'sr');
    await flush();
    expect(options()).toHaveLength(2);

    rerender(<Harness repoId="repo-2" onValue={onValue} />);
    expect(options()).toHaveLength(0);

    // The cache was per repo: the same query is fetched again.
    type(textarea, 's');
    type(textarea, 'sr');
    await flush();
    expect(api.repoSearch.mock.calls.map((c) => c[0])).toEqual([
      'repo-1',
      'repo-2',
    ]);
  });
});
