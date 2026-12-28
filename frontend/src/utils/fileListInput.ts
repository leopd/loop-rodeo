// Text handling for `MultiFileSearchTextarea`: a free-text list of file paths
// separated by commas or newlines, where the entry under the cursor is the
// search query and picking a result replaces it.

export interface FileListToken {
  /** The entry under the cursor, trimmed. */
  token: string;
  /** Index just after the separator before the cursor (0 if none). */
  start: number;
  /** Index of the separator after the cursor (text length if none). */
  end: number;
}

/** Find the comma/newline-separated entry containing `cursorPosition`. */
export function findFileListToken(
  text: string,
  cursorPosition: number
): FileListToken {
  const textBefore = text.slice(0, cursorPosition);
  const textAfter = text.slice(cursorPosition);

  // Find the last separator (comma or newline) before cursor
  const lastSeparatorIndex = Math.max(
    textBefore.lastIndexOf(','),
    textBefore.lastIndexOf('\n')
  );

  // Find the next separator after cursor
  const nextSeparatorIndex = Math.min(
    textAfter.indexOf(',') === -1
      ? Infinity
      : textAfter.indexOf(',') + cursorPosition,
    textAfter.indexOf('\n') === -1
      ? Infinity
      : textAfter.indexOf('\n') + cursorPosition
  );

  const start = lastSeparatorIndex + 1;
  const end =
    nextSeparatorIndex === Infinity ? text.length : nextSeparatorIndex;
  const token = text.slice(start, end).trim();

  return { token, start, end };
}

/**
 * Replace the entry spanning `[start, end)` with `path`, adding a ", "
 * separator when the entry is last or the text after it does not already
 * start with one. Returns the new text and where the cursor should go.
 */
export function insertFileListPath(
  value: string,
  start: number,
  end: number,
  path: string
): { value: string; cursor: number } {
  const before = value.slice(0, start);
  const after = value.slice(end);

  // Smart comma handling - add ", " if not at end and next char isn't comma/newline
  let insertion = path;
  const trimmedAfter = after.trimStart();
  const needsComma =
    trimmedAfter.length > 0 &&
    !trimmedAfter.startsWith(',') &&
    !trimmedAfter.startsWith('\n');

  if (needsComma || trimmedAfter.length === 0) {
    insertion += ', ';
  }

  const newValue =
    before.trimEnd() + (before.trimEnd() ? ' ' : '') + insertion + after;
  const cursor = start + (before.trimEnd() ? 1 : 0) + insertion.length;

  return { value: newValue, cursor };
}
