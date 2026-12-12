import { describe, expect, it } from 'vitest';
import {
  findUnknownVariables,
  insertAtSelection,
  placeholder,
} from './promptVariables';

describe('findUnknownVariables', () => {
  it('accepts every documented variable, with or without spaces', () => {
    expect(
      findUnknownVariables(
        'On {{project_branch}} into {{ target_branch }} for {{task_id}}'
      )
    ).toEqual([]);
  });

  it('lists unknown names once each, in order', () => {
    expect(
      findUnknownVariables('{{branch}} {{ taskid }} {{branch}} {{repos}}')
    ).toEqual(['branch', 'taskid']);
  });

  it('ignores text that only looks like braces', () => {
    expect(findUnknownVariables('a { b } {{ and }} c}} {{')).toEqual(['and']);
  });
});

describe('insertAtSelection', () => {
  it('inserts at the cursor and moves the cursor past it', () => {
    expect(insertAtSelection('ab', 1, 1, placeholder('repos'))).toEqual({
      text: 'a{{repos}}b',
      cursor: 10,
    });
  });

  it('replaces a selection', () => {
    expect(insertAtSelection('a XX b', 2, 4, 'Y')).toEqual({
      text: 'a Y b',
      cursor: 3,
    });
  });
});
