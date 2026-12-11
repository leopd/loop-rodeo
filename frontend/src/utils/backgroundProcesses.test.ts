import { describe, expect, it } from 'vitest';
import {
  extractAgentCommand,
  formatRunningFor,
  longestRunningMs,
  runningForMs,
} from './backgroundProcesses';

// As `ps -o args` reports a Claude Code Bash tool call (spaces collapsed).
const claudeCall = (command: string) =>
  `/bin/bash -c source /home/u/.claude/shell-snapshots/snapshot-bash-1-x.sh 2>/dev/null || true && shopt -u extglob 2>/dev/null || true && eval '${command}' < /dev/null && pwd -P >| /tmp/claude-b449-cwd`;

describe('extractAgentCommand', () => {
  it("strips Claude Code's shell wrapper", () => {
    expect(
      extractAgentCommand(claudeCall('make e2e > /tmp/e2e.log 2>&1'))
    ).toBe('make e2e > /tmp/e2e.log 2>&1');
  });

  it('restores single quotes escaped inside the eval', () => {
    const escaped = `grep -q '"'"'test result'"'"' log; sleep 5`;
    expect(extractAgentCommand(claudeCall(escaped))).toBe(
      "grep -q 'test result' log; sleep 5"
    );
  });

  it('drops a plain shell prefix', () => {
    expect(extractAgentCommand('/bin/sh -c npm run dev')).toBe('npm run dev');
    expect(extractAgentCommand('bash -c cargo test')).toBe('cargo test');
  });

  it('leaves anything else alone', () => {
    expect(extractAgentCommand('node server.js --port 3000')).toBe(
      'node server.js --port 3000'
    );
  });
});

describe('runningForMs', () => {
  const now = new Date('2026-12-10T12:00:00Z');

  it('measures from the start time', () => {
    expect(runningForMs('2026-12-10T09:00:00+00:00', now)).toBe(3 * 3600_000);
  });

  it('is unknown without a start time', () => {
    expect(runningForMs(null, now)).toBeNull();
    expect(runningForMs('not a date', now)).toBeNull();
  });

  it('never goes negative', () => {
    expect(runningForMs('2026-12-10T12:00:05Z', now)).toBe(0);
  });
});

describe('formatRunningFor', () => {
  it.each([
    [45_000, '45s'],
    [12 * 60_000, '12m'],
    [(3 * 60 + 12) * 60_000, '3h 12m'],
    [(52 * 60 + 30) * 60_000, '2d 4h'],
  ])('%i ms reads as %s', (ms, text) => {
    expect(formatRunningFor(ms)).toBe(text);
  });
});

describe('longestRunningMs', () => {
  const now = new Date('2026-12-10T12:00:00Z');

  it('picks the oldest process', () => {
    expect(
      longestRunningMs(
        [
          { started_at: '2026-12-10T11:00:00Z' },
          { started_at: null },
          { started_at: '2026-12-08T12:00:00Z' },
        ],
        now
      )
    ).toBe(48 * 3600_000);
  });

  it('is unknown when no start time is', () => {
    expect(longestRunningMs([{ started_at: null }], now)).toBeNull();
  });
});
