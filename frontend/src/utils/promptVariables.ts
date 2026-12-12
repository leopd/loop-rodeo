import { PROMPT_VARIABLES } from 'shared/types';

const KNOWN = new Set(PROMPT_VARIABLES.map((v) => v.name));

/** `{{ name }}`, matching how the backend reads placeholders. */
const PLACEHOLDER = /\{\{([^{}]*?)\}\}/g;

/**
 * Placeholder names in `text` that are not variables, in order of first use.
 * The backend leaves these as written, so they reach the agent verbatim.
 */
export function findUnknownVariables(text: string): string[] {
  const unknown: string[] = [];
  for (const [, raw] of text.matchAll(PLACEHOLDER)) {
    const name = raw.trim();
    if (!KNOWN.has(name) && !unknown.includes(name)) unknown.push(name);
  }
  return unknown;
}

export function placeholder(name: string): string {
  return `{{${name}}}`;
}

/**
 * Replace the selection `[start, end)` of `text` with `insertion`, returning
 * the new text and where the cursor should go: just after the insertion.
 */
export function insertAtSelection(
  text: string,
  start: number,
  end: number,
  insertion: string
): { text: string; cursor: number } {
  return {
    text: text.slice(0, start) + insertion + text.slice(end),
    cursor: start + insertion.length,
  };
}
