import { describe, expect, it } from 'vitest';

import { isOpenTaskPath, shouldHideNavbar } from './navbarVisibility';

const BOARD = '/local-projects/p1/tasks';
const TASK = '/local-projects/p1/tasks/t1';
const ATTEMPT = '/local-projects/p1/tasks/t1/attempts/a1';

describe('isOpenTaskPath', () => {
  it('matches a task and everything under it', () => {
    expect(isOpenTaskPath(TASK)).toBe(true);
    expect(isOpenTaskPath(ATTEMPT)).toBe(true);
    expect(isOpenTaskPath(`${TASK}/attempts/latest`)).toBe(true);
  });

  it('does not match the board or other pages', () => {
    expect(isOpenTaskPath(BOARD)).toBe(false);
    expect(isOpenTaskPath(`${BOARD}/`)).toBe(false);
    expect(isOpenTaskPath('/local-projects')).toBe(false);
    expect(isOpenTaskPath('/local-projects/p1')).toBe(false);
    expect(isOpenTaskPath('/settings/projects')).toBe(false);
    expect(isOpenTaskPath('/')).toBe(false);
  });

  it('does not match a path that merely contains a task path', () => {
    expect(isOpenTaskPath(`/elsewhere${TASK}`)).toBe(false);
  });
});

describe('shouldHideNavbar', () => {
  const at = (pathname: string, isPhone: boolean, view: string | null = null) =>
    shouldHideNavbar({ pathname, isPhone, view });

  it('keeps the navbar on wide screens, task open or not', () => {
    expect(at(BOARD, false)).toBe(false);
    expect(at(TASK, false)).toBe(false);
    expect(at(ATTEMPT, false)).toBe(false);
  });

  it('keeps the navbar on a phone showing the board', () => {
    // It is the only place to create a task or reach settings from.
    expect(at(BOARD, true)).toBe(false);
    expect(at('/local-projects', true)).toBe(false);
    expect(at('/settings/general', true)).toBe(false);
  });

  it('hides the navbar on a phone with a task open', () => {
    expect(at(TASK, true)).toBe(true);
    expect(at(ATTEMPT, true)).toBe(true);
  });

  it('hides the navbar for preview and diffs on any screen', () => {
    expect(at(ATTEMPT, false, 'preview')).toBe(true);
    expect(at(ATTEMPT, false, 'diffs')).toBe(true);
    expect(at(ATTEMPT, true, 'diffs')).toBe(true);
  });

  it('ignores view values it does not know', () => {
    expect(at(ATTEMPT, false, 'logs')).toBe(false);
    expect(at(ATTEMPT, false, '')).toBe(false);
  });
});
