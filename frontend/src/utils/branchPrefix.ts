/**
 * Why `prefix` can't be used in front of a git branch name, as the i18n key
 * of the message to show, or `null` if it's fine. Empty means "no prefix" and
 * is allowed. The rules are the subset of `git check-ref-format` that can go
 * wrong in a single path component (the prefix may not contain `/`).
 */
export function branchPrefixErrorKey(prefix: string): string | null {
  const key = (name: string) =>
    `settings.general.git.branchPrefix.errors.${name}`;
  if (!prefix) return null;
  if (prefix.includes('/')) return key('slash');
  if (prefix.startsWith('.')) return key('startsWithDot');
  if (prefix.endsWith('.') || prefix.endsWith('.lock'))
    return key('endsWithDot');
  if (prefix.includes('..') || prefix.includes('@{'))
    return key('invalidSequence');
  if (/[ \t~^:?*[\\]/.test(prefix)) return key('invalidChars');
  for (let i = 0; i < prefix.length; i++) {
    const code = prefix.charCodeAt(i);
    if (code < 0x20 || code === 0x7f) return key('controlChars');
  }
  return null;
}
