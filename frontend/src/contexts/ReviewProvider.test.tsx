import { afterEach, describe, expect, it } from 'vitest';
import { act, cleanup, renderHook } from '@testing-library/react';
import type { ReactNode } from 'react';
import { DiffSide } from '@/types/diff';
import {
  ReviewProvider,
  useReview,
  useReviewOptional,
  type ReviewComment,
} from './ReviewProvider';

afterEach(cleanup);

let attemptId = 'a1';
function setup() {
  attemptId = 'a1';
  return renderHook(() => useReview(), {
    wrapper: ({ children }: { children: ReactNode }) => (
      <ReviewProvider attemptId={attemptId}>{children}</ReviewProvider>
    ),
  });
}

const comment = (
  overrides: Partial<Omit<ReviewComment, 'id'>> = {}
): Omit<ReviewComment, 'id'> => ({
  filePath: 'src/a.ts',
  lineNumber: 3,
  side: DiffSide.New,
  text: 'rename this',
  ...overrides,
});

describe('ReviewProvider', () => {
  it('adds, edits and deletes comments', () => {
    const { result } = setup();
    act(() => {
      result.current.addComment(comment({ text: 'one' }));
      result.current.addComment(comment({ text: 'two' }));
    });
    const [one, two] = result.current.comments;
    expect(one.id).not.toBe(two.id);

    act(() => result.current.updateComment(one.id, 'ONE'));
    expect(result.current.comments.map((c) => c.text)).toEqual(['ONE', 'two']);

    act(() => result.current.deleteComment(two.id));
    expect(result.current.comments.map((c) => c.text)).toEqual(['ONE']);
  });

  it('keeps drafts by key, and clears them with the comments', () => {
    const { result } = setup();
    const draft = {
      filePath: 'a',
      side: DiffSide.Old,
      lineNumber: 1,
      text: 'x',
    };
    act(() => {
      result.current.setDraft('a:1', draft);
      result.current.setDraft('b:2', { ...draft, lineNumber: 2 });
    });
    act(() => result.current.setDraft('a:1', null));
    expect(Object.keys(result.current.drafts)).toEqual(['b:2']);

    act(() => {
      result.current.addComment(comment());
      result.current.clearComments();
    });
    expect(result.current.comments).toEqual([]);
    expect(result.current.drafts).toEqual({});
  });

  it('starts over when the attempt changes', () => {
    const { result, rerender } = setup();
    act(() => result.current.addComment(comment()));
    rerender();
    expect(result.current.comments).toHaveLength(1);

    attemptId = 'a2';
    rerender();
    expect(result.current.comments).toEqual([]);
  });

  it('renders comments as Markdown for the agent', () => {
    const { result } = setup();
    expect(result.current.generateReviewMarkdown()).toBe('');

    act(() => {
      result.current.addComment(
        comment({
          text: '  see src/utils/x.ts and ./b.js  ',
          codeLine: 'const a = 1;',
        })
      );
      result.current.addComment(
        comment({ filePath: 'b.ts', lineNumber: 9, codeLine: 'x = `t`' })
      );
      result.current.addComment(comment({ filePath: 'c.ts', lineNumber: 1 }));
    });

    expect(result.current.generateReviewMarkdown()).toBe(
      [
        '## Review Comments (3)',
        '',
        '**src/a.ts** (Line 3)',
        '`const a = 1;`',
        '',
        '> see `src/utils/x.ts` and `./b.js`',
        '',
        '**b.ts** (Line 9)',
        // A code line containing a backtick is fenced instead.
        '```',
        'x = `t`',
        '```',
        '',
        '> rename this',
        '',
        '**c.ts** (Line 1)',
        '',
        '> rename this',
        '',
      ].join('\n')
    );
  });

  it('useReview throws outside the provider; useReviewOptional is null', () => {
    expect(() => renderHook(() => useReview())).toThrow(
      /within a ReviewProvider/
    );
    expect(renderHook(() => useReviewOptional()).result.current).toBeNull();
  });
});
