import {
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
} from 'react';
import type { ReactNode } from 'react';
import type {
  ApprovalStatus,
  QuestionAnswer,
  QuestionSpec,
  ToolStatus,
} from 'shared/types';
import { Button } from '@/components/ui/button';
import {
  Tooltip,
  TooltipContent,
  TooltipProvider,
  TooltipTrigger,
} from '@/components/ui/tooltip';
import { approvalsApi } from '@/lib/api';
import { Check, X } from 'lucide-react';
import WYSIWYGEditor from '@/components/ui/wysiwyg';

import { useHotkeysContext } from 'react-hotkeys-hook';
import { TabNavContext } from '@/contexts/TabNavigationContext';
import { useKeyApproveRequest, useKeyDenyApproval, Scope } from '@/keyboard';
import { useProject } from '@/contexts/ProjectContext';
import { useApprovalForm } from '@/contexts/ApprovalFormContext';
import { serverNow } from '@/lib/serverClock';

const DEFAULT_DENIAL_REASON = 'User denied this tool use request.';

// ---------- Types ----------
interface PendingApprovalEntryProps {
  pendingStatus: Extract<ToolStatus, { status: 'pending_approval' }>;
  executionProcessId?: string;
  /**
   * Present when the pending tool is a question rather than a permission
   * request. Questions are answered by picking an option, not approved/denied.
   * A batched call asks several at once; they are answered in order.
   */
  questions?: QuestionSpec[];
  children: ReactNode;
}

function useApprovalCountdown(
  requestedAt: string | number | Date,
  timeoutAt: string | number | Date,
  paused: boolean
) {
  const totalSeconds = useMemo(() => {
    const total = Math.floor(
      (new Date(timeoutAt).getTime() - new Date(requestedAt).getTime()) / 1000
    );
    return Math.max(1, total);
  }, [requestedAt, timeoutAt]);

  const [timeLeft, setTimeLeft] = useState<number>(() => {
    const remaining = new Date(timeoutAt).getTime() - serverNow().getTime();
    return Math.max(0, Math.floor(remaining / 1000));
  });

  useEffect(() => {
    if (paused) return;
    const id = window.setInterval(() => {
      const remaining = new Date(timeoutAt).getTime() - serverNow().getTime();
      const next = Math.max(0, Math.floor(remaining / 1000));
      setTimeLeft(next);
      if (next <= 0) window.clearInterval(id);
    }, 1000);

    return () => window.clearInterval(id);
  }, [timeoutAt, paused]);

  const percent = useMemo(
    () =>
      Math.max(0, Math.min(100, Math.round((timeLeft / totalSeconds) * 100))),
    [timeLeft, totalSeconds]
  );

  return { timeLeft, percent };
}

function ActionButtons({
  disabled,
  isResponding,
  onApprove,
  onStartDeny,
}: {
  disabled: boolean;
  isResponding: boolean;
  onApprove: () => void;
  onStartDeny: () => void;
}) {
  return (
    <div className="flex items-center gap-1.5 pr-4">
      <Tooltip>
        <TooltipTrigger asChild>
          <Button
            onClick={onApprove}
            variant="ghost"
            className="h-8 w-8 rounded-full p-0"
            disabled={disabled}
            aria-label={isResponding ? 'Submitting approval' : 'Approve'}
            aria-busy={isResponding}
          >
            <Check className="h-5 w-5" />
          </Button>
        </TooltipTrigger>
        <TooltipContent>
          <p>{isResponding ? 'Submitting…' : 'Approve request'}</p>
        </TooltipContent>
      </Tooltip>

      <Tooltip>
        <TooltipTrigger asChild>
          <Button
            onClick={onStartDeny}
            variant="ghost"
            className="h-8 w-8 rounded-full p-0"
            disabled={disabled}
            aria-label={isResponding ? 'Submitting denial' : 'Deny'}
            aria-busy={isResponding}
          >
            <X className="h-5 w-5" />
          </Button>
        </TooltipTrigger>
        <TooltipContent>
          <p>{isResponding ? 'Submitting…' : 'Provide denial reason'}</p>
        </TooltipContent>
      </Tooltip>
    </div>
  );
}

