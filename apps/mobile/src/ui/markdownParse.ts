// The markdown OpenSecond and Claude write, read the way the reference client's chat reads it: paragraphs, lists, headings, quotes, fenced
// code, tables and rules as blocks; bold, italics, code, links, bare addresses and task numbers inside them.

import { CONTRACT_TASK_KEY_PREFIX, TASK_KEY_PREFIX } from "@/api/wire";
import { formatInlineMathText } from "./latexAst";
import { countPrecedingBackslashes, findBlockMathEnd, matchInlineMathAt } from "./mathDelimiters";

/** The task-key prefix of older servers: their keys stay in chat history and in what agents still write. */
const LEGACY_TASK_KEY_PREFIX = "OT-";

/**
 * What a task key in a message may start with, longest first: this build's own prefix, the contract's (what the server
 * writes) and the older one. A build with its own prefix still links the keys the server writes. Every prefix is
 * letters, digits and a dash (src/api/wire.ts), so each one is its own regex.
 */
export const TASK_REF_PREFIXES: readonly string[] = [...new Set([TASK_KEY_PREFIX, CONTRACT_TASK_KEY_PREFIX, LEGACY_TASK_KEY_PREFIX])].sort(
  (a, b) => b.length - a.length,
);

/** A task key at the start of what's left: a number from 1 up, not run into a following letter, digit or underscore. */
const taskRef = new RegExp(`^(?:${TASK_REF_PREFIXES.join("|")})([1-9]\\d*)(?![\\p{L}\\p{N}_])`, "u");

/** The letters a task key can start with, so the scan only tries the pattern where one may begin. */
const taskRefStarts = new Set(TASK_REF_PREFIXES.map((prefix) => prefix[0]));

export type Block =
  | { kind: "para"; text: string }
  | { kind: "item"; marker: string; depth: number; text: string }
  | { kind: "heading"; level: number; text: string }
  | { kind: "quote"; text: string }
  | { kind: "code"; lang: string; text: string }
  | { kind: "math"; text: string }
  | { kind: "table"; rows: string[][] }
  | { kind: "image"; url: string; alt: string }
  | { kind: "rule" };

export interface Span {
  text: string;
  bold?: boolean;
  italic?: boolean;
  code?: boolean;
  math?: boolean;
  display?: boolean;
  /** An address, or opensecond://task/<id> for a task number. */
  link?: string;
  /** An `@mention` of an Agent or a person, shown as a chip (with chat refs on). */
  mention?: boolean;
}

export interface BlockOptions {
  /** Two sentences a paragraph: a wall of text broken up, as the chat does with OpenSecond's answers. */
  split?: boolean;
  /** A paragraph's lines stay on their own lines, as typed (your own messages); otherwise they join, as markdown does. */
  breaks?: boolean;
}

/** "| a | b |" as its cells; the "|---|:--:|" divider as none. "\|" is a bar inside a cell, "<br>" a new line. */
export function tableCells(line: string): string[] | null {
  let t = line.trim();
  if (!t.startsWith("|")) return null;
  t = t.slice(1);
  if (t.endsWith("|") && !t.endsWith("\\|")) t = t.slice(0, -1);
  const cells = t
    .replace(/\\\|/g, "\u0002")
    .split("|")
    .map((c) =>
      c
        .replace(/\u0002/g, "|")
        .replace(/<br\s*\/?>/g, "\n")
        .trim(),
    );
  return cells.every((c) => c !== "" && /^[-: ]+$/.test(c)) ? [] : cells;
}

