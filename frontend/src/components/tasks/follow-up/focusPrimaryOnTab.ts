type TabKeyEvent = {
  key: string;
  shiftKey: boolean;
  altKey: boolean;
  metaKey: boolean;
  ctrlKey: boolean;
  defaultPrevented: boolean;
  preventDefault: () => void;
};

export function focusPrimaryOnTab(
  event: TabKeyEvent,
  primary: HTMLButtonElement | null
): boolean {
  if (
    event.key !== 'Tab' ||
    event.shiftKey ||
    event.altKey ||
    event.metaKey ||
    event.ctrlKey ||
    event.defaultPrevented
  ) {
    return false;
  }
  if (!primary || primary.disabled) return false;
  event.preventDefault();
  primary.focus();
  return true;
}
