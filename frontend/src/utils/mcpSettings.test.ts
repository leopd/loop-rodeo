import { describe, expect, it } from 'vitest';
import type { McpConfig } from 'shared/types';
import {
  mcpServersFromEditor,
  preconfiguredServerCards,
  profileKeyFor,
} from './mcpSettings';

const mcpConfig = (overrides: Partial<McpConfig> = {}): McpConfig => ({
  servers: {},
  servers_path: ['mcpServers'],
  template: {},
  preconfigured: {},
  is_toml_config: false,
  ...overrides,
});

describe('profileKeyFor', () => {
  const a = { DEFAULT: {} };
  const b = { DEFAULT: {} };
  const profiles = { AMP: a, CLAUDE_CODE: b };

  it('finds the key by identity, not by value', () => {
    expect(profileKeyFor(profiles, b)).toBe('CLAUDE_CODE');
    expect(profileKeyFor(profiles, { DEFAULT: {} })).toBeUndefined();
  });

  it('is undefined while either side is missing', () => {
    expect(profileKeyFor(null, a)).toBeUndefined();
    expect(profileKeyFor(profiles, null)).toBeUndefined();
  });
});

describe('mcpServersFromEditor', () => {
  it('returns the object at the servers path', () => {
    const text = JSON.stringify({
      theme: 'dark',
      mcpServers: { fs: { command: 'fs-mcp' } },
    });
    expect(mcpServersFromEditor(mcpConfig(), text)).toEqual({
      fs: { command: 'fs-mcp' },
    });
  });

  it('follows a nested servers path', () => {
    const cfg = mcpConfig({ servers_path: ['mcp', 'servers'] });
    const text = JSON.stringify({ mcp: { servers: { a: {} } } });
    expect(mcpServersFromEditor(cfg, text)).toEqual({ a: {} });
  });

  it('accepts an empty server list', () => {
    expect(mcpServersFromEditor(mcpConfig(), '{"mcpServers": {}}')).toEqual({});
  });

  it('throws a SyntaxError for text that is not JSON', () => {
    expect(() => mcpServersFromEditor(mcpConfig(), '{nope')).toThrow(
      SyntaxError
    );
  });

  it('throws when the servers path is missing', () => {
    expect(() => mcpServersFromEditor(mcpConfig(), '{"servers": {}}')).toThrow(
      'Missing required field at path: mcpServers'
    );
  });

  it('throws when the servers are not an object', () => {
    expect(() =>
      mcpServersFromEditor(mcpConfig(), '{"mcpServers": []}')
    ).toThrow('Servers configuration must be an object');
  });
});

describe('preconfiguredServerCards', () => {
  it('lists every server but meta, with its display details', () => {
    expect(
      preconfiguredServerCards({
        meta: {
          playwright: {
            name: 'Playwright',
            description: 'Drive a browser',
            icon: 'mcp/playwright.svg',
          },
        },
        playwright: { command: 'npx' },
        context7: { url: 'https://x' },
      })
    ).toEqual([
      {
        key: 'playwright',
        name: 'Playwright',
        description: 'Drive a browser',
        icon: '/mcp/playwright.svg',
      },
      {
        key: 'context7',
        name: 'context7',
        description: 'No description',
        icon: null,
      },
    ]);
  });

  it('is empty when there is nothing preconfigured', () => {
    expect(preconfiguredServerCards(undefined)).toEqual([]);
    expect(preconfiguredServerCards({})).toEqual([]);
    expect(preconfiguredServerCards({ meta: {} })).toEqual([]);
  });

  it('ignores a meta entry that is not an object', () => {
    expect(preconfiguredServerCards({ meta: null, a: {} })).toEqual([
      { key: 'a', name: 'a', description: 'No description', icon: null },
    ]);
  });
});
