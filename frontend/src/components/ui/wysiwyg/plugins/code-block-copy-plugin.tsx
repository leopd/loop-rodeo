import { useCallback, useEffect, useState } from 'react';
import { createPortal } from 'react-dom';
import { useLexicalComposerContext } from '@lexical/react/LexicalComposerContext';
import { $isCodeNode } from '@lexical/code';
import {
  $getNearestNodeFromDOMNode,
  $getNodeByKey,
  type LexicalNode,
} from 'lexical';
import { Check, Clipboard } from 'lucide-react';
import { writeClipboardViaBridge } from '@/vscode/bridge';

interface CodeBlockCopyPluginProps {
  /** Positioned element the button is portalled into (must be `relative`) */
  anchorElem: HTMLElement;
}

interface HoveredBlock {
  key: string;
  top: number;
  right: number;
}

/**
 * Read-only plugin that shows a copy button on the code block under the
 * pointer. The editor-level copy button copies the whole message; this one
 * copies just the hovered block's text.
 */
export function CodeBlockCopyPlugin({ anchorElem }: CodeBlockCopyPluginProps) {
  const [editor] = useLexicalComposerContext();
  const [hovered, setHovered] = useState<HoveredBlock | null>(null);
  const [copied, setCopied] = useState(false);

  useEffect(() => {
    const onMouseMove = (event: MouseEvent) => {
      const target = event.target as Node | null;
      const root = editor.getRootElement();
      if (!target || !root || !root.contains(target)) {
        // Pointer is over the copy button itself (or outside the content);
        // keep the current block so the button stays clickable.
        if (target && anchorElem.contains(target)) return;
        setHovered(null);
        return;
      }

      const key = editor.read(() => {
        let node: LexicalNode | null = $getNearestNodeFromDOMNode(target);
        while (node && !$isCodeNode(node)) node = node.getParent();
        return node ? node.getKey() : null;
      });
      const codeElem = key ? editor.getElementByKey(key) : null;
      if (!key || !codeElem) {
        setHovered(null);
        return;
      }

      const codeRect = codeElem.getBoundingClientRect();
      const anchorRect = anchorElem.getBoundingClientRect();
      setHovered((prev) =>
        prev?.key === key
          ? prev
          : {
              key,
              top: codeRect.top - anchorRect.top,
              right: anchorRect.right - codeRect.right,
            }
      );
    };
    const onMouseLeave = () => setHovered(null);

    anchorElem.addEventListener('mousemove', onMouseMove);
    anchorElem.addEventListener('mouseleave', onMouseLeave);
    return () => {
      anchorElem.removeEventListener('mousemove', onMouseMove);
      anchorElem.removeEventListener('mouseleave', onMouseLeave);
    };
  }, [editor, anchorElem]);

  const handleCopy = useCallback(async () => {
    if (!hovered) return;
    const text = editor.read(() => {
      const node = $getNodeByKey(hovered.key);
      return node ? node.getTextContent() : null;
    });
    if (text == null) return;
    try {
      await writeClipboardViaBridge(text);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 400);
    } catch {
      // noop – bridge handles fallback
    }
  }, [editor, hovered]);

  if (!hovered) return null;

  return createPortal(
    <button
      type="button"
      aria-label={copied ? 'Copied!' : 'Copy code'}
      title={copied ? 'Copied!' : 'Copy code'}
      onClick={handleCopy}
      className="absolute z-10 p-1.5 rounded bg-muted hover:bg-background border"
      style={{ top: hovered.top + 4, right: hovered.right + 4 }}
    >
      {copied ? (
        <Check className="w-3.5 h-3.5 text-success" />
      ) : (
        <Clipboard className="w-3.5 h-3.5 text-muted-foreground" />
      )}
    </button>,
    anchorElem
  );
}
