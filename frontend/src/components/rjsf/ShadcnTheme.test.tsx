import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { useMemo, useState } from 'react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import Form from '@rjsf/core';
import type { RJSFSchema, UiSchema } from '@rjsf/utils';
import validator from '@rjsf/validator-ajv8';

import { shadcnTheme } from './theme';

// Radix Select can't be driven in jsdom; this swaps in a native <select>.
vi.mock('@/components/ui/select', () => import('@/test/SelectStub'));

afterEach(cleanup);

type Data = Record<string, unknown>;

// Wired the way ExecutorConfigForm wires it: the theme's widgets, templates
// and fields on a real rjsf Form, with `env` routed through the
// KeyValueField's `onEnvChange` form-context hook.
function Harness({
  schema,
  uiSchema,
  initial = {},
  onData,
  disabled,
  onFocus,
  onBlur,
}: {
  schema: RJSFSchema;
  uiSchema?: UiSchema;
  initial?: Data;
  onData: (d: Data) => void;
  disabled?: boolean;
  onFocus?: (id: string, value: unknown) => void;
  onBlur?: (id: string, value: unknown) => void;
}) {
  const [data, setData] = useState<Data>(initial);
  const formContext = useMemo(
    () => ({
      onEnvChange: (env: Record<string, string> | undefined) => {
        const next = { ...data, env };
        setData(next);
        onData(next);
      },
    }),
    [data, onData]
  );
  return (
    <Form
      schema={schema}
      uiSchema={{ env: { 'ui:field': 'KeyValueField' }, ...uiSchema }}
      formData={data}
      formContext={formContext}
      onChange={(e) => {
        setData(e.formData);
        onData(e.formData);
      }}
      validator={validator}
      disabled={disabled}
      onFocus={onFocus}
      onBlur={onBlur}
      liveValidate
      showErrorList={false}
      widgets={shadcnTheme.widgets}
      templates={shadcnTheme.templates}
      fields={shadcnTheme.fields}
    >
      {/* no submit button */}
      <></>
    </Form>
  );
}

function setup(props: Omit<Parameters<typeof Harness>[0], 'onData'>) {
  const onData = vi.fn();
  const utils = render(<Harness {...props} onData={onData} />);
  const last = (): Data => onData.mock.calls.at(-1)![0];
  const byId = <T extends HTMLElement>(id: string) =>
    utils.container.querySelector(`#${id}`) as T;
  return { ...utils, onData, last, byId };
}

describe('text widgets', () => {
  const schema: RJSFSchema = {
    type: 'object',
    properties: {
      model: { type: 'string', title: 'Model' },
      append_prompt: { type: ['string', 'null'], title: 'Append prompt' },
      notes: { type: 'string', title: 'Notes' },
    },
  };
  const uiSchema: UiSchema = {
    append_prompt: { 'ui:widget': 'textarea' },
    notes: { 'ui:widget': 'textarea', 'ui:options': { rows: 7 } },
  };

  it('writes typed text and drops the field again when cleared', () => {
    const { byId, last } = setup({ schema, uiSchema });
    const model = byId<HTMLInputElement>('root_model');

    fireEvent.change(model, { target: { value: 'opus' } });
    expect(last().model).toBe('opus');

    fireEvent.change(model, { target: { value: '' } });
    expect(last().model).toBeUndefined();
    expect(model.value).toBe('');
  });

  it('textarea does the same, sized by title or ui:options', () => {
    const { byId, last } = setup({
      schema,
      uiSchema,
      initial: { append_prompt: 'be brief' },
    });
    const prompt = byId<HTMLTextAreaElement>('root_append_prompt');
    expect(prompt.tagName).toBe('TEXTAREA');
    expect(prompt.value).toBe('be brief');
    expect(prompt.rows).toBe(4); // title mentions "prompt"
    expect(byId<HTMLTextAreaElement>('root_notes').rows).toBe(7);

    fireEvent.change(prompt, { target: { value: '' } });
    expect(last().append_prompt).toBeUndefined();
  });

  it('reports focus and blur with the field id and current text', () => {
    const onFocus = vi.fn();
    const onBlur = vi.fn();
    const { byId } = setup({
      schema,
      uiSchema,
      initial: { model: 'opus', notes: 'n' },
      onFocus,
      onBlur,
    });
    fireEvent.focus(byId('root_model'));
    fireEvent.blur(byId('root_model'));
    fireEvent.focus(byId('root_notes'));
    fireEvent.blur(byId('root_notes'));
    expect(onFocus.mock.calls).toEqual([
      ['root_model', 'opus'],
      ['root_notes', 'n'],
    ]);
    expect(onBlur.mock.calls).toEqual([
      ['root_model', 'opus'],
      ['root_notes', 'n'],
    ]);
  });

  it('textarea defaults to three rows', () => {
    const { byId } = setup({
      schema,
      uiSchema: { notes: { 'ui:widget': 'textarea' } },
    });
    expect(byId<HTMLTextAreaElement>('root_notes').rows).toBe(3);
  });
});

