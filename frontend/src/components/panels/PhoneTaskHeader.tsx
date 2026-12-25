import type { ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import { ArrowLeft } from 'lucide-react';
import { Button } from '@/components/ui/button';

interface PhoneTaskHeaderProps {
  title: string;
  /** Shown small under the title, e.g. the attempt's branch. */
  subtitle?: string | null;
  onBack: () => void;
  /** Rendered as a link to the task itself when given. */
  onTitleClick?: () => void;
  actions?: ReactNode;
}

/**
 * The header of an open task on a phone: back, title, one menu. It stays a
 * single row however long the title is, because every row it takes comes out
 * of the conversation.
 */
export function PhoneTaskHeader({
  title,
  subtitle,
  onBack,
  onTitleClick,
  actions,
}: PhoneTaskHeaderProps) {
  const { t } = useTranslation('tasks');

  const text = (
    <>
      <span className="block truncate text-base">{title}</span>
      {subtitle && (
        <span className="block truncate text-xs text-secondary-foreground">
          {subtitle}
        </span>
      )}
    </>
  );

  return (
    <div className="flex h-12 items-center bg-background border-b border-dashed">
      <Button
        variant="icon"
        className="h-11 w-11 shrink-0 justify-center"
        aria-label={t('attemptHeaderActions.backToBoard')}
        onClick={onBack}
      >
        <ArrowLeft className="h-5 w-5" />
      </Button>
      {onTitleClick ? (
        <button
          type="button"
          className="min-w-0 flex-1 text-left"
          onClick={onTitleClick}
        >
          {text}
        </button>
      ) : (
        <div className="min-w-0 flex-1">{text}</div>
      )}
      {actions && <div className="flex shrink-0 items-center">{actions}</div>}
    </div>
  );
}
