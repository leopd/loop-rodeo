import { describe, expect, it } from 'vitest';

import { makeConfig } from '@/test/settingsFixtures';
import type { Config } from 'shared/types';
import { isEditorEnabled } from './useEditorEnabled';

describe('isEditorEnabled', () => {
  it('follows the use_editor setting', () => {
    expect(isEditorEnabled(makeConfig({ use_editor: true }))).toBe(true);
    expect(isEditorEnabled(makeConfig({ use_editor: false }))).toBe(false);
  });

  it('counts a config without the setting as on', () => {
    const older: Partial<Config> = makeConfig();
    delete older.use_editor;
    expect(isEditorEnabled(older as Config)).toBe(true);
  });

  it('counts a config that has not loaded yet as on', () => {
    expect(isEditorEnabled(null)).toBe(true);
    expect(isEditorEnabled(undefined)).toBe(true);
  });
});
