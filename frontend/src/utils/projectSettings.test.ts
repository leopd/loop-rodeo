import { describe, expect, it } from 'vitest';
import { makeProject } from '@/test/settingsFixtures';
import { buildProjectUpdate, projectToFormState } from './projectSettings';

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
