// URLs for viewing an attempt's worktree files in a browser tab. The backend
// serves them (`crates/server/src/routes/task_attempts/files.rs`): HTML as is,
// Markdown rendered, both sandboxed. See docs/design/file-viewer.md.

/** File types worth opening in a browser rather than reading as a diff. */
const VIEWABLE_EXTENSIONS = new Set([
  'md',
  'markdown',
  'html',
  'htm',
  'svg',
  'pdf',
  'png',
  'jpg',
  'jpeg',
  'gif',
  'webp',
]);

function extensionOf(path: string): string {
  const name = path.split('/').pop() ?? '';
  const dot = name.lastIndexOf('.');
  return dot > 0 ? name.slice(dot + 1).toLowerCase() : '';
}

export function isViewablePath(path: string): boolean {
  return VIEWABLE_EXTENSIONS.has(extensionOf(path));
}

/**
 * URL serving a file by its path relative to the workspace root, which is
 * what diff paths and quick-open results are (they start with the repo name).
 */
export function workspaceFileUrl(attemptId: string, rootPath: string): string {
  const encoded = rootPath
    .replace(/^\/+/, '')
    .split('/')
    .map(encodeURIComponent)
    .join('/');
  return `/api/task-attempts/${attemptId}/files/${encoded}`;
}

/**
 * URL for a path as an agent wrote it: relative to its working directory, or
 * absolute. The backend resolves it and redirects to `workspaceFileUrl`.
 */
export function viewFileUrl(attemptId: string, writtenPath: string): string {
  return `/api/task-attempts/${attemptId}/view-file?path=${encodeURIComponent(
    writtenPath
  )}`;
}

/**
 * The local file a Markdown link points at, or null for anything else
 * (web URLs, mail, in-page anchors). Query and fragment are dropped.
 */
export function localFileFromHref(href: string | null | undefined) {
  if (!href) return null;
  const trimmed = href.trim();
  if (!trimmed || trimmed.startsWith('#') || trimmed.startsWith('//')) {
    return null;
  }
  let path = trimmed;
  if (/^file:\/\//i.test(path)) {
    path = path.replace(/^file:\/\//i, '');
  } else if (/^[a-z][a-z0-9+.-]*:/i.test(path)) {
    return null;
  }
  path = path.replace(/[?#].*$/, '');
  try {
    path = decodeURIComponent(path);
  } catch {
    // Keep it as written.
  }
  return path || null;
}

/**
 * The file path in an inline code span such as `docs/report.md` or
 * `report.html:12`, if it names a viewable file; otherwise null.
 */
export function viewablePathInCode(text: string): string | null {
  const trimmed = text.trim();
  if (!trimmed || /\s/.test(trimmed)) return null;
  // Drop a `:line` or `:line:col` suffix.
  const path = trimmed.replace(/(:\d+){1,2}$/, '');
  if (/^[a-z][a-z0-9+.-]*:\/\//i.test(path)) return null;
  return isViewablePath(path) ? path : null;
}

export type QuickOpenItem = {
  /** Shown in the list. */
  label: string;
  url: string;
  /** True for the "open the path I typed" entry. */
  typed: boolean;
};

/**
 * Quick-open entries: the search results, then, when the query looks like a
 * path, an entry opening exactly that path. That reaches files the search
 * skips (gitignored build output, for example), resolved like a path in chat.
 */
export function quickOpenItems(
  attemptId: string,
  query: string,
  results: string[]
): QuickOpenItem[] {
  const items: QuickOpenItem[] = results.map((path) => ({
    label: path,
    url: workspaceFileUrl(attemptId, path),
    typed: false,
  }));
  const typed = query.trim();
  if (/[/.]/.test(typed) && !/\s/.test(typed) && !results.includes(typed)) {
    items.push({
      label: typed,
      url: viewFileUrl(attemptId, typed),
      typed: true,
    });
  }
  return items;
}
