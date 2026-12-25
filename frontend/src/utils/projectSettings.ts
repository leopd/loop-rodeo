import type { Project, UpdateProject } from 'shared/types';

/** The editable fields of a project on the Project settings page. */
export interface ProjectFormState {
  name: string;
  agentPrompt: string;
}

export function projectToFormState(project: Project): ProjectFormState {
  return {
    name: project.name,
    agentPrompt: project.agent_prompt ?? '',
  };
}

/** The request body for saving `draft`. */
export function buildProjectUpdate(draft: ProjectFormState): UpdateProject {
  return {
    name: draft.name.trim(),
    // Blank clears it.
    agent_prompt: draft.agentPrompt,
  };
}
