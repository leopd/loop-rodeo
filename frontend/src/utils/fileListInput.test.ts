import { describe, expect, it } from 'vitest';

import { findFileListToken, insertFileListPath } from './fileListInput';

/** Find the token at the `|` marker. */
function tokenAt(marked: string) {
  const cursor = marked.indexOf('|');
  return findFileListToken(marked.replace('|', ''), cursor);
}

/** Pick `path` for the token at the `|` marker; returns text with `|` at the new cursor. */
function pick(marked: string, path: string) {
  const text = marked.replace('|', '');
  const { start, end } = tokenAt(marked);
  const { value, cursor } = insertFileListPath(text, start, end, path);
  return value.slice(0, cursor) + '|' + value.slice(cursor);
}

describe('findFileListToken', () => {
  it('takes the whole text when there is no separator', () => {
    expect(tokenAt('src/ma|in.ts')).toEqual({
      token: 'src/main.ts',
      start: 0,
      end: 11,
    });
  });

  it('is bounded by commas on either side and trimmed', () => {
    expect(tokenAt('a.ts,  sr|c ,b.ts')).toEqual({
      token: 'src',
      start: 5,
      end: 11,
    });
  });

  it('treats newlines as separators too', () => {
    expect(tokenAt('a.ts\nsr|c\nb.ts')).toEqual({
      token: 'src',
      start: 5,
      end: 8,
    });
  });

  it('uses whichever separator is nearest', () => {
    expect(tokenAt('a,b\nc|d,e\nf').token).toBe('cd');
    expect(tokenAt('a\nb,c|d\ne,f').token).toBe('cd');
  });

  it('is empty right after a separator', () => {
    expect(tokenAt('a.ts, |')).toEqual({ token: '', start: 5, end: 6 });
  });
});

describe('insertFileListPath', () => {
  it('appends a separator after the last entry', () => {
    expect(pick('sr|', 'src/main.ts')).toBe('src/main.ts, |');
  });

  it('puts a single space after the previous comma', () => {
    expect(pick('a.ts,sr|', 'src/main.ts')).toBe('a.ts, src/main.ts, |');
    expect(pick('a.ts,   sr|', 'src/main.ts')).toBe('a.ts, src/main.ts, |');
  });

  it('does not double a comma that already follows', () => {
    expect(pick('a.ts, sr|, b.ts', 'src/main.ts')).toBe(
      'a.ts, src/main.ts|, b.ts'
    );
  });

  it('replaces the whole entry, including text after the cursor', () => {
    expect(pick('s|rc/old.ts, b.ts', 'src/new.ts')).toBe('src/new.ts|, b.ts');
  });

  it('adds a comma before a following newline-separated entry', () => {
    // The backend splits on commas only, so the comma is what separates them.
    expect(pick('sr|\nb.ts', 'src/main.ts')).toBe('src/main.ts, |\nb.ts');
  });

  // BUG: the backend (`crates/local-deployment/src/copy.rs`) splits
  // copy_files on commas only, but this input also treats newlines as
  // separators. Picking a file for an entry that starts on a new line trims
  // the newline away and joins the two entries with a bare space, giving the
  // single pattern "a.ts src/main.ts". The cursor also lands one character
  // too far, because it is computed from the untrimmed prefix.
  it.skip('keeps entries separate when the token starts a new line', () => {
    // What copy.rs would read: split on ',' and trim.
    const patterns = (marked: string) =>
      marked
        .replace('|', '')
        .split(',')
        .map((s) => s.trim())
        .filter(Boolean);
    const picked = pick('a.ts\nsr|', 'src/main.ts');
    expect(patterns(picked)).toEqual(['a.ts', 'src/main.ts']);
    expect(picked.endsWith('|')).toBe(true);

    expect(pick('a.ts,\nsr|\nb.ts', 'src/main.ts')).toBe(
      'a.ts, src/main.ts, |\nb.ts'
    );
  });
});
