import type {
  BaseCodingAgent,
  ExecutorConfigs,
  ExecutorAction,
  ExecutorProfileId,
  ExecutionProcess,
} from 'shared/types';
import { toPrettyCase } from '@/utils/string';

/**
 * Compare two ExecutorProfileIds for equality.
 * Treats null/undefined variant as equivalent to "DEFAULT".
 */
export function areProfilesEqual(
  a: ExecutorProfileId | null | undefined,
  b: ExecutorProfileId | null | undefined
): boolean {
  if (!a || !b) return a === b;
  if (a.executor !== b.executor) return false;
  // Normalize variants: null/undefined -> 'DEFAULT'
  const variantA = a.variant ?? 'DEFAULT';
  const variantB = b.variant ?? 'DEFAULT';
  return variantA === variantB;
}

/**
 * Rank for reasoning/effort suffixes so variants order intuitively
 * (low -> high) instead of alphabetically (high, low, max, medium...).
 * The suffix is the last segment of a pretty label, lowercased.
 */
const EFFORT_RANK: Record<string, number> = {
  none: 0,
  minimal: 1,
  low: 2,
  medium: 3,
  high: 4,
  xhigh: 5,
  max: 6,
};

/**
 * Canonical comparator for profile keys (executors or variants).
 *
 * Sorting rules, in order of precedence:
 * 1. "DEFAULT" always sorts first.
 * 2. Compare on the displayed label (`toPrettyCase`) so ordering matches what
 *    the user actually sees, not the raw SCREAMING_SNAKE_CASE key.
 * 3. When two labels share a prefix and differ only by a trailing effort word
 *    (Low/Medium/High/Max/...), order by effort rank so e.g. "Grok 4.5 Low"
 *    comes before "Grok 4.5 High".
 *
 * Use this everywhere profile keys are rendered as a list so the UI order is
 * deterministic and consistent (profiles arrive from a Rust HashMap, so raw
 * key order is non-deterministic).
 */
export function compareProfileKeys(a: string, b: string): number {
  if (a === b) return 0;
  if (a === 'DEFAULT') return -1;
  if (b === 'DEFAULT') return 1;

  const prettyA = toPrettyCase(a);
  const prettyB = toPrettyCase(b);

  const tokensA = prettyA.split(' ');
  const tokensB = prettyB.split(' ');
  const lastA = tokensA[tokensA.length - 1]?.toLowerCase() ?? '';
  const lastB = tokensB[tokensB.length - 1]?.toLowerCase() ?? '';
  const rankA = EFFORT_RANK[lastA];
  const rankB = EFFORT_RANK[lastB];

  // If both end in a known effort word and share the same prefix, order by
  // effort rank rather than alphabetically.
  if (rankA !== undefined && rankB !== undefined) {
    const prefixA = tokensA.slice(0, -1).join(' ');
    const prefixB = tokensB.slice(0, -1).join(' ');
    if (prefixA === prefixB) return rankA - rankB;
  }

  return prettyA.localeCompare(prettyB);
}

/**
 * Get executor (coding agent) options from profiles, sorted canonically.
 */
export function getExecutorOptions(
  profiles: ExecutorConfigs['executors'] | null | undefined
): BaseCodingAgent[] {
  if (!profiles) return [];
  return (Object.keys(profiles) as BaseCodingAgent[]).sort(compareProfileKeys);
}

/**
 * Get variant options for a given executor from profiles.
 * Returns variants sorted canonically: DEFAULT first, then by displayed label
 * (with effort-aware ordering).
 */
export function getVariantOptions(
  executor: BaseCodingAgent | null | undefined,
  profiles: ExecutorConfigs['executors'] | null | undefined
): string[] {
  if (!executor || !profiles) return [];
  const executorConfig = profiles[executor];
  if (!executorConfig) return [];

  return Object.keys(executorConfig).sort(compareProfileKeys);
}

/**
 * Extract ExecutorProfileId from an ExecutorAction chain.
 * Traverses the action chain to find the first coding agent request.
 */
export function extractProfileFromAction(
  action: ExecutorAction | null
): ExecutorProfileId | null {
  let curr: ExecutorAction | null = action;
  while (curr) {
    const typ = curr.typ;
    switch (typ.type) {
      case 'CodingAgentInitialRequest':
      case 'CodingAgentFollowUpRequest':
      case 'ReviewRequest':
        return typ.executor_profile_id;
      case 'ScriptRequest':
      default:
        curr = curr.next_action;
        continue;
    }
  }
  return null;
}

/**
 * Get the latest ExecutorProfileId from a list of execution processes.
 * Searches from most recent to oldest.
 */
export function getLatestProfileFromProcesses(
  processes: ExecutionProcess[] | undefined
): ExecutorProfileId | null {
  if (!processes?.length) return null;
  return (
    processes
      .slice()
      .reverse()
      .map((p) => extractProfileFromAction(p.executor_action ?? null))
      .find((pid) => pid !== null) ?? null
  );
}
