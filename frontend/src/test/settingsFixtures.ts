import {
  BaseCodingAgent,
  EditorType,
  SoundFile,
  ThemeMode,
} from 'shared/types';
import type { Config, Project, Repo } from 'shared/types';

/** A project with plausible defaults; override whatever the test cares about. */
export function makeProject(overrides: Partial<Project> = {}): Project {
  return {
    id: 'project-1',
    name: 'Kanban',
    default_agent_working_dir: null,
    agent_prompt: null,
    remote_project_id: null,
    created_at: new Date('2026-01-01T00:00:00Z'),
    updated_at: new Date('2026-01-01T00:00:00Z'),
    sort_order: 0,
    ...overrides,
  };
}

/** A repo with plausible defaults; override whatever the test cares about. */
export function makeRepo(overrides: Partial<Repo> = {}): Repo {
  const id = overrides.id ?? 'repo-1';
  return {
    id,
    path: `/home/me/${id}`,
    name: id,
    display_name: `Repo ${id}`,
    setup_script: null,
    cleanup_script: null,
    archive_script: null,
    copy_files: null,
    parallel_setup_script: false,
    dev_server_script: null,
    default_target_branch: null,
    default_working_dir: null,
    created_at: new Date('2026-01-01T00:00:00Z'),
    updated_at: new Date('2026-01-01T00:00:00Z'),
    ...overrides,
  };
}

/**
 * The user config fields the classic settings pages read. Cast to `Config`:
 * the rest (GitHub, showcases, ...) are never looked at by these pages.
 */
export function makeConfig(overrides: Partial<Config> = {}): Config {
  return {
    config_version: 'v8',
    theme: ThemeMode.SYSTEM,
    executor_profile: { executor: BaseCodingAgent.CLAUDE_CODE, variant: null },
    disclaimer_acknowledged: true,
    onboarding_acknowledged: true,
    notifications: {
      sound_enabled: false,
      push_enabled: false,
      sound_file: SoundFile.COW_MOOING,
    },
    editor: {
      editor_type: EditorType.VS_CODE,
      custom_command: null,
      remote_ssh_host: null,
      remote_ssh_user: null,
    },
    use_editor: true,
    analytics_enabled: false,
    workspace_dir: null,
    language: 'BROWSER',
    git_branch_prefix: 'vk',
    pr_auto_description_enabled: false,
    pr_auto_description_prompt: null,
    beta_workspaces: false,
    ...overrides,
  } as Config;
}
