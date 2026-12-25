import { useState, type ReactNode } from 'react';
import { cn } from '@/lib/utils';

const stop = (e: React.SyntheticEvent) => e.stopPropagation();

/**
 * Wraps read-only content with actions that sit over its top corner.
 *
 * With a mouse they appear while the content is hovered. A touch screen has
 * no hover, so there a tap on the content shows them and another tap hides
 * them again; until shown they are not just transparent but out of reach, so
 * a tap on the corner of the text can't land on a button nobody can see.
 */
export function TapRevealActions({
  actions,
  children,
}: {
  actions: ReactNode;
  children: ReactNode;
}) {
  const [revealed, setRevealed] = useState(false);

  return (
    <div
      className="relative group"
      onClick={() => setRevealed((shown) => !shown)}
    >
      <div className="sticky top-0 right-2 z-10 pointer-events-none h-0">
        <div
          data-testid="tap-reveal-actions"
          data-revealed={revealed}
          onClick={stop}
          className={cn(
            'flex justify-end gap-1 opacity-0 group-hover:opacity-100 transition-opacity duration-150',
            revealed ? 'touch:opacity-100' : 'touch:invisible'
          )}
        >
          {actions}
        </div>
      </div>
      {children}
    </div>
  );
}
