import { CONTRACT_TASK_KEY_PREFIX, TASK_KEY_PREFIX } from "@/api/wire";
import {
  MARKDOWN_CACHE_MAX_ENTRIES,
  buildMarkdownCacheKey,
  copyText,
  createMarkdownParser,
  isRightToLeft,
  parseBlocks,
  tableCells,
  type Block,
  type BlockOptions,
  type InlineOptions,
  type MarkdownCache,
  type MarkdownCacheConfig,
  type MarkdownCacheStats,
  type Span,
} from "@opensecond/content-core/markdown";

/** The task-key prefix of older servers: their keys stay in chat history and in what agents still write. */
const LEGACY_TASK_KEY_PREFIX = "OT-";

/**
 * What a task key in a message may start with, longest first: this build's own prefix, the contract's (what the server
 * writes) and the older one. A build with its own prefix still links the keys the server writes.
 */
export const TASK_REF_PREFIXES: readonly string[] = [...new Set([TASK_KEY_PREFIX, CONTRACT_TASK_KEY_PREFIX, LEGACY_TASK_KEY_PREFIX])].sort(
  (a, b) => b.length - a.length,
);

const parser = createMarkdownParser({ taskRefPrefixes: TASK_REF_PREFIXES });

export const { parseInline, plainText, createMarkdownCache, getCachedBlocks, getCachedInline, clearMarkdownCache, getMarkdownCacheStats } =
  parser;

export {
  MARKDOWN_CACHE_MAX_ENTRIES,
  buildMarkdownCacheKey,
  copyText,
  isRightToLeft,
  parseBlocks,
  tableCells,
  type Block,
  type BlockOptions,
  type InlineOptions,
  type MarkdownCache,
  type MarkdownCacheConfig,
  type MarkdownCacheStats,
  type Span,
};
