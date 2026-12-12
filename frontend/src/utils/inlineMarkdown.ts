/**
 * A deliberately small markdown subset for short notes shown inline, such as
 * the agent's status on a kanban card: links, bare URLs, bold, italic and
 * code spans. Block syntax (headings, lists) is left as text, and formatting
 * does not nest. Anything richer belongs in the full editor.
 */
export type InlineToken =
  | { type: 'text'; text: string }
  | { type: 'link'; text: string; href: string }
  | { type: 'bold'; text: string }
  | { type: 'italic'; text: string }
  | { type: 'code'; text: string };

const PATTERN = new RegExp(
  [
    /`([^`\n]+)`/.source,
    /\[([^\]\n]+)\]\(([^)\s]+)\)/.source,
    /\*\*([^*\n]+)\*\*/.source,
    /(?<![\w*])\*([^*\s](?:[^*\n]*[^*\s])?)\*(?![\w*])/.source,
    /(?<!\w)_([^_\s](?:[^_\n]*[^_\s])?)_(?!\w)/.source,
    // Trailing punctuation is almost always the sentence's, not the URL's.
    /(https?:\/\/[^\s<>]*[^\s<>.,;:!?'")\]])/.source,
  ].join('|'),
  'g'
);

/** Only web links: an agent-written `javascript:` URL must not become one. */
export function isSafeHref(href: string): boolean {
  try {
    const { protocol } = new URL(href);
    return protocol === 'http:' || protocol === 'https:';
  } catch {
    return false;
  }
}

export function parseInlineMarkdown(source: string): InlineToken[] {
  const tokens: InlineToken[] = [];
  const pushText = (text: string) => {
    if (!text) return;
    const last = tokens[tokens.length - 1];
    if (last?.type === 'text') last.text += text;
    else tokens.push({ type: 'text', text });
  };

  let rest = 0;
  for (const m of source.matchAll(PATTERN)) {
    pushText(source.slice(rest, m.index));
    rest = m.index + m[0].length;
    const [whole, code, linkText, href, bold, star, underscore, url] = m;
    if (code !== undefined) tokens.push({ type: 'code', text: code });
    else if (linkText !== undefined) {
      if (isSafeHref(href)) tokens.push({ type: 'link', text: linkText, href });
      else pushText(whole);
    } else if (bold !== undefined) tokens.push({ type: 'bold', text: bold });
    else if (star !== undefined) tokens.push({ type: 'italic', text: star });
    else if (underscore !== undefined)
      tokens.push({ type: 'italic', text: underscore });
    else tokens.push({ type: 'link', text: url, href: url });
  }
  pushText(source.slice(rest));
  return tokens;
}