describe('SelectWidget', () => {
  const schema: RJSFSchema = {
    type: 'object',
    properties: {
      sandbox: { type: 'string', enum: ['auto', 'danger'], title: 'Sandbox' },
      effort: {
        type: ['string', 'null'],
        enum: ['low', 'high', null],
        title: 'Effort',
      },
    },
  };

  const optionLabels = (select: HTMLSelectElement) =>
    Array.from(select.options)
      .filter((o) => o.value)
      .map((o) => [o.value, o.textContent]);

  it('lists the enum and writes the chosen value', () => {
    const { byId, last } = setup({ schema });
    const sandbox = byId<HTMLSelectElement>('root_sandbox');
    expect(optionLabels(sandbox)).toEqual([
      ['auto', 'auto'],
      ['danger', 'danger'],
    ]);
    fireEvent.change(sandbox, { target: { value: 'danger' } });
    expect(last().sandbox).toBe('danger');
  });

  it('offers "Not specified" for a nullable enum and shows null as it', () => {
    const { byId, last } = setup({ schema, initial: { effort: null } });
    const effort = byId<HTMLSelectElement>('root_effort');
    expect(optionLabels(effort)).toEqual([
      ['__null__', 'Not specified'],
      ['low', 'low'],
      ['high', 'high'],
    ]);
    expect(effort.value).toBe('__null__');

    fireEvent.change(effort, { target: { value: 'high' } });
    expect(last().effort).toBe('high');

    // "Not specified" writes the field's empty value (unset), never the
    // string '__null__'.
    fireEvent.change(effort, { target: { value: '__null__' } });
    expect(last().effort).toBeUndefined();
  });
});

describe('CheckboxWidget', () => {
  it('toggles a boolean', () => {
    const { last } = setup({
      schema: {
        type: 'object',
        properties: { yolo: { type: 'boolean', title: 'Yolo' } },
      },
    });
    const box = screen.getByRole('checkbox');
    expect(box.getAttribute('aria-checked')).toBe('false');
    fireEvent.click(box);
    expect(last().yolo).toBe(true);
    expect(box.getAttribute('aria-checked')).toBe('true');
    fireEvent.click(box);
    expect(last().yolo).toBe(false);
  });
});

