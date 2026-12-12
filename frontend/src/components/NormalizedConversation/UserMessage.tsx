import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { ChevronDown, ChevronRight } from 'lucide-react';
import WYSIWYGEditor from '@/components/ui/wysiwyg';
import { BaseAgentCapability } from 'shared/types';
import type { WorkspaceWithSession } from '@/types/attempt';
import { useUserSystem } from '@/components/ConfigProvider';
import { useRetryUi } from '@/contexts/RetryUiContext';
import { useAttemptExecution } from '@/hooks/useAttemptExecution';
import { useTurnCollapse } from '@/contexts/TurnCollapseContext';
import { RetryEditorInline } from './RetryEditorInline';
import { PromptTime } from './TurnTiming';

const UserMessage = ({
  content,
  executionProcessId,
  taskAttempt,
  turnKey,
}: {
  content: string;
  executionProcessId?: string;
  taskAttempt?: WorkspaceWithSession;
  /** patchKey of this prompt, used to collapse the response that follows it */
  turnKey?: string;
}) => {
  const { t } = useTranslation('tasks');
  const [isEditing, setIsEditing] = useState(false);
  const { collapsed, hiddenCount, isCollapsible, toggle } =
    useTurnCollapse(turnKey);
  const { capabilities } = useUserSystem();
  const { activeRetryProcessId, setActiveRetryProcessId, isProcessGreyed } =
    useRetryUi();
  const { isAttemptRunning } = useAttemptExecution(taskAttempt?.id);

  const canFork = !!(
    taskAttempt?.session?.executor &&
    capabilities?.[taskAttempt.session.executor]?.includes(
      BaseAgentCapability.SESSION_FORK
    )
  );

  const startRetry = () => {
    if (!executionProcessId || !taskAttempt) return;
    setIsEditing(true);
    setActiveRetryProcessId(executionProcessId);
  };

  const onCancelled = () => {
    setIsEditing(false);
    setActiveRetryProcessId(null);
  };

  const showRetryEditor =
    !!executionProcessId &&
    isEditing &&
    activeRetryProcessId === executionProcessId;
  const greyed =
    !!executionProcessId &&
    isProcessGreyed(executionProcessId) &&
    !showRetryEditor;

  // Only show retry button when allowed (has process, can fork, not running)
  const canRetry = executionProcessId && canFork && !isAttemptRunning;

  return (
    <div className={`py-2 ${greyed ? 'opacity-50 pointer-events-none' : ''}`}>
      <div className="bg-background px-4 py-2 text-sm">
        {(executionProcessId || (isCollapsible && !showRetryEditor)) && (
          <div className="flex items-center justify-between gap-2">
            {executionProcessId ? (
              <PromptTime processId={executionProcessId} />
            ) : (
              <span />
            )}
            {isCollapsible && !showRetryEditor && (
              <button
                type="button"
                onClick={toggle}
                className="group flex items-center gap-1 -mr-1 px-1 py-0.5 rounded text-xs text-muted-foreground hover:text-foreground hover:bg-muted transition-colors"
                aria-expanded={!collapsed}
                title={
                  collapsed
                    ? t('conversation.turn.expand')
                    : t('conversation.turn.collapse')
                }
              >
                {collapsed ? (
                  <>
                    <ChevronRight className="h-3 w-3" />
                    {t('conversation.turn.hidden', { count: hiddenCount })}
                  </>
                ) : (
                  <ChevronDown className="h-3 w-3 opacity-50 group-hover:opacity-100" />
                )}
              </button>
            )}
          </div>
        )}
        <div className="py-3">
          {showRetryEditor && taskAttempt ? (
            <RetryEditorInline
              attempt={taskAttempt}
              executionProcessId={executionProcessId}
              initialContent={content}
              onCancelled={onCancelled}
            />
          ) : (
            <WYSIWYGEditor
              value={content}
              disabled
              className="whitespace-pre-wrap break-words flex flex-col gap-1 font-light"
              taskAttemptId={taskAttempt?.id}
              onEdit={canRetry ? startRetry : undefined}
            />
          )}
        </div>
      </div>
    </div>
  );
};

export default UserMessage;
