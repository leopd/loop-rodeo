import { afterEach, describe, expect, it, vi } from 'vitest';

import { readPhoneBoardTab, writePhoneBoardTab } from './phoneBoardTab';

afterEach(() => sessionStorage.clear());

describe('phone board tab memory', () => {
  it('remembers nothing to begin with', () => {
    expect(readPhoneBoardTab('p1')).toBeNull();
  });

  it('reads back what was written', () => {
    writePhoneBoardTab('p1', 'done');
    expect(readPhoneBoardTab('p1')).toBe('done');
  });

  it('keeps each project separate', () => {
    writePhoneBoardTab('p1', 'done');
    writePhoneBoardTab('p2', 'todo');
    expect(readPhoneBoardTab('p1')).toBe('done');
    expect(readPhoneBoardTab('p2')).toBe('todo');
    expect(readPhoneBoardTab('p3')).toBeNull();
  });

  it('carries on without storage', () => {
    vi.spyOn(Storage.prototype, 'getItem').mockImplementation(() => {
      throw new Error('denied');
    });
    vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
      throw new Error('denied');
    });

    expect(() => writePhoneBoardTab('p1', 'done')).not.toThrow();
    expect(readPhoneBoardTab('p1')).toBeNull();
  });
});
