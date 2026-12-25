import {
  TRANSFORMERS,
  CHECK_LIST,
  CODE,
  type Transformer,
} from '@lexical/markdown';
import { HeadingNode, QuoteNode } from '@lexical/rich-text';
import { ListNode, ListItemNode } from '@lexical/list';
import { CodeNode, CodeHighlightNode } from '@lexical/code';
import { LinkNode } from '@lexical/link';
import { TableNode, TableRowNode, TableCellNode } from '@lexical/table';
import { ImageNode, IMAGE_TRANSFORMER } from './nodes/image-node';
import {
  PrCommentNode,
  PR_COMMENT_TRANSFORMER,
  PR_COMMENT_EXPORT_TRANSFORMER,
} from './nodes/pr-comment-node';
import { TABLE_TRANSFORMER } from './transformers/table-transformer';

/** The node types the WYSIWYG editor registers. */
export const EDITOR_NODES = [
  HeadingNode,
  QuoteNode,
  ListNode,
  ListItemNode,
  CodeNode,
  CodeHighlightNode,
  LinkNode,
  ImageNode,
  PrCommentNode,
  TableNode,
  TableRowNode,
  TableCellNode,
];

/** Markdown transformers, in priority order, for import and export. */
export const EDITOR_TRANSFORMERS: Transformer[] = [
  TABLE_TRANSFORMER,
  IMAGE_TRANSFORMER,
  PR_COMMENT_EXPORT_TRANSFORMER, // Export transformer for DecoratorNode (must be before import transformer)
  PR_COMMENT_TRANSFORMER, // Import transformer for fenced code block
  CODE,
  // Not in TRANSFORMERS. Without it `- [ ] todo` is a bullet whose text starts
  // with `[ ]`, which lexical 0.54 escapes on export (`- [ &#93; todo`).
  CHECK_LIST,
  ...TRANSFORMERS,
];
