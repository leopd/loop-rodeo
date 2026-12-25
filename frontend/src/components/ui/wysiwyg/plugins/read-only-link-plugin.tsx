import { useEffect } from 'react';
import { useLexicalComposerContext } from '@lexical/react/LexicalComposerContext';
import { $isLinkNode, LinkNode } from '@lexical/link';
import {
  $getNodeByKey,
  $getRoot,
  $isElementNode,
  type LexicalNode,
} from 'lexical';
import { useTaskAttemptId } from '../context/task-attempt-context';
import { localFileFromHref, viewFileUrl } from '@/utils/fileViewer';

/**
 * Sanitize href to block dangerous protocols.
 * Returns undefined if the href is blocked.
 */
function sanitizeHref(href?: string): string | undefined {
  if (typeof href !== 'string') return undefined;
  const trimmed = href.trim();
  // Block dangerous protocols
  if (/^(javascript|vbscript|data):/i.test(trimmed)) return undefined;
  // Allow anchors and common relative forms (but they'll be disabled)
  if (
    trimmed.startsWith('#') ||
    trimmed.startsWith('./') ||
    trimmed.startsWith('../') ||
    trimmed.startsWith('/')
  )
    return trimmed;
  // Allow http(s). Plain http is common for dev servers reached over an
  // SSH tunnel, e.g. http://localhost:5173.
  if (/^https?:\/\//i.test(trimmed)) return trimmed;
  // Block everything else by default
  return undefined;
}

/**
 * Check if href is an external HTTP(S) link.
 */
function isExternalHref(href?: string): boolean {
  if (!href) return false;
  return /^https?:\/\//i.test(href);
}

function openInNewTab(link: HTMLAnchorElement, href: string) {
  link.setAttribute('href', href);
  link.setAttribute('target', '_blank');
  link.setAttribute('rel', 'noopener noreferrer');
  link.onclick = (e) => e.stopPropagation();
}

/**
 * Set up one rendered link. `href` is the link node's URL (the DOM's may
 * already have been rewritten). With an attempt in context, a link to a
 * local file (`[report](docs/report.md)`) opens that file from the attempt's
 * worktree in a new tab.
 */
function applyLink(
  link: HTMLAnchorElement,
  href: string | null,
  attemptId: string | undefined
) {
  const localFile = attemptId ? localFileFromHref(href) : null;
  if (attemptId && localFile) {
    openInNewTab(link, viewFileUrl(attemptId, localFile));
    link.title = localFile;
    return;
  }

  const safeHref = sanitizeHref(href ?? undefined);

  if (!safeHref) {
    // Dangerous protocol - remove href entirely
    link.removeAttribute('href');
    link.style.cursor = 'not-allowed';
    link.style.pointerEvents = 'none';
    return;
  }

  if (isExternalHref(safeHref)) {
    // External HTTP(S) link - add security attributes
    openInNewTab(link, safeHref);
  } else {
    // Internal/relative link - disable clicking
    link.removeAttribute('href');
    link.style.cursor = 'not-allowed';
    link.style.pointerEvents = 'none';
    link.setAttribute('role', 'link');
    link.setAttribute('aria-disabled', 'true');
    link.title = href ?? '';
  }
}

/**
 * Plugin that handles link sanitization and security attributes in read-only mode.
 * - Blocks dangerous protocols (javascript:, vbscript:, data:)
 * - External HTTP(S) links: clickable with target="_blank" and rel="noopener noreferrer"
 * - Links to local files: open the file from the attempt's worktree, when
 *   there is one; see docs/design/file-viewer.md
 * - Other internal/relative links: rendered but not clickable
 */
export function ReadOnlyLinkPlugin() {
  const [editor] = useLexicalComposerContext();
  const attemptId = useTaskAttemptId();

  useEffect(() => {
    // Register a mutation listener to modify link DOM elements
    const unregister = editor.registerMutationListener(
      LinkNode,
      (mutations) => {
        editor.getEditorState().read(() => {
          for (const [nodeKey, mutation] of mutations) {
            if (mutation === 'destroyed') continue;

            const node = $getNodeByKey(nodeKey);
            const dom = editor.getElementByKey(nodeKey);
            if (!$isLinkNode(node) || !(dom instanceof HTMLAnchorElement)) {
              continue;
            }
            applyLink(dom, node.getURL(), attemptId);
          }
        });
      }
    );

    // Also handle existing links on mount
    editor.getEditorState().read(() => {
      const visit = (node: LexicalNode) => {
        if ($isLinkNode(node)) {
          const dom = editor.getElementByKey(node.getKey());
          if (dom instanceof HTMLAnchorElement) {
            applyLink(dom, node.getURL(), attemptId);
          }
        }
        if ($isElementNode(node)) node.getChildren().forEach(visit);
      };
      visit($getRoot());
    });

    return unregister;
  }, [editor, attemptId]);

  return null;
}
