import type { JsonValue, McpConfig } from 'shared/types';
import { McpConfigStrategyGeneral } from '@/lib/mcpStrategies';

/**
 * The key under which `profile` is stored in `profiles`, compared by identity
 * (the MCP page holds on to the profile object itself).
 */
export function profileKeyFor<T>(
  profiles: Record<string, T> | null | undefined,
  profile: T | null | undefined
): string | undefined {
  if (!profiles || !profile) return undefined;
  return Object.keys(profiles).find((key) => profiles[key] === profile);
}

/**
 * The `servers` to send when saving the MCP editor's `text`. Throws a
 * `SyntaxError` if `text` isn't JSON, or an `Error` if it doesn't have an
 * object at `mcpConfig.servers_path`.
 */
export function mcpServersFromEditor(
  mcpConfig: McpConfig,
  text: string
): Record<string, JsonValue> {
  const fullConfig = JSON.parse(text);
  McpConfigStrategyGeneral.validateFullConfig(mcpConfig, fullConfig);
  return McpConfigStrategyGeneral.extractServersForApi(mcpConfig, fullConfig);
}

export interface PreconfiguredServerCard {
  key: string;
  name: string;
  description: string;
  /** Absolute URL path of the icon, or `null` to show the name's initial. */
  icon: string | null;
}

/**
 * The "popular servers" cards for `preconfigured`: one per server, with the
 * display details from its `meta` entry (which is not itself a server).
 */
export function preconfiguredServerCards(
  preconfigured: JsonValue | undefined
): PreconfiguredServerCard[] {
  const obj = (preconfigured ?? {}) as Record<string, unknown>;
  const meta =
    typeof obj.meta === 'object' && obj.meta !== null
      ? (obj.meta as Record<
          string,
          { name?: string; description?: string; icon?: string }
        >)
      : {};
  return Object.keys(obj)
    .filter((key) => key !== 'meta')
    .map((key) => {
      const m = meta[key] || {};
      return {
        key,
        name: m.name || key,
        description: m.description || 'No description',
        icon: m.icon ? `/${m.icon}` : null,
      };
    });
}
