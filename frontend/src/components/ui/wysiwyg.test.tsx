import { afterEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, waitFor } from '@testing-library/react';
import WYSIWYGEditor from '@/components/ui/wysiwyg';

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe('WYSIWYGEditor placeholder', () => {
  it('matches the editor’s type but always stays on one truncated line', async () => {
    // What the task form passes: a scrolling, wrapping editor.
    const { findByText, getByRole } = render(
      <WYSIWYGEditor
        value=""
        onChange={() => {}}
        placeholder="Add more details"
        className="h-24 overflow-auto whitespace-pre-wrap text-sm"
      />
    );

    const placeholder = (await findByText('Add more details')).className;
    const classes = placeholder.split(' ');
    expect(classes).toContain('truncate');
    expect(classes).toContain('text-sm');
    expect(classes).toContain('h-24');
    expect(classes).not.toContain('overflow-auto');
    expect(classes).not.toContain('whitespace-pre-wrap');
    expect(classes).not.toContain('text-base');

    // The editor itself keeps what the caller asked for.
    const editor = getByRole('textbox', { name: 'Markdown editor' });
    expect(editor.className.split(' ')).toContain('overflow-auto');
  });
});

describe('WYSIWYGEditor read-only file links', () => {
  const message = [
    'See [the report](docs/report.md), [docs](https://example.com) and',
    '[the app](http://localhost:5173/).',
    '',
    'Open `out/index.html:3` or read `src/main.rs`.',
  ].join('\n');

  const link = (container: HTMLElement, text: string) =>
    Array.from(container.querySelectorAll('a')).find(
      (a) => a.textContent === text
    );

  it('opens local files from the attempt in a new tab', async () => {
    const open = vi.spyOn(window, 'open').mockReturnValue(null);
    const { container } = render(
      <WYSIWYGEditor value={message} disabled taskAttemptId="a1" />
    );

    await waitFor(() =>
      expect(link(container, 'the report')?.getAttribute('href')).toBe(
        '/api/task-attempts/a1/view-file?path=docs%2Freport.md'
      )
    );
    expect(link(container, 'the report')?.target).toBe('_blank');
    expect(link(container, 'docs')?.getAttribute('href')).toBe(
      'https://example.com'
    );
    // Plain http too: dev servers through an SSH tunnel.
    expect(link(container, 'the app')?.getAttribute('href')).toBe(
      'http://localhost:5173/'
    );
    expect(link(container, 'the app')?.target).toBe('_blank');

    const code = Array.from(container.querySelectorAll('code'));
    const html = code.find((c) => c.textContent === 'out/index.html:3')!;
    const rust = code.find((c) => c.textContent === 'src/main.rs')!;
    await waitFor(() => expect(html.dataset.clickableCode).toBe('true'));
    expect(rust.dataset.clickableCode).toBeUndefined();

    fireEvent.click(html);
    expect(open).toHaveBeenCalledWith(
      '/api/task-attempts/a1/view-file?path=out%2Findex.html',
      '_blank',
      'noopener,noreferrer'
    );
  });

  it('leaves relative links inert without an attempt', async () => {
    const { container } = render(<WYSIWYGEditor value={message} disabled />);

    await waitFor(() =>
      expect(link(container, 'docs')?.getAttribute('href')).toBe(
        'https://example.com'
      )
    );
    expect(link(container, 'the report')?.hasAttribute('href')).toBe(false);
    expect(container.querySelector('[data-clickable-code]')).toBeNull();
  });
});