/** Masks inline code and inline math spans with equal-length `a` runs so sentence splitting never cuts inside them. */
function splitSentencesPreservingMath(joined: string): string[] {
  let masked = "";
  let i = 0;
  while (i < joined.length) {
    const ch = joined[i]!;
    if (ch === "`" && countPrecedingBackslashes(joined, i) % 2 === 0) {
      const end = joined.indexOf("`", i + 1);
      if (end > i + 1) {
        const len = end + 1 - i;
        masked += "a".repeat(len);
        i = end + 1;
        continue;
      }
    }
    if (ch === "$" || (ch === "\\" && (joined[i + 1] === "(" || joined[i + 1] === "["))) {
      const prev = i > 0 ? joined[i - 1]! : "";
      const math = matchInlineMathAt(joined, i, prev);
      if (math) {
        masked += "a".repeat(math.raw.length);
        i += math.raw.length;
        continue;
      }
    }
    masked += ch;
    i += 1;
  }

  const out: string[] = [];
  let cursor = 0;
  for (const match of masked.matchAll(/([.!?])(\s+)(?=[A-Z"“(\[])/g)) {
    const idx = match.index;
    if (idx === undefined) continue;
    const endPunct = idx + match[1]!.length;
    const nextStart = endPunct + match[2]!.length;
    out.push(joined.slice(cursor, endPunct));
    cursor = nextStart;
  }
  out.push(joined.slice(cursor));
  return out;
}

export function parseBlocks(text: string, options: BlockOptions = {}): Block[] {
  const out: Block[] = [];
  let para: string[] = [];
  let table: string[][] = [];
  let quote: string[] = [];
  let code: { lang: string; lines: string[] } | null = null;

  const flushPara = () => {
    const joined = para.join(options.breaks ? "\n" : " ").trim();
    para = [];
    if (joined === "") return;
    if (!options.split) {
      out.push({ kind: "para", text: joined });
      return;
    }
    const sentences = splitSentencesPreservingMath(joined);
    for (let i = 0; i < sentences.length; i += 2) out.push({ kind: "para", text: sentences.slice(i, i + 2).join(" ") });
  };
  const flushTable = () => {
    if (table.length > 0) out.push({ kind: "table", rows: table });
    table = [];
  };
  const flushQuote = () => {
    const q = quote.join("\n").trim();
    if (q !== "") out.push({ kind: "quote", text: q });
    quote = [];
  };

  const lines = text.split("\n");
  for (let idx = 0; idx < lines.length; idx += 1) {
    const raw = lines[idx]!;
    const line = raw.trim();
    if (code === null) {
      const quoted = /^>\s?(.*)$/.exec(line);
      if (quoted) {
        flushPara();
        flushTable();
        quote.push(quoted[1] ?? "");
        continue;
      }
    }
    flushQuote();
    if (line.startsWith("```") || line.startsWith("~~~")) {
      if (code !== null) {
        out.push({ kind: "code", lang: code.lang, text: code.lines.join("\n") });
        code = null;
      } else {
        flushPara();
        flushTable();
        code = { lang: line.slice(3).trim().toLowerCase(), lines: [] };
      }
      continue;
    }
    if (code !== null) {
      code.lines.push(raw);
      continue;
    }
    const mathBlock = findBlockMathEnd(lines, idx);
    if (mathBlock !== null) {
      flushPara();
      flushTable();
      out.push({ kind: "math", text: mathBlock.text });
      idx = mathBlock.endIndex;
      continue;
    }
    const row = tableCells(line);
    if (row !== null) {
      flushPara();
      if (row.length > 0) table.push(row);
      continue;
    }
    flushTable();
    if (line === "") {
      flushPara();
      continue;
    }
    const heading = /^(#{1,6})\s+(.+)$/.exec(line);
    if (heading) {
      flushPara();
      out.push({ kind: "heading", level: heading[1]!.length, text: heading[2]! });
      continue;
    }
    if (line === "---" || line === "***" || line === "___") {
      flushPara();
      out.push({ kind: "rule" });
      continue;
    }
    const image = /^!\[([^\]]*)\]\(([^)\s]+)\)$/.exec(line);
    if (image) {
      flushPara();
      out.push({ kind: "image", alt: image[1]!, url: image[2]! });
      continue;
    }
    const item = /^(?:[-•*]|(\d+)[.)])\s+(.+)$/.exec(line);
    if (item) {
      flushPara();
      const indent = raw.length - raw.trimStart().length;
      out.push({ kind: "item", marker: item[1] ? `${item[1]}.` : "•", depth: Math.min(Math.floor(indent / 2), 3), text: item[2]! });
      continue;
    }
    para.push(line);
  }
  flushPara();
  flushTable();
  flushQuote();
  // An unclosed fence (an answer still arriving) still shows.
  if (code !== null) out.push({ kind: "code", lang: code.lang, text: code.lines.join("\n") });
  return out;
}

export interface InlineOptions {
  /** A task key (task 123's) links to its task (opensecond://task/123), and an `@mention` is highlighted inline. */
  taskRefs?: boolean;
  /** Known mention display names or handles (supports multi-word names and legacy hyphenated handles). */
  mentionNames?: readonly string[];
}

/** An `@mention` as the server reads one: `@` and a name with dashes for spaces, not inside a word or an address. */
const mentionToken = /^@[\p{L}\p{N}][\p{L}\p{N}_-]*/u;

function escapeMention(text: string): string {
  return text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

function buildMentionRegex(mentionNames: readonly string[] | undefined): RegExp | null {
  const clean = [...new Set((mentionNames ?? []).map((n) => n.trim().replace(/^@/, "")).filter(Boolean))].sort(
    (a, b) => b.length - a.length,
  );
  if (clean.length === 0) return null;
  const alts = clean.map((name) =>
    name
      .split(/[\s\u00A0-]+/)
      .filter(Boolean)
      .map(escapeMention)
      .join("[ \\u00A0-]+"),
  );
  if (alts.length === 0) return null;
  return new RegExp(`^\\u2068?@(?:${alts.join("|")})\\u2069?(?![\\p{L}\\p{N}_-])`, "iu");
}

type Style = Omit<Span, "text">;

const word = /[\p{L}\p{N}_]/u;
const trailing = /[.,;:!?'"]+$/;

/** A run of text as styled spans, in order; their texts joined are the words shown. */
export function parseInline(text: string, options: InlineOptions = {}): Span[] {
  const spans: Span[] = [];
  const restrictToKnownMentions = options.mentionNames !== undefined;
  const mentionRe = options.taskRefs ? buildMentionRegex(options.mentionNames) : null;
  scan(text, {}, options.taskRefs ?? false, mentionRe, restrictToKnownMentions, spans);
  return merge(spans);
}

function scan(
  text: string,
  style: Style,
  taskRefs: boolean,
  mentionRe: RegExp | null,
  restrictToKnownMentions: boolean,
  out: Span[],
): void {
  let plain = "";
  const flush = () => {
    if (plain !== "") out.push({ ...style, text: plain });
    plain = "";
  };
  let i = 0;
  while (i < text.length) {
    const rest = text.slice(i);
    const before = i > 0 ? text[i - 1]! : "";
    const ch = text[i]!;

    if (ch === "`") {
      let ticks = 1;
      while (i + ticks < text.length && text[i + ticks] === "`") ticks += 1;
      const fence = "`".repeat(ticks);
      let close = -1;
      let search = i + ticks;
      while (search < text.length) {
        const idx = text.indexOf(fence, search);
        if (idx === -1) break;
        const beforeOk = idx === 0 || text[idx - 1] !== "`";
        const afterOk = idx + ticks >= text.length || text[idx + ticks] !== "`";
        if (beforeOk && afterOk) {
          close = idx;
          break;
        }
        search = idx + 1;
      }
      if (close > i + ticks) {
        flush();
        out.push({ ...style, code: true, text: text.slice(i + ticks, close) });
        i = close + ticks;
        continue;
      }
      plain += fence;
      i += ticks;
      continue;
    }
    if (ch === "$" || (ch === "\\" && (text[i + 1] === "(" || text[i + 1] === "["))) {
      const math = matchInlineMathAt(text, i, before);
      if (math) {
        flush();
        out.push({ ...style, math: true, ...(math.display ? { display: true } : {}), text: math.text });
        i += math.raw.length;
        continue;
      }
    }
    if (rest.startsWith("**") || rest.startsWith("__")) {
      const mark = rest.slice(0, 2);
      const end = text.indexOf(mark, i + 2);
      if (end > i + 2) {
        flush();
        scan(text.slice(i + 2, end), { ...style, bold: true }, taskRefs, mentionRe, restrictToKnownMentions, out);
        i = end + 2;
        continue;
      }
    }
    if (ch === "[") {
      const link = /^\[([^\]]+)\]\(([^)\s]+)\)/.exec(rest);
      if (link) {
        flush();
        scan(link[1]!, { ...style, link: link[2]! }, false, null, false, out);
        i += link[0].length;
        continue;
      }
    }
    if (style.link === undefined && (rest.startsWith("https://") || rest.startsWith("http://")) && !word.test(before)) {
      const raw = /^\S+/.exec(rest)![0];
      let url = raw.replace(trailing, "");
      // A closing bracket belongs to the address only when it opened one.
      while (url.endsWith(")") && (url.match(/\(/g)?.length ?? 0) < (url.match(/\)/g)?.length ?? 0))
        url = url.slice(0, -1).replace(trailing, "");
      flush();
      out.push({ ...style, link: url, text: url });
      i += url.length;
      continue;
    }
    if ((ch === "*" || ch === "_") && !word.test(before) && text[i + 1] !== ch && text[i + 1] !== undefined && text[i + 1] !== " ") {
      const end = closing(text, ch, i + 1);
      if (end > 0) {
        flush();
        scan(text.slice(i + 1, end), { ...style, italic: true }, taskRefs, mentionRe, restrictToKnownMentions, out);
        i = end + 1;
        continue;
      }
    }
    if (
      taskRefs &&
      (ch === "@" || (ch === "\u2068" && text[i + 1] === "@")) &&
      style.link === undefined &&
      !style.code &&
      !/[\p{L}\p{N}_.]/u.test(before)
    ) {
      if (mentionRe) {
        const knownMatch = mentionRe.exec(rest);
        if (knownMatch) {
          flush();
          out.push({ ...style, mention: true, text: knownMatch[0] });
          i += knownMatch[0].length;
          continue;
        }
      }
      if (!restrictToKnownMentions) {
        const atRest = ch === "\u2068" ? rest.slice(1) : rest;
        const mention = mentionToken.exec(atRest);
        if (mention) {
          const core = mention[0].replace(/[-_]+$/, "");
          const hasPdi = ch === "\u2068" && atRest[core.length] === "\u2069";
          const full = ch === "\u2068" ? `\u2068${core}${hasPdi ? "\u2069" : ""}` : core;
          flush();
          out.push({ ...style, mention: true, text: full });
          i += full.length;
          continue;
        }
      }
    }
    if (taskRefs && style.link === undefined && taskRefStarts.has(ch) && !/[\p{L}\p{N}_/-]/u.test(before)) {
      const ref = taskRef.exec(rest);
      if (ref) {
        flush();
        out.push({ ...style, link: `opensecond://task/${ref[1]}`, text: ref[0] });
        i += ref[0].length;
        continue;
      }
    }
    plain += ch;
    i += 1;
  }
  flush();
}

/** Where a single * or _ emphasis closes: a mark after a non-space, not inside a word. */
function closing(text: string, mark: string, from: number): number {
  for (let j = from + 1; j < text.length; j++) {
    if (text[j] !== mark) continue;
    if (text[j - 1] === " " || text[j + 1] === mark) continue;
    if (word.test(text[j + 1] ?? "")) continue;
    return j;
  }
  return -1;
}

function merge(spans: Span[]): Span[] {
  const out: Span[] = [];
  for (const s of spans) {
    const last = out.at(-1);
    if (
      last &&
      !last.math &&
      !s.math &&
      !last.mention &&
      !s.mention &&
      last.bold === s.bold &&
      last.italic === s.italic &&
      last.code === s.code &&
      last.link === s.link
    ) {
      last.text += s.text;
    } else {
      out.push({ ...s });
    }
  }
  return out;
}

/** The words alone: what a preview or a copy shows. */
export function plainText(text: string): string {
  return parseInline(text)
    .map((s) => (s.math ? formatInlineMathText(s.text) : s.text))
    .join("");
}

/** Right to left when the first letter is Arabic or Hebrew; digits, symbols and marks don't count. */
export function isRightToLeft(text: string): boolean {
  for (const ch of text) {
    const c = ch.codePointAt(0)!;
    if ((c >= 0x0590 && c <= 0x08ff) || (c >= 0xfb1d && c <= 0xfdff) || (c >= 0xfe70 && c <= 0xfeff)) return true;
    if ((c >= 0x41 && c <= 0x5a) || (c >= 0x61 && c <= 0x7a) || (c >= 0xc0 && c <= 0x24f)) return false;
  }
  return false;
}

/** A message as it pastes into WhatsApp or Slack: *bold*, links as "text (address)", no heading marks. */
export function copyText(markdown: string): string {
  return markdown
    .replace(/\*\*(.+?)\*\*/g, "*$1*")
    .replace(/\[([^\]]+)\]\(([^)]+)\)/g, (_, label: string, url: string) =>
      url.startsWith("mailto:") || url.includes(label) ? label : `${label} (${url})`,
    )
    .replace(/^#{1,6}\s+/gm, "");
}

