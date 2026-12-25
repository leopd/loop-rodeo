import type { Repo, UpdateRepo } from 'shared/types';

/** The editable fields of a repo on the Repository settings page. */
export interface RepoScriptsFormState {
  display_name: string;
  copy_files: string;
  dev_server_script: string;
}

export function repoToFormState(repo: Repo): RepoScriptsFormState {
  return {
    display_name: repo.display_name,
    copy_files: repo.copy_files ?? '',
    dev_server_script: repo.dev_server_script ?? '',
  };
}

/**
 * The request body for saving `draft`. Every field is trimmed and a blank one
 * is sent as `null`, which the server stores as "cleared".
 */
export function buildRepoUpdate(draft: RepoScriptsFormState): UpdateRepo {
  return {
    display_name: draft.display_name.trim() || null,
    copy_files: draft.copy_files.trim() || null,
    dev_server_script: draft.dev_server_script.trim() || null,
  };
}
