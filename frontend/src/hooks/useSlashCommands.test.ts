/**
 * The real `useSlashCommands` on the real `useJsonPatchWsStream`, with only
 * the WebSocket faked.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, renderHook } from '@testing-library/react';
import { BaseCodingAgent } from 'shared/types';
import { FakeWebSocket } from '@/test/fakeWebSocket';
import { useSlashCommands } from './useSlashCommands';

beforeEach(() => {
  FakeWebSocket.all = [];
  vi.stubGlobal('WebSocket', FakeWebSocket);
  vi.spyOn(console, 'error').mockImplementation(() => {});
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe('useSlashCommands', () => {
  it('opens nothing without an agent', () => {
    const { result } = renderHook(() => useSlashCommands(null));
    expect(FakeWebSocket.all).toHaveLength(0);
    expect(result.current.commands).toEqual([]);
    expect(result.current.discovering).toBe(false);
  });

  it('streams the agent’s commands for the workspace', () => {
    const { result } = renderHook(() =>
      useSlashCommands(BaseCodingAgent.CLAUDE_CODE, { workspaceId: 'w1' })
    );
    const ws = FakeWebSocket.latest();
    expect(ws.url).toBe(
      '/api/agents/slash-commands/ws?executor=CLAUDE_CODE&workspace_id=w1'
    );
    ws.open();
    ws.send({
      JsonPatch: [{ op: 'replace', path: '/discovering', value: true }],
    });
    expect(result.current.discovering).toBe(true);

    ws.send({
      JsonPatch: [
        {
          op: 'replace',
          path: '/commands',
          value: [{ name: 'compact', description: 'Compact' }],
        },
        { op: 'replace', path: '/discovering', value: false },
      ],
    });
    ws.send({ Ready: true });
    expect(result.current.isInitialized).toBe(true);
    expect(result.current.isConnected).toBe(true);
    expect(result.current.commands).toEqual([
      { name: 'compact', description: 'Compact' },
    ]);
    expect(result.current.discovering).toBe(false);
  });

  it('prefers an error the server reports over the connection state', () => {
    const { result } = renderHook(() =>
      useSlashCommands(BaseCodingAgent.CODEX)
    );
    const ws = FakeWebSocket.latest();
    ws.open();
    ws.send({
      JsonPatch: [{ op: 'replace', path: '/error', value: 'agent missing' }],
    });
    expect(result.current.error).toBe('agent missing');

    // Still the server's error after the connection drops too.
    ws.drop();
    expect(result.current.error).toBe('agent missing');
  });

  it('reports a dropped connection', () => {
    const { result } = renderHook(() =>
      useSlashCommands(BaseCodingAgent.CODEX)
    );
    FakeWebSocket.latest().drop();
    expect(result.current.error).toBe('Connection failed');
  });
});
