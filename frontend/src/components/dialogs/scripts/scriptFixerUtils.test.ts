import { describe, expect, it } from 'vitest';
import type { ExecutionProcess, Repo } from 'shared/types';
import { ExecutionProcessStatus } from 'shared/types';
import {
  latestScriptProcess,
  scriptFromRepo,
  scriptRunStatus,
  scriptUpdate,
} from './scriptFixerUtils';

const repo = {
  setup_script: 'npm ci',
  cleanup_script: null,
  archive_script: 'tar czf out.tgz .',
  dev_server_script: 'npm run dev',
} as Repo;

const proc = (overrides: Partial<ExecutionProcess>): ExecutionProcess =>
  ({
    id: 'p',
    session_id: 's',
    run_reason: 'setupscript',
    status: ExecutionProcessStatus.completed,
    exit_code: 0n,
    dropped: false,
    created_at: '2026-01-01T00:00:00Z',
    ...overrides,
  }) as ExecutionProcess;

describe('scriptFromRepo', () => {
  it('reads the field for each script type, empty when unset', () => {
    expect(scriptFromRepo(repo, 'setup')).toBe('npm ci');
    expect(scriptFromRepo(repo, 'cleanup')).toBe('');
    expect(scriptFromRepo(repo, 'archive')).toBe('tar czf out.tgz .');
    expect(scriptFromRepo(repo, 'dev_server')).toBe('npm run dev');
  });
});

describe('scriptUpdate', () => {
  it('sends only the edited field', () => {
    expect(scriptUpdate('setup', 'a')).toEqual({ setup_script: 'a' });
    expect(scriptUpdate('cleanup', 'b')).toEqual({ cleanup_script: 'b' });
    expect(scriptUpdate('archive', 'c')).toEqual({ archive_script: 'c' });
    expect(scriptUpdate('dev_server', 'd')).toEqual({ dev_server_script: 'd' });
  });

  it('trims the script and clears it when blank', () => {
    expect(scriptUpdate('setup', '  npm ci \n')).toEqual({
      setup_script: 'npm ci',
    });
    expect(scriptUpdate('dev_server', ' \n ')).toEqual({
      dev_server_script: null,
    });
  });
});

describe('latestScriptProcess', () => {
  it('picks the newest run of this script, skipping dropped ones and other kinds', () => {
    const processes = [
      proc({ id: 'old', created_at: '2026-01-01T00:00:00Z' }),
      proc({ id: 'new', created_at: '2026-01-03T00:00:00Z' }),
      proc({
        id: 'dropped',
        created_at: '2026-01-04T00:00:00Z',
        dropped: true,
      }),
      proc({
        id: 'agent',
        run_reason: 'codingagent',
        created_at: '2026-01-05T00:00:00Z',
      }),
      proc({
        id: 'dev',
        run_reason: 'devserver',
        created_at: '2026-01-02T00:00:00Z',
      }),
    ];
    expect(latestScriptProcess(processes, 'setup')?.id).toBe('new');
    expect(latestScriptProcess(processes, 'dev_server')?.id).toBe('dev');
    expect(latestScriptProcess(processes, 'cleanup')).toBeUndefined();
  });

  it('maps each script type to its run reason', () => {
    const processes = [
      proc({ id: 'c', run_reason: 'cleanupscript' }),
      proc({ id: 'a', run_reason: 'archivescript' }),
    ];
    expect(latestScriptProcess(processes, 'cleanup')?.id).toBe('c');
    expect(latestScriptProcess(processes, 'archive')?.id).toBe('a');
  });
});

describe('scriptRunStatus', () => {
  it('is null with no run', () => {
    expect(scriptRunStatus(undefined)).toBeNull();
  });

  it('reports running, killed and failed as such', () => {
    expect(
      scriptRunStatus(proc({ status: ExecutionProcessStatus.running }))
    ).toBe('running');
    expect(
      scriptRunStatus(proc({ status: ExecutionProcessStatus.killed }))
    ).toBe('killed');
    expect(
      scriptRunStatus(
        proc({ status: ExecutionProcessStatus.failed, exit_code: null })
      )
    ).toBe('failed');
  });

  it('counts a completed run as failed only on a non-zero exit code', () => {
    expect(scriptRunStatus(proc({ exit_code: 0n }))).toBe('success');
    expect(scriptRunStatus(proc({ exit_code: null }))).toBe('success');
    expect(scriptRunStatus(proc({ exit_code: 2n }))).toBe('failed');
  });
});
