import type {
  AttachedLooptag,
  LooptagEvent,
  LooptagScope,
  LooptagSummary,
  ModelProblem,
  Session,
} from 'shared/types';

/**
 * The card's main session: the newest one that isn't a looptag agent's. The
 * backend lists main sessions first, but don't rely on the order.
 */
export function pickMainSession(
  sessions: readonly Session[]
): Session | undefined {
  return sessions.find((s) => !s.looptag_name);
}

/** Looptag agents' sessions, newest first. */
export function looptagSessions(sessions: readonly Session[]): Session[] {
  return sessions
    .filter((s) => !!s.looptag_name)
    .sort(
      (a, b) =>
        new Date(b.created_at).getTime() - new Date(a.created_at).getTime()
    );
}

/** `user`, `project (app)` or `built-in`. */
export function scopeLabel(scope: LooptagScope): string {
  switch (scope.kind) {
    case 'user':
      return 'user';
    case 'project':
      return `project (${scope.repo})`;
    case 'builtin':
      return 'built-in';
  }
}

export type AttachOption = {
  /** The name to attach by: plain for a winner, qualified for a shadowed one. */
  name: string;
  summary: LooptagSummary;
};

/**
 * What can still be attached: each definition that isn't already attached,
 * by its plain name if it wins, by its qualified name if it is shadowed.
 * Definitions that don't parse are left out.
 */
export function attachOptions(
  available: readonly LooptagSummary[],
  attached: readonly AttachedLooptag[]
): AttachOption[] {
  const taken = new Set(attached.map((a) => a.name));
  return available
    .filter((s) => s.error === null)
    .map((summary) => ({
      name: summary.shadowed_by ? summary.qualified_name : summary.name,
      summary,
    }))
    .filter((o) => !taken.has(o.name));
}

/** A one-line explanation of a model problem, for the card. */
export function describeModelProblem(problem: ModelProblem): string {
  switch (problem.kind) {
    case 'unmapped':
      return `Model alias "${problem.alias}" is not mapped yet`;
    case 'broken':
      return `Model alias "${problem.alias}" points at a model that no longer exists`;
    case 'unknown_profile':
      return `Unknown model profile "${problem.profile}"`;
  }
}

function str(v: unknown): string | undefined {
  return typeof v === 'string' ? v : undefined;
}

function num(v: unknown): number | undefined {
  return typeof v === 'number' ? v : undefined;
}

/**
 * One line describing an event in the card's looptag record. Plain English:
 * the record is a technical log, like the conversation's tool calls.
 */
export function describeEvent(event: LooptagEvent): string {
  const d = event.detail as Record<string, unknown>;
  const name = event.looptag_name ?? '';
  const by = event.actor_session_id ? 'an agent' : 'the operator';
  switch (event.kind) {
    case 'attached':
      return `${name} attached by ${str(d.by_looptag) ? `looptag ${str(d.by_looptag)}` : by}`;
    case 'detached':
      return `${name} detached by ${str(d.by_looptag) ? `looptag ${str(d.by_looptag)}` : by}`;
    case 'moved':
      return `${name} moved to position ${num(d.to) ?? '?'}`;
    case 'fired': {
      const trigger = str(d.trigger) ?? 'hook';
      const firing = num(d.firing);
      const max = num(d.max_firings);
      const count = firing && max ? ` (${firing}/${max})` : '';
      const target =
        event.session_id !== null
          ? 'started a looptag agent'
          : str(d.session) === 'main'
            ? 'queued a message for the main agent'
            : 'ran its tool calls';
      return `${name} fired on ${trigger.replace('_', ' ')}${count}: ${target}`;
    }
    case 'skipped':
      return `${name} skipped: ${str(d.reason) ?? 'nothing to do'}`;
    case 'paused':
      return `${name} paused: ${str(d.error) ?? 'waiting for a model alias'}`;
    case 'failed':
      return `${name} failed: ${str(d.error) ?? 'unknown error'}`;
    case 'told':
      return `${name} sent the main agent a message`;
    case 'stopped':
      return `${name} stopped the main agent`;
    case 'delivered': {
      const count = num(d.count) ?? 0;
      return `${count} looptag message${count === 1 ? '' : 's'} delivered to the main agent`;
    }
    case 'cap_reached':
      return `${name} reached its cap of ${num(d.max_firings) ?? '?'} firings and was detached`;
  }
}

/** Whether an event is worth drawing the operator's eye to. */
export function isWarningEvent(event: LooptagEvent): boolean {
  return (
    event.kind === 'failed' ||
    event.kind === 'paused' ||
    event.kind === 'cap_reached'
  );
}
