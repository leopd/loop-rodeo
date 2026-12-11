// backgroundProcesses.ts - describe the processes an agent left running: the
// command it actually ran, and how long it has been going.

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

/**
 * How long a process has been running, or null if its start time is unknown
 * (or claims to be in the future, which clock skew can produce).
 */
export function runningForMs(
  startedAt: string | null,
  now: Date
): number | null {
  if (!startedAt) return null;
  const started = Date.parse(startedAt);
  if (Number.isNaN(started)) return null;
  return Math.max(0, now.getTime() - started);
}

/** "45s", "12m", "3h 12m", "2d 4h": coarse enough to read at a glance. */
export function formatRunningFor(ms: number): string {
  const s = Math.floor(ms / 1000);
  if (s < 60) return `${s}s`;
  const m = Math.floor(s / 60);
  if (m < 60) return `${m}m`;
  const h = Math.floor(m / 60);
  if (h < 24) return `${h}h ${m % 60}m`;
  return `${Math.floor(h / 24)}d ${h % 24}h`;
}

/** The longest any of `processes` has been running, if any start is known. */
export function longestRunningMs(
  processes: { started_at: string | null }[],
  now: Date
): number | null {
  const times = processes
    .map((p) => runningForMs(p.started_at, now))
    .filter((t): t is number => t !== null);
  return times.length ? Math.max(...times) : null;
}
