import { useUserSystem } from '@/components/ConfigProvider';
import type { Config } from 'shared/types';

/**
 * Whether the user has opted into editor integration ("Use an editor" in
 * Settings → General). Configs saved before the setting existed have no
 * value, which counts as on.
 */
export function isEditorEnabled(config: Config | null | undefined): boolean {
  return config?.use_editor !== false;
}

/** Hide every "Open in editor/IDE" affordance when this is false. */
export function useEditorEnabled(): boolean {
  const { config } = useUserSystem();
  return isEditorEnabled(config);
}
