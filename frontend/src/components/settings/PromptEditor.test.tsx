import { afterEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { useState } from 'react';
import { PromptEditor } from './PromptEditor';

vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    t: (key: string, opts?: { names?: string }) =>
      opts?.names ? `${key}: ${opts.names}` : key,
  }),
}));

afterEach(cleanup);

/** The editor is controlled; give it real state like its callers do. */
function Harness(props: { initial: string; defaultValue?: string }) {
  const [value, setValue] = useState(props.initial);
  return (
    <PromptEditor
      id="p"
      label="Prompt"
      value={value}
      onChange={setValue}
      defaultValue={props.defaultValue}
    />
  );
}

const textarea = () => screen.getByLabelText('Prompt') as HTMLTextAreaElement;
const resetButton = () =>
  screen.queryByRole('button', { name: 'settings.prompts.resetToDefault' });

describe('PromptEditor', () => {
  it('marks text that differs from the default and resets it', () => {
    render(<Harness initial="Mine" defaultValue="Default" />);

    expect(screen.queryByText('settings.prompts.modified')).not.toBeNull();
    fireEvent.click(resetButton()!);

    expect(textarea().value).toBe('Default');
    expect(screen.queryByText('settings.prompts.modified')).toBeNull();
    expect(resetButton()).toBeNull();
  });

  it('shows no modified state without a default', () => {
    render(<Harness initial="Mine" />);

    expect(screen.queryByText('settings.prompts.modified')).toBeNull();
  });

  it('warns about placeholders that are not variables', () => {
    render(<Harness initial="On {{branch}} for {{task_id}}" />);

    expect(screen.getByRole('alert').textContent).toBe(
      'settings.prompts.variables.unknown: {{branch}}'
    );
  });

  it('inserts a variable at the cursor', () => {
    render(<Harness initial="Branch: . Done" />);
    textarea().setSelectionRange(8, 8);

    fireEvent.click(screen.getByRole('button', { name: '{{project_branch}}' }));

    expect(textarea().value).toBe('Branch: {{project_branch}}. Done');
  });

  it('documents every variable', () => {
    render(<Harness initial="" />);

    for (const name of [
      'project_name',
      'project_id',
      'task_title',
      'task_id',
      'attempt_id',
      'project_branch',
      'target_branch',
      'repos',
    ]) {
      expect(
        screen.getByRole('button', { name: `{{${name}}}` })
      ).not.toBeNull();
    }
  });
});
