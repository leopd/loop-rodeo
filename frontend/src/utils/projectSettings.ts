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

/**
 * Which copy of the selected project the page should show.
 *
 * The live projects stream can lag behind a save: the save response already
 * has the new values while the stream still sends the old row. Projects carry
 * no version to compare (renaming doesn't touch `updated_at`), so the page
 * remembers what it just saved and treats any streamed copy that doesn't match
 * it yet as stale. Once the stream shows the saved values, it is the source of
 * truth again (`stillWaiting: false`).
 */
export function projectToShow(
  fromStream: Project | null,
  justSaved: Project | null
): { project: Project | null; stillWaiting: boolean } {
  if (!justSaved || !fromStream || fromStream.id !== justSaved.id) {
    return { project: fromStream, stillWaiting: false };
  }
  const caughtUp =
    fromStream.name === justSaved.name &&
    (fromStream.agent_prompt ?? '') === (justSaved.agent_prompt ?? '');
  return caughtUp
    ? { project: fromStream, stillWaiting: false }
    : { project: justSaved, stillWaiting: true };
}
