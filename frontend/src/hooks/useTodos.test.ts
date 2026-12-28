import { describe, expect, it } from 'vitest';
import { renderHook } from '@testing-library/react';
import type { TodoItem } from 'shared/types';
import type { PatchTypeWithKey } from '@/hooks/useConversationHistory';
import { useTodos } from './useTodos';

const todoEntry = (
  todos: Partial<TodoItem>[],
  timestamp: string | null = null
): PatchTypeWithKey =>
  ({
    type: 'NORMALIZED_ENTRY',
    patchKey: Math.random().toString(),
    executionProcessId: 'p1',
    content: {
      timestamp,
      entry_type: {
        type: 'tool_use',
        tool_name: 'TodoWrite',
        action_type: { action: 'todo_management', todos, operation: 'write' },
        status: { status: 'success' },
      },
      content: '',
      metadata: null,
    },
  }) as unknown as PatchTypeWithKey;

const other = (): PatchTypeWithKey =>
  ({
    type: 'NORMALIZED_ENTRY',
    patchKey: 'x',
    executionProcessId: 'p1',
    content: {
      timestamp: null,
      entry_type: { type: 'assistant_message' },
      content: 'hello',
    },
  }) as unknown as PatchTypeWithKey;

const run = (entries: PatchTypeWithKey[]) =>
  renderHook(() => useTodos(entries)).result.current;

describe('useTodos', () => {
  it('is empty with no todo entries', () => {
    expect(run([other(), { type: 'STDOUT', content: 'x' } as never])).toEqual({
      todos: [],
      inProgressTodo: null,
      lastUpdated: null,
    });
  });

  it('keeps the latest complete todo list and finds the one in progress', () => {
    const result = run([
      todoEntry(
        [{ content: 'Old', status: 'pending' }],
        '2026-01-01T00:00:00Z'
      ),
      other(),
      todoEntry(
        [
          { content: 'Plan', status: 'completed' },
          { content: 'Build', status: 'in_progress' },
          { content: 'Ship', status: 'pending' },
        ],
        '2026-01-01T00:01:00Z'
      ),
    ]);
    expect(result.todos.map((t) => t.content)).toEqual([
      'Plan',
      'Build',
      'Ship',
    ]);
    expect(result.inProgressTodo?.content).toBe('Build');
    expect(result.lastUpdated).toBe('2026-01-01T00:01:00Z');
  });

  it('accepts the hyphenated in-progress spelling, in any case', () => {
    const result = run([
      todoEntry([{ content: 'Build', status: 'In-Progress' }], 't1'),
    ]);
    expect(result.inProgressTodo?.content).toBe('Build');
  });

  it('ignores a later partial update that would blank out the list', () => {
    const result = run([
      todoEntry([{ content: 'Build', status: 'pending' }], 't1'),
      todoEntry([], 't2'),
      todoEntry([{ content: '  ', status: 'pending' }], 't3'),
    ]);
    expect(result.todos.map((t) => t.content)).toEqual(['Build']);
    expect(result.lastUpdated).toBe('t1');
  });

  it('takes an empty list when it is the first one seen', () => {
    const result = run([todoEntry([], 't1')]);
    expect(result.todos).toEqual([]);
    expect(result.lastUpdated).toBe('t1');
  });
});
