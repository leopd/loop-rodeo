import { useRef, type ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import { PROMPT_VARIABLES } from 'shared/types';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Label } from '@/components/ui/label';
import { Textarea } from '@/components/ui/textarea';
import {
  findUnknownVariables,
  insertAtSelection,
  placeholder,
} from '@/utils/promptVariables';

interface PromptEditorProps {
  id: string;
  label: ReactNode;
  helper?: ReactNode;
  value: string;
  onChange: (value: string) => void;
  placeholder?: string;
  /** When given, the editor shows whether the text differs from it and offers to reset. */
  defaultValue?: string;
  rows?: number;
}

/** A standing-instructions prompt, with its `{{variables}}` documented. */
export function PromptEditor({
  id,
  label,
  helper,
  value,
  onChange,
  placeholder: placeholderText,
  defaultValue,
  rows = 6,
}: PromptEditorProps) {
  const { t } = useTranslation('settings');
  const textarea = useRef<HTMLTextAreaElement>(null);
  const unknown = findUnknownVariables(value);
  const modified = defaultValue !== undefined && value !== defaultValue;

  const insert = (name: string) => {
    const el = textarea.current;
    const { text, cursor } = insertAtSelection(
      value,
      el?.selectionStart ?? value.length,
      el?.selectionEnd ?? value.length,
      placeholder(name)
    );
    onChange(text);
    requestAnimationFrame(() => {
      el?.focus();
      el?.setSelectionRange(cursor, cursor);
    });
  };

  return (
    <div className="space-y-2">
      <div className="flex items-center gap-2">
        <Label htmlFor={id}>{label}</Label>
        {modified && (
          <>
            <Badge variant="secondary">{t('settings.prompts.modified')}</Badge>
            <Button
              type="button"
              variant="link"
              size="sm"
              className="h-auto p-0"
              onClick={() => onChange(defaultValue)}
            >
              {t('settings.prompts.resetToDefault')}
            </Button>
          </>
        )}
      </div>
      <Textarea
        id={id}
        ref={textarea}
        value={value}
        onChange={(e) => onChange(e.target.value)}
        placeholder={placeholderText}
        rows={rows}
        className="font-mono text-sm"
      />
      {unknown.length > 0 && (
        <p role="alert" className="text-sm text-destructive">
          {t('settings.prompts.variables.unknown', {
            names: unknown.map(placeholder).join(', '),
            interpolation: { escapeValue: false },
          })}
        </p>
      )}
      {helper && <p className="text-sm text-muted-foreground">{helper}</p>}
      <details className="text-sm">
        <summary className="cursor-pointer text-muted-foreground">
          {t('settings.prompts.variables.title')}
        </summary>
        <p className="mt-2 text-muted-foreground">
          {t('settings.prompts.variables.description')}
        </p>
        <dl className="mt-2 grid grid-cols-[auto_1fr] gap-x-4 gap-y-1">
          {PROMPT_VARIABLES.map((variable) => (
            <div key={variable.name} className="contents">
              <dt>
                <button
                  type="button"
                  className="font-mono text-xs underline-offset-2 hover:underline"
                  onClick={() => insert(variable.name)}
                >
                  {placeholder(variable.name)}
                </button>
              </dt>
              <dd className="text-muted-foreground">{variable.description}</dd>
            </div>
          ))}
        </dl>
      </details>
    </div>
  );
}