function DenyReasonForm({
  isResponding,
  value,
  onChange,
  onCancel,
  onSubmit,
  projectId,
  /** Answering a question rather than denying a request changes the wording. */
  isQuestion = false,
}: {
  isResponding: boolean;
  value: string;
  onChange: (v: string) => void;
  onCancel: () => void;
  onSubmit: () => void;
  projectId?: string;
  isQuestion?: boolean;
}) {
  return (
    <div className="flex flex-col gap-2 p-4">
      <WYSIWYGEditor
        value={value}
        onChange={onChange}
        placeholder={
          isQuestion
            ? 'Type your answer... Type @ to insert tags or search files.'
            : 'Let the agent know why this request was denied... Type @ to insert tags or search files.'
        }
        disabled={isResponding}
        className="min-h-[80px]"
        projectId={projectId}
        onCmdEnter={onSubmit}
      />
      <div className="flex flex-wrap items-center justify-end gap-2">
        <Button
          variant="ghost"
          size="sm"
          onClick={onCancel}
          disabled={isResponding}
        >
          Cancel
        </Button>
        <Button size="sm" onClick={onSubmit} disabled={isResponding}>
          {isQuestion ? 'Send answer' : 'Deny'}
        </Button>
      </div>
    </div>
  );
}

// ---------- Main Component ----------
const PendingApprovalEntry = ({
  pendingStatus,
  executionProcessId,
  questions,
  children,
}: PendingApprovalEntryProps) => {
  const [isResponding, setIsResponding] = useState(false);
  const [selected, setSelected] = useState<string[]>([]);
  const [answers, setAnswers] = useState<QuestionAnswer[]>([]);
  const current = questions?.[answers.length];
  const [hasResponded, setHasResponded] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const {
    isEnteringReason,
    denyReason,
    setIsEnteringReason,
    setDenyReason,
    clear,
  } = useApprovalForm(pendingStatus.approval_id);

  const { projectId } = useProject();

  const { enableScope, disableScope, activeScopes } = useHotkeysContext();
  const tabNav = useContext(TabNavContext);
  const isLogsTabActive = tabNav ? tabNav.activeTab === 'logs' : true;
  const dialogScopeActive = activeScopes.includes(Scope.DIALOG);
  const shouldControlScopes = isLogsTabActive && !dialogScopeActive;
  const approvalsScopeEnabledRef = useRef(false);
  const dialogScopeActiveRef = useRef(dialogScopeActive);

  useEffect(() => {
    dialogScopeActiveRef.current = dialogScopeActive;
  }, [dialogScopeActive]);

  const isQuestion = questions != null && questions.length > 0;

  // Questions must stay answerable indefinitely — only tool-approval requests
  // auto-disable when their countdown hits zero.
  const { timeLeft } = useApprovalCountdown(
    pendingStatus.requested_at,
    pendingStatus.timeout_at,
    hasResponded || isQuestion
  );

  const disabled =
    isResponding || hasResponded || (!isQuestion && timeLeft <= 0);

  const shouldEnableApprovalsScope = shouldControlScopes && !disabled;

  useEffect(() => {
    const shouldEnable = shouldEnableApprovalsScope;

    if (shouldEnable && !approvalsScopeEnabledRef.current) {
      enableScope(Scope.APPROVALS);
      disableScope(Scope.KANBAN);
      approvalsScopeEnabledRef.current = true;
    } else if (!shouldEnable && approvalsScopeEnabledRef.current) {
      disableScope(Scope.APPROVALS);
      if (!dialogScopeActive) {
        enableScope(Scope.KANBAN);
      }
      approvalsScopeEnabledRef.current = false;
    }

    return () => {
      if (approvalsScopeEnabledRef.current) {
        disableScope(Scope.APPROVALS);
        if (!dialogScopeActiveRef.current) {
          enableScope(Scope.KANBAN);
        }
        approvalsScopeEnabledRef.current = false;
      }
    };
  }, [
    disableScope,
    enableScope,
    dialogScopeActive,
    shouldEnableApprovalsScope,
  ]);

  const respond = useCallback(
    async (approved: boolean, reason?: string) => {
      if (disabled) return;
      if (!executionProcessId) {
        setError('Missing executionProcessId');
        return;
      }

      setIsResponding(true);
      setError(null);

      const status: ApprovalStatus = approved
        ? { status: 'approved' }
        : { status: 'denied', reason };

      try {
        await approvalsApi.respond(pendingStatus.approval_id, {
          execution_process_id: executionProcessId,
          status,
        });
        setHasResponded(true);
        clear();
      } catch (e: unknown) {
        console.error('Approval respond failed:', e);
        const errorMessage =
          e instanceof Error ? e.message : 'Failed to send response';
        setError(errorMessage);
      } finally {
        setIsResponding(false);
      }
    },
    [disabled, executionProcessId, pendingStatus.approval_id, clear]
  );

  // Records the answer to the current question, then advances to the next one
  // or submits once every question in the batch has an answer.
  const answer = useCallback(
    async (selectedLabels: string[], freeText?: string) => {
      if (disabled || !questions || !current) return;
      if (!executionProcessId) {
        setError('Missing executionProcessId');
        return;
      }

      const next: QuestionAnswer[] = [
        ...answers,
        {
          header: current.header,
          selected: selectedLabels,
          free_text: freeText,
        },
      ];

      setSelected([]);
      if (next.length < questions.length) {
        setAnswers(next);
        clear();
        return;
      }

      setIsResponding(true);
      setError(null);

      try {
        await approvalsApi.respond(pendingStatus.approval_id, {
          execution_process_id: executionProcessId,
          status: { status: 'answered', answers: next },
        });
        setHasResponded(true);
        clear();
      } catch (e: unknown) {
        console.error('Answer respond failed:', e);
        setError(e instanceof Error ? e.message : 'Failed to send answer');
      } finally {
        setIsResponding(false);
      }
    },
    [
      disabled,
      questions,
      current,
      answers,
      executionProcessId,
      pendingStatus.approval_id,
      clear,
    ]
  );

  const handleApprove = useCallback(() => respond(true), [respond]);
  const handleStartDeny = useCallback(() => {
    if (disabled) return;
    setError(null);
    setIsEnteringReason(true);
  }, [disabled, setIsEnteringReason]);

  const handleCancelDeny = useCallback(() => {
    if (isResponding) return;
    clear();
  }, [isResponding, clear]);

  const handleSubmitDeny = useCallback(() => {
    const trimmed = denyReason.trim();
    if (current) {
      // For a question the typed text is the answer, not a denial reason.
      answer(selected, trimmed || undefined);
      return;
    }
    respond(false, trimmed || DEFAULT_DENIAL_REASON);
  }, [denyReason, respond, current, answer, selected]);

  const triggerDeny = useCallback(
    (event?: KeyboardEvent) => {
      if (!isEnteringReason || disabled || hasResponded) return;
      event?.preventDefault();
      handleSubmitDeny();
    },
    [isEnteringReason, disabled, hasResponded, handleSubmitDeny]
  );

  useKeyApproveRequest(handleApprove, {
    scope: Scope.APPROVALS,
    when: () => shouldEnableApprovalsScope && !isEnteringReason,
    preventDefault: true,
  });

  useKeyDenyApproval(triggerDeny, {
    scope: Scope.APPROVALS,
    when: () => shouldEnableApprovalsScope && !hasResponded,
    enableOnFormTags: ['textarea', 'TEXTAREA'],
    preventDefault: true,
  });

  return (
    <div className="relative mt-3">
      <div className="overflow-hidden">
        {children}

        <div className="bg-background px-2 py-1.5 text-xs sm:text-sm">
          <TooltipProvider>
            <div className="flex items-center justify-between gap-1.5 pl-4">
              <div className="flex items-center gap-1.5">
                {!isEnteringReason && (
                  <span className="text-muted-foreground">
                    {current
                      ? `${
                          questions && questions.length > 1
                            ? `${current.header} (${answers.length + 1}/${questions.length}) - `
                            : ''
                        }${
                          current.multi_select
                            ? 'select all that apply:'
                            : 'your answer:'
                        }`
                      : 'Would you like to approve this?'}
                  </span>
                )}
              </div>
              {!isEnteringReason &&
                (current ? (
                  <div className="flex flex-wrap items-center justify-end gap-1.5">
                    {current.options.map((option, i) => (
                      <Button
                        key={option.label}
                        size="sm"
                        variant={
                          current.multi_select &&
                          selected.includes(option.label)
                            ? 'default'
                            : 'outline'
                        }
                        disabled={disabled}
                        onClick={() => {
                          if (current.multi_select) {
                            setSelected((prev) =>
                              prev.includes(option.label)
                                ? prev.filter((l) => l !== option.label)
                                : [...prev, option.label]
                            );
                          } else {
                            answer([option.label]);
                          }
                        }}
                      >
                        {i + 1}. {option.label}
                      </Button>
                    ))}
                    {current.multi_select && (
                      <Button
                        size="sm"
                        disabled={disabled || selected.length === 0}
                        onClick={() => answer(selected)}
                      >
                        Submit
                      </Button>
                    )}
                    <Button
                      size="sm"
                      variant="ghost"
                      disabled={disabled}
                      onClick={handleStartDeny}
                    >
                      Other…
                    </Button>
                  </div>
                ) : (
                  <ActionButtons
                    disabled={disabled}
                    isResponding={isResponding}
                    onApprove={handleApprove}
                    onStartDeny={handleStartDeny}
                  />
                ))}
            </div>

            {error && (
              <div
                className="mt-1 text-xs text-red-600"
                role="alert"
                aria-live="polite"
              >
                {error}
              </div>
            )}

            {isEnteringReason && !hasResponded && (
              <DenyReasonForm
                isResponding={isResponding}
                value={denyReason}
                onChange={setDenyReason}
                onCancel={handleCancelDeny}
                onSubmit={handleSubmitDeny}
                projectId={projectId}
                isQuestion={current != null}
              />
            )}
          </TooltipProvider>
        </div>
      </div>
    </div>
  );
};

export default PendingApprovalEntry;