/** Default maximum number of cached entries per AST tier (blocks and inline spans). */
export const MARKDOWN_CACHE_MAX_ENTRIES = 500;

interface LruEntry<T> {
  text: string;
  value: T;
}

class BoundedLruCache<T> {
  private readonly entries = new Map<string, LruEntry<T>>();
  private readonly maxEntries: number;
  hits = 0;
  misses = 0;

  constructor(maxEntries: number) {
    this.maxEntries = Math.max(1, Math.floor(maxEntries));
  }

  get(key: string, text: string): T | undefined {
    const entry = this.entries.get(key);
    if (entry === undefined) {
      this.misses += 1;
      return undefined;
    }
    if (entry.text !== text) {
      this.entries.delete(key);
      this.misses += 1;
      return undefined;
    }
    // Promote to most-recently-used position in O(1).
    this.entries.delete(key);
    this.entries.set(key, entry);
    this.hits += 1;
    return entry.value;
  }

  set(key: string, text: string, value: T): void {
    if (this.entries.has(key)) {
      this.entries.delete(key);
    }
    this.entries.set(key, { text, value });
    while (this.entries.size > this.maxEntries) {
      const oldest = this.entries.keys().next().value;
      if (oldest === undefined) break;
      this.entries.delete(oldest);
    }
  }

