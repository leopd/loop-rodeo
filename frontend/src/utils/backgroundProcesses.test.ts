import { describe, expect, it } from 'vitest';
import {
  backgroundProcessLabel,
  extractAgentCommand,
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

describe('backgroundProcessLabel', () => {
  it('truncates long commands', () => {
    const label = backgroundProcessLabel('x'.repeat(200), 20);
    expect(label).toHaveLength(20);
    expect(label.endsWith('…')).toBe(true);
  });

  it('keeps short commands whole', () => {
    expect(backgroundProcessLabel(claudeCall('sleep 45'))).toBe('sleep 45');
  });
});
