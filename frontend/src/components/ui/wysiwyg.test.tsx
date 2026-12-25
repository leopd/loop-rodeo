import { afterEach, describe, expect, it } from 'vitest';
import { cleanup, render } from '@testing-library/react';
import WYSIWYGEditor from '@/components/ui/wysiwyg';

afterEach(cleanup);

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
