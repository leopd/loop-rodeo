import { describe, expect, it } from 'vitest';
import { makeProject } from '@/test/settingsFixtures';
import {
  buildProjectUpdate,
  projectToFormState,
  projectToShow,
} from './projectSettings';

const project = makeProject;

describe('projectToFormState', () => {
  it('shows an unset prompt as blank', () => {
    expect(projectToFormState(project())).toEqual({
      name: 'Kanban',
      agentPrompt: '',
    });
  });

  it('keeps a saved prompt', () => {
    expect(
      projectToFormState(project({ agent_prompt: 'Run the tests' }))
    ).toEqual({ name: 'Kanban', agentPrompt: 'Run the tests' });
  });
});

describe('buildProjectUpdate', () => {
  it('trims the name but sends the prompt as typed', () => {
    expect(
      buildProjectUpdate({ name: '  New name ', agentPrompt: ' Be brief\n' })
    ).toEqual({ name: 'New name', agent_prompt: ' Be brief\n' });
  });

  it('sends a blank prompt as blank, which clears it', () => {
    expect(buildProjectUpdate({ name: 'x', agentPrompt: '' })).toEqual({
      name: 'x',
      agent_prompt: '',
    });
  });

  it('round-trips an untouched project to an equal form state', () => {
    const p = project({ agent_prompt: 'A' });
    const body = buildProjectUpdate(projectToFormState(p));
    expect(body).toEqual({ name: p.name, agent_prompt: 'A' });
  });
});

describe('projectToShow', () => {
  const saved = project({ id: 'p1', name: 'New', agent_prompt: 'P' });
  const stale = project({ id: 'p1', name: 'Old', agent_prompt: 'P' });

  it('is the streamed copy when nothing was just saved', () => {
    expect(projectToShow(stale, null)).toEqual({
      project: stale,
      stillWaiting: false,
    });
  });

  it('keeps the saved copy while the stream still has the old one', () => {
    expect(projectToShow(stale, saved)).toEqual({
      project: saved,
      stillWaiting: true,
    });
  });

  it('goes back to the stream once it shows the saved values', () => {
    const caughtUp = { ...saved };
    expect(projectToShow(caughtUp, saved)).toEqual({
      project: caughtUp,
      stillWaiting: false,
    });
  });

  it('treats a missing prompt and a blank one as the same', () => {
    const blank = project({ id: 'p1', name: 'New', agent_prompt: '' });
    const none = project({ id: 'p1', name: 'New', agent_prompt: null });
    expect(projectToShow(none, blank).stillWaiting).toBe(false);
  });

  it('ignores the saved copy for a different project', () => {
    const other = project({ id: 'p2', name: 'Other' });
    expect(projectToShow(other, saved)).toEqual({
      project: other,
      stillWaiting: false,
    });
    expect(projectToShow(null, saved)).toEqual({
      project: null,
      stillWaiting: false,
    });
  });
});
