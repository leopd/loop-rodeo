import { ChatMarkdown } from './ChatMarkdown';
import { ChatEntryContainer } from './ChatEntryContainer';
import { ToolStatus, QuestionSpec } from 'shared/types';
import { cn } from '@/lib/utils';

interface ChatQuestionCardProps {
  questions: QuestionSpec[];
  expanded?: boolean;
  onToggle?: () => void;
  className?: string;
  workspaceId?: string;
  status: ToolStatus;
}

/**
 * Renders the question(s) an agent asked the user. Options are shown here for
 * context; answering happens in the chat box, which is always on screen even
 * when the conversation is scrolled away from this card.
 */
export function ChatQuestionCard({
  questions,
  expanded = false,
  onToggle,
  className,
  workspaceId,
  status,
}: ChatQuestionCardProps) {
  const answer = status.status === 'answered' ? status.answer : null;
  const isPending = status.status === 'pending_approval';

  // A single question uses its header as the card title; a batch gets a count,
  // since no one header describes the whole set.
  const title =
    questions.length === 1
      ? questions[0].header
      : `${questions.length} questions`;

  return (
    <ChatEntryContainer
      variant="plan"
      title={title}
      expanded={expanded}
      onToggle={onToggle}
      className={className}
      status={status}
    >
      <div className="space-y-3">
        {questions.map((q, qi) => {
          return (
            <div
              key={`${q.header}-${qi}`}
              className={cn(
                questions.length > 1 && 'border-l-2 border-border pl-2'
              )}
            >
              {questions.length > 1 && (
                <p className="text-low font-medium">{q.header}</p>
              )}
              <ChatMarkdown content={q.question} workspaceId={workspaceId} />

              {q.options.length > 0 && (
                <ol className="mt-1.5 space-y-1">
                  {q.options.map((option, i) => (
                    <li key={option.label} className="flex gap-2 text-sm">
                      <span className="text-low tabular-nums">{i + 1}</span>
                      <span>
                        <span className="font-medium">{option.label}</span>
                        {option.description && (
                          <span className="text-low">
                            {' '}
                            — {option.description}
                          </span>
                        )}
                      </span>
                    </li>
                  ))}
                </ol>
              )}

              {isPending && q.multi_select && (
                <p className="mt-1 text-xs text-low">Select all that apply.</p>
              )}
            </div>
          );
        })}
      </div>

      {answer && (
        <p className="mt-2 text-sm">
          <span className="text-low">Your answer: </span>
          {answer}
        </p>
      )}

      {status.status === 'timed_out' && (
        <p className="mt-2 text-sm text-low">
          {questions.length > 1 ? 'These questions' : 'This question'} timed out
          without an answer.
        </p>
      )}
    </ChatEntryContainer>
  );
}
