import type { BaseCodingAgent, DiscoveredModelInfo } from 'shared/types';
import { compareProfileKeys } from '@/utils/executor';
import { toPrettyCase } from '@/utils/string';

/**
 * A selectable model/variant row.
 *
 * Variants come from two layers that the UI has to present as one list: the
 * bundled/static profiles, and the ones runtime discovery synthesized. Only
 * `discovered` entries carry agent-supplied metadata (a real display name and a
 * description), so labels fall back to the prettified variant key.
 */
export interface ModelOption {
  /** Profile variant key, e.g. `GPT_5_2_CODEX_HIGH`. */
  variant: string;
  label: string;
  description: string | null;
  /** Provider prefix for grouped ids like `xai/grok-4.5`; null otherwise. */
  provider: string | null;
  discovered: boolean;
}

/**
 * Index discovered model metadata by variant key for one executor.
 */
function metadataFor(
  executor: BaseCodingAgent | null | undefined,
  discovered: DiscoveredModelInfo[] | null | undefined
): Map<string, DiscoveredModelInfo> {
  const index = new Map<string, DiscoveredModelInfo>();
  if (!executor || !discovered) return index;
  for (const info of discovered) {
    if (info.executor === executor) index.set(info.variant, info);
  }
  return index;
}

function providerOf(modelId: string): string | null {
  const slash = modelId.indexOf('/');
  return slash > 0 ? modelId.slice(0, slash) : null;
}

/**
 * Build the selector's rows from the profile variant keys plus any discovered
 * metadata, sorted with `compareProfileKeys` (DEFAULT first, effort-aware).
 */
export function buildModelOptions(
  variants: string[],
  executor: BaseCodingAgent | null | undefined,
  discovered: DiscoveredModelInfo[] | null | undefined
): ModelOption[] {
  const metadata = metadataFor(executor, discovered);

  return [...variants].sort(compareProfileKeys).map((variant) => {
    const info = metadata.get(variant);
    return {
      variant,
      label: info?.label ?? toPrettyCase(variant),
      description: info?.description ?? null,
      provider: info ? providerOf(info.model_id) : null,
      discovered: Boolean(info),
    };
  });
}

/**
 * Filter options against a search term.
 *
 * Matching is case-insensitive and spans label, variant key, provider and
 * description: OpenCode returns hundreds of `provider/model` ids, so searching
 * by provider ("xai") has to work as well as searching by name. Every
 * whitespace-separated token must match somewhere, which makes "codex high"
 * behave the way people expect rather than requiring an exact substring.
 */
export function matchesModelSearch(
  option: ModelOption,
  searchTerm: string
): boolean {
  const tokens = searchTerm.trim().toLowerCase().split(/\s+/).filter(Boolean);
  if (tokens.length === 0) return true;

  const haystack = [
    option.label,
    option.variant,
    option.provider ?? '',
    option.description ?? '',
  ]
    .join(' ')
    .toLowerCase();
  return tokens.every((token) => haystack.includes(token));
}

export function filterModelOptions(
  options: ModelOption[],
  searchTerm: string
): ModelOption[] {
  return options.filter((option) => matchesModelSearch(option, searchTerm));
}