  clear(): void {
    this.entries.clear();
    this.hits = 0;
    this.misses = 0;
  }

  get size(): number {
    return this.entries.size;
  }
}

function fnv1a64Hex(text: string): string {
  let hash = 0xcbf29ce484222325n;
  for (let i = 0; i < text.length; i += 1) {
    hash ^= BigInt(text.charCodeAt(i));
    hash = (hash * 0x100000001b3n) & 0xffffffffffffffffn;
  }
  return hash.toString(16).padStart(16, "0");
}

function makeCacheKey(mode: string, text: string, cacheKey?: string): string {
  if (cacheKey !== undefined && cacheKey !== "") {
    return `k:${mode}:${cacheKey}`;
  }
  if (text.length <= 256) {
    return `c:${mode}:${text}`;
  }
  return `c:${mode}:${text.length}:${fnv1a64Hex(text)}:${text.slice(0, 64)}:${text.slice(-64)}`;
}

/** Builds a stable cache key from message identity and optional timestamp/version. */
export function buildMarkdownCacheKey(messageId?: number, version?: string | null): string | undefined {
  if (messageId === undefined) return undefined;
  return version ? `${messageId}:${version}` : String(messageId);
}

export interface MarkdownCacheStats {
  blockSize: number;
  inlineSize: number;
  blockHits: number;
  blockMisses: number;
  inlineHits: number;
  inlineMisses: number;
  maxEntries: number;
}

