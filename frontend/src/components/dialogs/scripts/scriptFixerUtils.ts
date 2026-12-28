import type { ExecutionProcess, Repo, UpdateRepo } from 'shared/types';

export type ScriptType = 'setup' | 'cleanup' | 'dev_server' | 'archive';

const RUN_REASON: Record<ScriptType, ExecutionProcess['run_reason']> = {
  setup: 'setupscript',
  cleanup: 'cleanupscript',
  archive: 'archivescript',
  dev_server: 'devserver',
};

/** The repo's current script of this type, or '' when it has none. */
export function scriptFromRepo(repo: Repo, scriptType: ScriptType): string {
  switch (scriptType) {
    case 'setup':
      return repo.setup_script ?? '';
    case 'cleanup':
      return repo.cleanup_script ?? '';
    case 'archive':
      return repo.archive_script ?? '';
    default:
      return repo.dev_server_script ?? '';
  }
}

/**
 * The update to send for an edited script: only the one field, so the
 * backend keeps the others. A blank script clears it (null).
 */
export function scriptUpdate(
  scriptType: ScriptType,
  script: string
): Partial<UpdateRepo> {
  const value = script.trim() || null;
  switch (scriptType) {
    case 'setup':
      return { setup_script: value };
    case 'cleanup':
      return { cleanup_script: value };
    case 'archive':
      return { archive_script: value };
    default:
      return { dev_server_script: value };
  }
}

/** The newest, non-dropped run of this script among `processes`. */
export function latestScriptProcess(
  processes: ExecutionProcess[],
  scriptType: ScriptType
): ExecutionProcess | undefined {
  const runReason = RUN_REASON[scriptType];
  return processes
    .filter((p) => p.run_reason === runReason && !p.dropped)
    .sort(
      (a, b) =>
        new Date(b.created_at as unknown as string).getTime() -
        new Date(a.created_at as unknown as string).getTime()
    )[0];
}

export type ScriptRunStatus = 'running' | 'success' | 'failed' | 'killed';

/**
 * How a script run ended, for the status badge. A completed run with a
 * non-zero exit code counts as failed; a missing exit code counts as zero.
 */
export function scriptRunStatus(
  process: ExecutionProcess | undefined
): ScriptRunStatus | null {
  if (!process) return null;
  const exitCode = process.exit_code;
  // exit_code can be null, number, or BigInt - convert to Number for comparison
  const isExitCodeZero = exitCode == null || Number(exitCode) === 0;
  switch (process.status) {
    case 'running':
      return 'running';
    case 'completed':
      return isExitCodeZero ? 'success' : 'failed';
    case 'failed':
      return 'failed';
    case 'killed':
      return 'killed';
    default:
      return null;
  }
}
