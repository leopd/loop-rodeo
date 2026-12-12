import { useMemo } from 'react';
import { cn } from '@/lib/utils';
import { parseInlineMarkdown } from '@/utils/inlineMarkdown';

// Links sit inside a clickable, draggable card: following one must neither
// open the task nor pick the card up.
const stop = (e: React.SyntheticEvent) => e.stopPropagation();

interface StatusSummaryProps {
  text: string;
  className?: string;
}

/** The agent's markdown status note, rendered inline. */
export function StatusSummary({ text, className }: StatusSummaryProps) {
  const tokens = useMemo(() => parseInlineMarkdown(text), [text]);

  return (
    <p className={cn('whitespace-pre-line break-words', className)}>
      {tokens.map((token, i) => {
        switch (token.type) {
          case 'text':
            return token.text;
          case 'bold':
            return <strong key={i}>{token.text}</strong>;
          case 'italic':
            return <em key={i}>{token.text}</em>;
          case 'code':
            return (
              <code key={i} className="font-mono text-[0.9em]">
                {token.text}
              </code>
            );
          case 'link':
            return (
              <a
                key={i}
                href={token.href}
                target="_blank"
                rel="noopener noreferrer"
                className="underline underline-offset-2 hover:text-foreground"
                onClick={stop}
                onPointerDown={stop}
                onMouseDown={stop}
              >
                {token.text}
              </a>
            );
        }
      })}
    </p>
  );
}
