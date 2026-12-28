// Pure pieces of `SlashCommandTypeaheadPlugin`: detecting a leading `/query`
// and ranking the agent's commands against it.
import type { SlashCommandDescription } from 'shared/types';

/**
 * Match a `/` that starts the text (after optional whitespace), followed by
 * any non-whitespace, non-slash characters up to the end of `text` (the text
 * before the cursor).
 */
export function matchSlashCommandTrigger(text: string) {
  const match = /^(\s*)\/([^\s/]*)$/.exec(text);
  if (!match) return null;

  const slashOffset = match[1].length;
  return {
    leadOffset: slashOffset,
    matchingString: match[2],
    replaceableString: match[0].slice(slashOffset),
  };
}

/** Commands whose name starts with `query` first, then those containing it. */
export function filterSlashCommands(
  all: SlashCommandDescription[],
  query: string
): SlashCommandDescription[] {
  const q = query.trim().toLowerCase();
  if (!q) return all;

  const startsWith = all.filter((c) => c.name.toLowerCase().startsWith(q));
  const includes = all.filter(
    (c) => !startsWith.includes(c) && c.name.toLowerCase().includes(q)
  );
  return [...startsWith, ...includes];
}