export interface MarkdownCacheConfig {
  maxEntries?: number;
  parseBlocksFn?: typeof parseBlocks;
  parseInlineFn?: typeof parseInline;
}

export interface MarkdownCache {
  getCachedBlocks(text: string, cacheKey?: string, options?: BlockOptions): readonly Block[];
  getCachedInline(text: string, cacheKey?: string, options?: InlineOptions): readonly Span[];
  clear(): void;
  stats(): MarkdownCacheStats;
}

/** Creates an isolated bounded LRU cache for parsed Markdown blocks and inline spans. */
export function createMarkdownCache(config: MarkdownCacheConfig = {}): MarkdownCache {
  const maxEntries = Math.max(1, Math.floor(config.maxEntries ?? MARKDOWN_CACHE_MAX_ENTRIES));
  const blocksFn = config.parseBlocksFn ?? parseBlocks;
  const inlineFn = config.parseInlineFn ?? parseInline;
  const blocks = new BoundedLruCache<readonly Block[]>(maxEntries);
  const inline = new BoundedLruCache<readonly Span[]>(maxEntries);

  return {
    getCachedBlocks(text: string, cacheKey?: string, options: BlockOptions = {}): readonly Block[] {
      const mode = `${options.split ? 1 : 0}${options.breaks ? 1 : 0}`;
      const key = makeCacheKey(mode, text, cacheKey);
      const cached = blocks.get(key, text);
      if (cached !== undefined) return cached;
      const parsed = blocksFn(text, options);
      blocks.set(key, text, parsed);
      return parsed;
    },

    getCachedInline(text: string, cacheKey?: string, options: InlineOptions = {}): readonly Span[] {
      const namesKey = options.mentionNames === undefined ? "*" : options.mentionNames.join("\u0000");
      const mode = `${options.taskRefs ? 1 : 0}:${namesKey}`;
      const key = makeCacheKey(mode, text, cacheKey);
      const cached = inline.get(key, text);
      if (cached !== undefined) return cached;
      const parsed = inlineFn(text, options);
      inline.set(key, text, parsed);
      return parsed;
    },

    clear(): void {
      blocks.clear();
      inline.clear();
    },

    stats(): MarkdownCacheStats {
      return {
        blockSize: blocks.size,
        inlineSize: inline.size,
        blockHits: blocks.hits,
        blockMisses: blocks.misses,
        inlineHits: inline.hits,
        inlineMisses: inline.misses,
        maxEntries,
      };
    },
  };
}

const defaultMarkdownCache = createMarkdownCache({ maxEntries: MARKDOWN_CACHE_MAX_ENTRIES });

/** Returns cached parsed blocks for `text`, keyed by stable `(messageId, updatedAt)` or bounded content hash. */
export function getCachedBlocks(text: string, cacheKey?: string, options: BlockOptions = {}): readonly Block[] {
  return defaultMarkdownCache.getCachedBlocks(text, cacheKey, options);
}

/** Returns cached parsed inline spans for `text`, keyed by stable `cacheKey` or bounded content hash. */
export function getCachedInline(text: string, cacheKey?: string, options: InlineOptions = {}): readonly Span[] {
  return defaultMarkdownCache.getCachedInline(text, cacheKey, options);
}

/** Clears the shared Markdown AST LRU cache (primarily for tests or memory pressure relief). */
export function clearMarkdownCache(): void {
  defaultMarkdownCache.clear();
}

/** Returns current hit/miss/size metrics for the shared Markdown AST LRU cache. */
export function getMarkdownCacheStats(): MarkdownCacheStats {
  return defaultMarkdownCache.stats();
}
