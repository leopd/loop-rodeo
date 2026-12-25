import { useCallback, useEffect, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import {
  ArrowDownToLine,
  Check,
  ChevronsDownUp,
  ChevronsUpDown,
  CodeXml,
  Copy,
  FileDiff,
  FileSearch,
  X,
} from 'lucide-react';
import { Button } from '../ui/button';
import { ToggleGroup, ToggleGroupItem } from '../ui/toggle-group';
import {
  Tooltip,
  TooltipContent,
  TooltipProvider,
  TooltipTrigger,
} from '../ui/tooltip';
import type { LayoutMode } from '../layout/TasksLayout';
import type { TaskWithAttemptStatus } from 'shared/types';
import { ActionsDropdown } from '../ui/actions-dropdown';
import {
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
} from '../ui/dropdown-menu';
import { usePostHog } from 'posthog-js/react';
import { WorkspaceWithSession } from '@/types/attempt';
import { useConversationScroll } from '@/contexts/ConversationScrollContext';
import { useTurnCollapseControls } from '@/stores/useTurnCollapseStore';
import { writeClipboardViaBridge } from '@/vscode/bridge';
import { OpenFileDialog } from '@/components/dialogs/tasks/OpenFileDialog';

interface AttemptHeaderActionsProps {
  onClose: () => void;
  mode?: LayoutMode;
  onModeChange?: (mode: LayoutMode) => void;
  task: TaskWithAttemptStatus;
  attempt?: WorkspaceWithSession | null;
  /**
   * Phone layout: one menu button instead of a row of icons. The view
   * controls move into the menu; closing and scrolling to the bottom are
   * left to the phone header and the conversation's own button.
   */
  compact?: boolean;
}

export const AttemptHeaderActions = ({
  onClose,
  mode,
  onModeChange,
  task,
  attempt,
  compact = false,
}: AttemptHeaderActionsProps) => {
  const { t } = useTranslation('tasks');
  const posthog = usePostHog();
  const scrollToBottom = useConversationScroll()?.scrollToBottom;
  const { hasTurns, setAllCollapsed } = useTurnCollapseControls();

  const containerRef = attempt?.container_ref ?? null;
  const attemptId = attempt?.id;
  const openFile = useCallback(() => {
    if (attemptId) void OpenFileDialog.show({ attemptId });
  }, [attemptId]);
  const [copied, setCopied] = useState(false);
  const copiedTimeout = useRef<ReturnType<typeof setTimeout> | null>(null);

  useEffect(
    () => () => {
      if (copiedTimeout.current) clearTimeout(copiedTimeout.current);
    },
    []
  );

  const handleCopyContainerRef = useCallback(async () => {
    if (!containerRef) return;

    try {
      await navigator.clipboard.writeText(containerRef);
      setCopied(true);
      if (copiedTimeout.current) clearTimeout(copiedTimeout.current);
      copiedTimeout.current = setTimeout(() => setCopied(false), 2000);
    } catch (err) {
      console.warn('Copy to clipboard failed:', err);
    }
  }, [containerRef]);

  if (compact) {
    const branch = attempt?.branch;
    const canToggleDiffs = typeof mode !== 'undefined' && !!onModeChange;
    return (
      <ActionsDropdown
        task={task}
        attempt={attempt}
        triggerClassName="h-11 w-11 justify-center"
        leadingItems={
          <>
            <DropdownMenuLabel>{t('actionsMenu.view')}</DropdownMenuLabel>
            {hasTurns && (
              <>
                <DropdownMenuItem onClick={() => setAllCollapsed(true)}>
                  <ChevronsDownUp />
                  {t('attemptHeaderActions.collapseAll')}
                </DropdownMenuItem>
                <DropdownMenuItem onClick={() => setAllCollapsed(false)}>
                  <ChevronsUpDown />
                  {t('attemptHeaderActions.expandAll')}
                </DropdownMenuItem>
              </>
            )}
            {canToggleDiffs && (
              <DropdownMenuItem
                onClick={() => onModeChange(mode === 'diffs' ? null : 'diffs')}
              >
                <FileDiff />
                {mode === 'diffs'
                  ? t('attemptHeaderActions.hideDiffs')
                  : t('attemptHeaderActions.showDiffs')}
              </DropdownMenuItem>
            )}
            {branch && (
              <DropdownMenuItem
                onClick={() => void writeClipboardViaBridge(branch)}
              >
                <Copy />
                {t('attemptHeaderActions.copyBranchName')}
              </DropdownMenuItem>
            )}
            {attemptId && (
              <DropdownMenuItem onClick={openFile}>
                <FileSearch />
                {t('attemptHeaderActions.openFile')}
              </DropdownMenuItem>
            )}
            {containerRef && (
              <DropdownMenuItem onClick={handleCopyContainerRef}>
                <CodeXml />
                {t('attemptHeaderActions.copyWorktreePath')}
              </DropdownMenuItem>
            )}
            <DropdownMenuSeparator />
          </>
        }
      />
    );
  }

  return (
    <>
      {hasTurns && (
        <TooltipProvider>
          <div className="inline-flex gap-4">
            <Tooltip>
              <TooltipTrigger asChild>
                <Button
                  variant="icon"
                  aria-label={t('attemptHeaderActions.collapseAll')}
                  onClick={() => setAllCollapsed(true)}
                >
                  <ChevronsDownUp className="h-4 w-4" />
                </Button>
              </TooltipTrigger>
              <TooltipContent side="bottom">
                {t('attemptHeaderActions.collapseAll')}
              </TooltipContent>
            </Tooltip>

            <Tooltip>
              <TooltipTrigger asChild>
                <Button
                  variant="icon"
                  aria-label={t('attemptHeaderActions.expandAll')}
                  onClick={() => setAllCollapsed(false)}
                >
                  <ChevronsUpDown className="h-4 w-4" />
                </Button>
              </TooltipTrigger>
              <TooltipContent side="bottom">
                {t('attemptHeaderActions.expandAll')}
              </TooltipContent>
            </Tooltip>
          </div>
        </TooltipProvider>
      )}
      {scrollToBottom && (
        <TooltipProvider>
          <Tooltip>
            <TooltipTrigger asChild>
              <Button
                variant="icon"
                aria-label="Scroll to bottom"
                onClick={scrollToBottom}
              >
                <ArrowDownToLine className="h-4 w-4" />
              </Button>
            </TooltipTrigger>
            <TooltipContent side="bottom">
              {t('attemptHeaderActions.scrollToBottom')}
            </TooltipContent>
          </Tooltip>
        </TooltipProvider>
      )}
      {attemptId && (
        <TooltipProvider>
          <Tooltip>
            <TooltipTrigger asChild>
              <Button
                variant="icon"
                aria-label={t('attemptHeaderActions.openFile')}
                onClick={openFile}
              >
                <FileSearch className="h-4 w-4" />
              </Button>
            </TooltipTrigger>
            <TooltipContent side="bottom">
              {t('attemptHeaderActions.openFile')}
            </TooltipContent>
          </Tooltip>
        </TooltipProvider>
      )}
      {containerRef && (
        <TooltipProvider>
          <Tooltip>
            <TooltipTrigger asChild>
              <Button
                variant="icon"
                aria-label="Copy worktree path"
                onClick={handleCopyContainerRef}
              >
                {copied ? (
                  <Check className="h-4 w-4" />
                ) : (
                  <CodeXml className="h-4 w-4" />
                )}
              </Button>
            </TooltipTrigger>
            <TooltipContent side="bottom">
              {copied
                ? t('attempt.copied')
                : t('attemptHeaderActions.copyWorktreePath')}
            </TooltipContent>
          </Tooltip>
        </TooltipProvider>
      )}
      {typeof mode !== 'undefined' && onModeChange && (
        <TooltipProvider>
          <ToggleGroup
            type="single"
            value={mode ?? ''}
            onValueChange={(v) => {
              const newMode = (v as LayoutMode) || null;

              // Track view navigation
              if (newMode === 'preview') {
                posthog?.capture('preview_navigated', {
                  trigger: 'button',
                  timestamp: new Date().toISOString(),
                  source: 'frontend',
                });
              } else if (newMode === 'diffs') {
                posthog?.capture('diffs_navigated', {
                  trigger: 'button',
                  timestamp: new Date().toISOString(),
                  source: 'frontend',
                });
              } else if (newMode === null) {
                // Closing the view (clicked active button)
                posthog?.capture('view_closed', {
                  trigger: 'button',
                  from_view: mode ?? 'attempt',
                  timestamp: new Date().toISOString(),
                  source: 'frontend',
                });
              }

              onModeChange(newMode);
            }}
            className="inline-flex gap-4"
            aria-label="Layout mode"
          >
            <Tooltip>
              <TooltipTrigger asChild>
                <ToggleGroupItem
                  value="diffs"
                  aria-label="Diffs"
                  active={mode === 'diffs'}
                >
                  <FileDiff className="h-4 w-4" />
                </ToggleGroupItem>
              </TooltipTrigger>
              <TooltipContent side="bottom">
                {t('attemptHeaderActions.diffs')}
              </TooltipContent>
            </Tooltip>
            {/* {attempt?.id && (
              <>
                <div className="h-4 w-px bg-border" />
                <Tooltip>
                  <TooltipTrigger asChild>
                    <Link
                      to={`/workspaces/${attempt.id}`}
                      className="inline-flex items-center justify-center text-primary-foreground/70 hover:text-accent-foreground"
                      aria-label="Try the new UI"
                    >
                      <Sparkles className="h-4 w-4" />
                    </Link>
                  </TooltipTrigger>
                  <TooltipContent side="bottom">
                    {t('attemptHeaderActions.tryNewUI')}
                  </TooltipContent>
                </Tooltip>
              </>
            )} */}
          </ToggleGroup>
        </TooltipProvider>
      )}
      {typeof mode !== 'undefined' && onModeChange && (
        <div className="h-4 w-px bg-border" />
      )}
      <ActionsDropdown task={task} attempt={attempt} />
      <Button variant="icon" aria-label="Close" onClick={onClose}>
        <X size={16} />
      </Button>
    </>
  );
};
