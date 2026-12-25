import { type ClassValue, clsx } from 'clsx';
import { extendTailwindMerge } from 'tailwind-merge';

/**
 * tailwind-merge, taught this app's own theme names (src/styles/legacy and
 * src/styles/new). Without them it files `text-cta` and `border-base` under
 * colours and `bg-diagonal-lines` under background colours, and drops them
 * next to a real colour; and it never merges `p-half` with `p-base`.
 */
const twMerge = extendTailwindMerge({
  extend: {
    theme: {
      text: ['cta'],
      spacing: [
        'half',
        'base',
        'plusfifty',
        'double',
        'cta',
        'dot',
        'icon-2xs',
        'icon-xs',
        'icon-sm',
        'icon-base',
        'icon-lg',
        'icon-xl',
      ],
      container: ['chat'],
    },
    classGroups: {
      'border-w': [{ border: ['base', 'half'] }],
      'bg-image': [{ bg: ['diagonal-lines'] }],
    },
  },
  override: {
    conflictingClassGroups: {
      // tailwind-merge drops `leading-*` before a later `text-*`, because a
      // font size can carry a line height (`text-sm/6`). Nothing here uses
      // that form, and in the CSS a `leading-*` class wins over `text-*`
      // whatever the order, so dropping it would change the line height.
      'font-size': [],
    },
  },
});

/**
 * Joins class names; where two set the same thing, the later one wins
 * (`cn('flex-col', className)` lets the caller pass `flex-row`). Without the
 * merge, the winner would be whichever Tailwind happens to emit last.
 */
export function cn(...inputs: ClassValue[]) {
  return twMerge(clsx(inputs));
}

export function formatFileSize(bytes: bigint | null | undefined): string {
  if (!bytes) return '';
  const num = Number(bytes);
  if (num < 1024) return `${num} B`;
  if (num < 1024 * 1024) return `${(num / 1024).toFixed(1)} KB`;
  return `${(num / (1024 * 1024)).toFixed(1)} MB`;
}
