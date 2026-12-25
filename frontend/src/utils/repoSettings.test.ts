import { describe, expect, it } from 'vitest';
import { makeRepo } from '@/test/settingsFixtures';
import { buildRepoUpdate, repoToFormState } from './repoSettings';

describe('repoToFormState', () => {
  it('shows unset scripts as blank', () => {
    expect(repoToFormState(makeRepo({ display_name: 'Web' }))).toEqual({
      display_name: 'Web',
      copy_files: '',
      dev_server_script: '',
    });
  });

  it('keeps saved values', () => {
    expect(
      repoToFormState(
        makeRepo({ copy_files: '.env', dev_server_script: 'pnpm dev' })
      )
    ).toMatchObject({ copy_files: '.env', dev_server_script: 'pnpm dev' });
  });
});

describe('buildRepoUpdate', () => {
  it('trims every field', () => {
    expect(
      buildRepoUpdate({
        display_name: ' Web ',
        copy_files: ' .env, .env.local \n',
        dev_server_script: '\npnpm dev\n',
      })
    ).toEqual({
      display_name: 'Web',
      copy_files: '.env, .env.local',
      dev_server_script: 'pnpm dev',
    });
  });

  it('sends blank or whitespace-only fields as null', () => {
    expect(
      buildRepoUpdate({
        display_name: '   ',
        copy_files: '',
        dev_server_script: '\n',
      })
    ).toEqual({
      display_name: null,
      copy_files: null,
      dev_server_script: null,
    });
  });

  it('never sends the deprecated script fields', () => {
    const body = buildRepoUpdate({
      display_name: 'a',
      copy_files: 'b',
      dev_server_script: 'c',
    });
    expect(Object.keys(body).sort()).toEqual([
      'copy_files',
      'dev_server_script',
      'display_name',
    ]);
  });
});
