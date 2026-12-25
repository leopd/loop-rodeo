import { useState, type ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import { SlidersHorizontal, type LucideIcon } from 'lucide-react';
import { Button } from '@/components/ui/button';
import { cn } from '@/lib/utils';
import { FollowUpActionBar } from './FollowUpActionBar';

interface FollowUpComposerProps {
  /**
   * Phone layout: the editor and the primary action share one row, and the
   * secondary controls stay folded away until the editor is used.
   */
  compact: boolean;
  /** Alerts and banners above the editor. */
  notices?: ReactNode;
  editor: ReactNode;
  /** Secondary controls: model, attachments, scheduling. */
  tools: ReactNode;
  /** Compact layout only: keep the tools unfolded, with no way to fold them. */
  toolsPinnedOpen?: boolean;
  /** Send, or queue and stop while the agent is running. */
  primary?: ReactNode;
  dimmed?: boolean;
}

/**
 * Lays out the follow-up box. It owns no message state; it only decides where
 * the pieces go.
 */
export function FollowUpComposer({
  compact,
  notices,
  editor,
  tools,
  toolsPinnedOpen = false,
  primary,
  dimmed,
}: FollowUpComposerProps) {
  const { t } = useTranslation('tasks');
  const [toolsToggledOpen, setToolsOpen] = useState(false);
  const toolsOpen = toolsToggledOpen || toolsPinnedOpen;

  if (!compact) {
    return (
      <div
        className={cn(
          'grid h-full min-h-0 grid-rows-[minmax(0,1fr)_auto] overflow-hidden',
          dimmed && 'opacity-50'
        )}
      >
        {/* Scrollable content area */}
        <div className="overflow-y-auto min-h-0 p-4">
          <div className="space-y-2">
            {notices}
            {editor}
          </div>
        </div>

        {/* Always-visible action bar */}
        <div className="p-4">
          <FollowUpActionBar primary={primary}>{tools}</FollowUpActionBar>
        </div>
      </div>
    );
  }

  const toggleLabel = toolsOpen
    ? t('followUp.hideOptions')
    : t('followUp.showOptions');

  return (
    <div
      className={cn(
        'flex h-full min-h-0 flex-col overflow-hidden pb-[env(safe-area-inset-bottom)]',
        dimmed && 'opacity-50'
      )}
    >
      {/* Collapses to nothing when every notice renders nothing. */}
      <div
        data-testid="follow-up-notices"
        className="min-h-0 shrink space-y-2 overflow-y-auto px-3 pt-2 empty:hidden"
      >
        {notices}
      </div>

      {toolsOpen && (
        <div
          data-testid="follow-up-tools"
          className="flex shrink-0 items-center gap-2 px-3 pt-2"
        >
          {tools}
        </div>
      )}

      <div className="flex shrink-0 items-end gap-1 px-2 py-2">
        <Button
          type="button"
          variant="icon"
          className="h-10 w-10 shrink-0 justify-center"
          aria-label={toggleLabel}
          aria-expanded={toolsOpen}
          disabled={toolsPinnedOpen}
          onClick={() => setToolsOpen((open) => !open)}
        >
          <SlidersHorizontal className="h-4 w-4" />
        </Button>
        {/* Starting to write is when the model and attachments matter, so
            focusing the editor unfolds them. Capped so a long draft scrolls
            instead of pushing the conversation off a small screen. */}
        <div
          className="min-w-0 flex-1 self-center overflow-y-auto py-2"
          style={{ maxHeight: 'calc(var(--app-height, 100dvh) * 0.3)' }}
          onFocus={() => setToolsOpen(true)}
        >
          {editor}
        </div>
        {primary != null && (
          <div className="flex shrink-0 items-center gap-1">{primary}</div>
        )}
      </div>
    </div>
  );
}

/**
 * Icon and text of a primary action. The compact layout shows the icon alone
 * and keeps the text for screen readers.
 */
export function ActionLabel({
  icon: Icon,
  compact,
  children,
}: {
  icon: LucideIcon;
  compact: boolean;
  children: ReactNode;
}) {
  return (
    <>
      <Icon className={cn('h-4 w-4', !compact && 'mr-2')} />
      <span className={compact ? 'sr-only' : undefined}>{children}</span>
    </>
  );
}
