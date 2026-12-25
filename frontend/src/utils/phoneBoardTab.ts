const key = (projectId: string) => `vk.phoneBoardTab.${projectId}`;

/**
 * The phone task list's open tab, kept for the browser session so coming back
 * from a task lands on the tab it was opened from. Storage can be unavailable
 * (private browsing, blocked cookies); the tab then simply isn't remembered.
 */
export function readPhoneBoardTab(projectId: string): string | null {
  try {
    return sessionStorage.getItem(key(projectId));
  } catch {
    return null;
  }
}

export function writePhoneBoardTab(projectId: string, status: string): void {
  try {
    sessionStorage.setItem(key(projectId), status);
  } catch {
    // Not remembered; nothing else depends on it.
  }
}
