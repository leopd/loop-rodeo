import { ChatMarkdown } from './ChatMarkdown';
import { ChatEntryContainer } from './ChatEntryContainer';
import { ToolStatus, QuestionOption } from 'shared/types';
import { cn } from '@/lib/utils';

interface ChatQuestionCardProps {
  header: string;
  question: string;
  options: QuestionOption[];
  multiSelect: boolean;
  expanded?: boolean;
  onToggle?: () => void;
  className?: string;
  workspaceId?: string;
  status: ToolStatus;
}

/**
 * Renders a question an agent asked the user. The options are shown here for
 * context; answering happens in the chat box, which is always on screen even
 * when the conversation is scrolled away from this card.
 */
export function ChatQuestionCard({
  header,
  question,
  options,
  multiSelect,
  expanded = false,
  onToggle,
  className,
  workspaceId,
  status,
}: ChatQuestionCardProps) {
  const answer = status.status === 'answered' ? status.answer : null;
  const isPending = status.status === 'pending_approval';

  return (
    <ChatEntryContainer
      variant="plan"
      title={header}
      expanded={expanded}
      onToggle={onToggle}
      className={className}
      status={status}
    >
      <ChatMarkdown content={question} workspaceId={workspaceId} />

      {options.length > 0 && (
        <ol className="mt-2 space-y-1.5">
          {options.map((option, i) => {
            const isChosen = answer?.includes(option.label) ?? false;
            return (
              <li
                key={option.label}
                className={cn(
                  'flex gap-2 text-sm',
                  answer && !isChosen && 'opacity-50'
                )}
              >
                <span className="text-secondary tabular-nums">{i + 1}</span>
                <span>
                  <span className={cn('font-medium', isChosen && 'text-brand')}>
                    {option.label}
                  </span>
                  {option.description && (
                    <span className="text-secondary">
                      {' '}
                      — {option.description}
                    </span>
                  )}
                </span>
              </li>
            );
          })}
        </ol>
      )}

      {isPending && multiSelect && (
        <p className="mt-2 text-xs text-secondary">Select all that apply.</p>
      )}

      {answer && (
        <p className="mt-2 text-sm">
          <span className="text-secondary">Your answer: </span>
          {answer}
        </p>
      )}

      {status.status === 'timed_out' && (
        <p className="mt-2 text-sm text-secondary">
          This question timed out without an answer.
        </p>
      )}
    </ChatEntryContainer>
  );
}