describe('KeyValueField', () => {
  const schema: RJSFSchema = {
    type: 'object',
    properties: {
      env: {
        type: ['object', 'null'],
        title: 'Environment',
        additionalProperties: { type: 'string' },
      },
    },
  };

  const newKey = () =>
    screen.getByLabelText('New environment variable key') as HTMLInputElement;
  const newValue = () =>
    screen.getByLabelText('New environment variable value') as HTMLInputElement;
  const addButton = () =>
    screen.getByLabelText('Add environment variable') as HTMLButtonElement;

  it('adds a trimmed key with the button or Enter, then clears the inputs', () => {
    const { last } = setup({ schema });
    expect(addButton().disabled).toBe(true);

    fireEvent.change(newKey(), { target: { value: '  API_KEY ' } });
    fireEvent.change(newValue(), { target: { value: 'secret' } });
    expect(addButton().disabled).toBe(false);
    fireEvent.click(addButton());
    expect(last().env).toEqual({ API_KEY: 'secret' });
    expect(newKey().value).toBe('');
    expect(newValue().value).toBe('');

    fireEvent.change(newKey(), { target: { value: 'DEBUG' } });
    fireEvent.keyDown(newValue(), { key: 'Enter' });
    expect(last().env).toEqual({ API_KEY: 'secret', DEBUG: '' });
  });

  it('ignores a blank key', () => {
    const { onData } = setup({ schema });
    fireEvent.change(newKey(), { target: { value: '   ' } });
    fireEvent.keyDown(newValue(), { key: 'Enter' });
    expect(onData).not.toHaveBeenCalled();
  });

  it('edits a value in place and keeps the key read-only', () => {
    const { last } = setup({ schema, initial: { env: { A: '1', B: '2' } } });
    const keys = screen.getAllByLabelText('Environment variable key');
    expect(keys.map((k) => (k as HTMLInputElement).value)).toEqual(['A', 'B']);
    expect(keys.every((k) => (k as HTMLInputElement).disabled)).toBe(true);

    fireEvent.change(screen.getByLabelText('Value for B'), {
      target: { value: 'two' },
    });
    expect(last().env).toEqual({ A: '1', B: 'two' });
  });

  it('removing the last entry unsets env rather than leaving {}', () => {
    const { last } = setup({ schema, initial: { env: { A: '1', B: '2' } } });
    fireEvent.click(screen.getByLabelText('Remove A'));
    expect(last().env).toEqual({ B: '2' });
    fireEvent.click(screen.getByLabelText('Remove B'));
    expect(last().env).toBeUndefined();
    expect(screen.queryAllByLabelText('Environment variable key')).toHaveLength(
      0
    );
  });

  it('is fully disabled when the form is', () => {
    setup({ schema, initial: { env: { A: '1' } }, disabled: true });
    const inputs = [
      screen.getByLabelText('Value for A'),
      screen.getByLabelText('Remove A'),
      newKey(),
      newValue(),
      addButton(),
    ] as (HTMLInputElement | HTMLButtonElement)[];
    expect(inputs.map((i) => i.disabled)).toEqual([
      true,
      true,
      true,
      true,
      true,
    ]);
  });
});

describe('templates', () => {
  it('array template adds and removes items', () => {
    const { last, container } = setup({
      schema: {
        type: 'object',
        properties: {
          args: { type: 'array', title: 'Args', items: { type: 'string' } },
        },
      },
      initial: { args: ['--fast'] },
    });
    fireEvent.click(screen.getByRole('button', { name: 'Add Item' }));
    expect(last().args).toHaveLength(2);

    const removes = container.querySelectorAll('button[title="Remove item"]');
    expect(removes).toHaveLength(2);
    fireEvent.click(removes[0]);
    expect(last().args).toHaveLength(1);
  });

  it('array template renders nothing for an empty fixed array', () => {
    const { container } = setup({
      schema: {
        type: 'object',
        properties: {
          fixed: {
            type: 'array',
            title: 'Fixed',
            items: { type: 'string' },
            maxItems: 0,
          },
        },
      },
    });
    expect(screen.queryByRole('button', { name: 'Add Item' })).toBeNull();
    expect(container.textContent).toContain('Fixed');
  });

  it('field template shows label, required marker, description and errors', () => {
    const { container, byId } = setup({
      schema: {
        type: 'object',
        required: ['model'],
        properties: {
          model: {
            type: 'string',
            title: 'Model',
            description: 'Which model to run',
            minLength: 3,
          },
        },
      },
    });
    const text = container.textContent ?? '';
    expect(text).toContain('Model*');
    expect(text).toContain('Which model to run');

    fireEvent.change(byId('root_model'), { target: { value: 'ab' } });
    expect(
      Array.from(container.querySelectorAll('p.text-destructive')).map(
        (p) => p.textContent
      )
    ).toEqual(['must NOT have fewer than 3 characters']);
  });
});
