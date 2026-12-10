// backgroundProcesses.ts - turn the command lines of processes an agent left
// running into something short enough to show next to the follow-up box.

const SHELL_PREFIX = /^(?:\S*\/)?(?:ba|z)?sh\s+-c\s+/;

/**
 * Pull the user-visible command out of a coding agent's shell wrapper.
 *
 * Claude Code runs every Bash tool call as
 * `bash -c source <snapshot> … && eval '<command>' < /dev/null && pwd -P >| …`,
 * with single quotes inside `<command>` written as `'"'"'`. Everything around
 * the `eval` is boilerplate the user never typed.
 */
export function extractAgentCommand(commandLine: string): string {
  const start = commandLine.indexOf("eval '");
  if (start >= 0) {
    let i = start + "eval '".length;
    let out = '';
    while (i < commandLine.length) {
      const quote = commandLine.indexOf("'", i);
      if (quote < 0) {
        out += commandLine.slice(i);
        break;
      }
      out += commandLine.slice(i, quote);
      if (commandLine.startsWith(`'"'"'`, quote)) {
        out += "'";
        i = quote + 5;
      } else {
        break;
      }
    }
    if (out.trim()) return out.trim();
  }
  return commandLine.replace(SHELL_PREFIX, '').trim();
}

/** A one-line label for a process, at most `max` characters long. */
export function backgroundProcessLabel(commandLine: string, max = 80): string {
  const command = extractAgentCommand(commandLine).replace(/\s+/g, ' ');
  return command.length > max ? `${command.slice(0, max - 1)}…` : command;
}
