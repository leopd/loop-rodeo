function isSlashCommandPrompt(prompt: string): boolean {
  const trimmed = prompt.trimStart();
  if (!trimmed.startsWith('/')) return false;

  const match = /^\/([^\s/]+)(?:\s|$)/.exec(trimmed);
  if (!match) return false;

  return true;
}

export function buildAgentPrompt(
  rawUserMessage: string,
  contextParts: (string | null | undefined)[]
) {
  const trimmed = rawUserMessage.trim();
  const isSlashCommand = !!trimmed && isSlashCommandPrompt(trimmed);

  const parts = isSlashCommand
    ? [trimmed]
    : [...contextParts, rawUserMessage].filter(Boolean);

  return {
    prompt: parts.join('\n\n'),
    isSlashCommand,
  };
}

/**
 * The prompt for a message queued behind the running agent, or null if there
 * is nothing to queue.
 *
 * Conflict-resolution instructions are deliberately left out: they describe
 * the conflicts as they are now, while the queued message runs after the
 * current run, which is usually the agent resolving those very conflicts.
 * Prepending them would send the agent back to a resolved rebase and bury
 * what the user actually asked for. If conflicts remain once the run
 * finishes, the conflict banner offers to resolve them again.
 */
export function buildQueuedPrompt(
  rawUserMessage: string,
  context: { clickedMarkdown?: string | null; reviewMarkdown?: string | null }
): string | null {
  const contextParts = [context.clickedMarkdown, context.reviewMarkdown];
  if (!rawUserMessage.trim() && !contextParts.some(Boolean)) return null;
  return buildAgentPrompt(rawUserMessage, contextParts).prompt;
}
