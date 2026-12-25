export const NBSP = "\u00A0";
export const FSI = "\u2068";
export const PDI = "\u2069";
export const RTL_RE = /[\u0590-\u08FF\uFB1D-\uFDFF\uFE70-\uFEFC]/;
const STRONG_LETTER_RE = /[A-Za-z\u00C0-\u024F\u0590-\u08FF\uFB1D-\uFDFF\uFE70-\uFEFC]/;
const SIMPLE_HANDLE_NAME_RE = /^[\p{L}\p{N}_\- ]+$/u;

export interface MentionTagEntry {
  id: string;
  name: string;
}

/** Converts spaces in a display name into dashes for the server wire format. */
export function handleOf(name: string): string {
  return name.trim().replace(/\s+/g, "-");
}

/** Wire token sent to the server: `@Product-Designer` for safe names, spaced `@Dr. Ada` otherwise, `@main` for default assistant. */
export function wireMentionToken(entry: MentionTagEntry): string {
  if (entry.id === "main" && entry.name === "Your assistant") return "@main";
  const clean = entry.name.trim().replace(/^@/, "");
  return SIMPLE_HANDLE_NAME_RE.test(clean) ? `@${handleOf(clean)}` : `@${clean}`;
}

export interface MentionSpan<T extends MentionTagEntry = MentionTagEntry> {
  start: number;
  end: number;
  raw: string;
  entry: T;
}

function escapeRegExp(value: string): string {
  return value.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

/** Removes bidi isolate marks and converts non-breaking spaces back to plain spaces. */
export function stripMentionMarks(text: string): string {
  return text.replace(/[\u2068\u2069]/g, "").replace(/\u00A0/g, " ");
}

/** Normalizes `@Name`, `@Name-With-Dashes`, and bidi-isolated NBSP names to one lowercase lookup key. */
export function normalizeMentionKey(raw: string): string {
  return stripMentionMarks(raw)
    .trim()
    .replace(/^@/, "")
    .replace(/[ \u00A0-]+/g, " ")
    .toLowerCase();
}

function wordPattern(name: string): string {
  return name
    .trim()
    .split(/[\s\u00A0-]+/)
    .filter(Boolean)
    .map(escapeRegExp)
    .join("[ \\u00A0-]+");
}

export function maskCodeSpans(text: string): string {
  if (!text.includes("`")) return text;
  let out = "";
  let i = 0;
  while (i < text.length) {
    if (text[i] === "`") {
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
          close = idx + ticks;
          break;
        }
        search = idx + 1;
      }
      const end = close === -1 ? text.length : close;
      out += "`".repeat(end - i);
      i = end;
    } else {
      out += text[i]!;
      i += 1;
    }
  }
  return out;
}

/** Finds all known mention spans in `text`, longest name first. */
export function findMentionSpans<T extends MentionTagEntry>(text: string, entries: readonly T[]): MentionSpan<T>[] {
  if (!text || entries.length === 0) return [];
  const byKey = new Map<string, T>();
  const patternEntries: { raw: string; pattern: string }[] = [];
  const seenPattern = new Set<string>();
  const addPattern = (rawValue: string) => {
    const clean = rawValue.trim().replace(/^@/, "");
    const pattern = wordPattern(clean);
    if (pattern && !seenPattern.has(pattern.toLowerCase())) {
      seenPattern.add(pattern.toLowerCase());
      patternEntries.push({ raw: clean, pattern });
    }
  };
  const sorted = [...entries].sort((a, b) => b.name.length - a.name.length);
  for (const entry of sorted) {
    const key = normalizeMentionKey(entry.name);
    if (!key) continue;
    if (!byKey.has(key)) byKey.set(key, entry);
    addPattern(entry.name);
    if (entry.id && !entry.id.includes("@")) {
      const idKey = normalizeMentionKey(entry.id);
      if (idKey && !byKey.has(idKey)) byKey.set(idKey, entry);
      addPattern(entry.id);
    }
  }
  patternEntries.sort((a, b) => b.raw.length - a.raw.length);
  const patterns = patternEntries.map((item) => item.pattern);
  if (patterns.length === 0) return [];
  const masked = maskCodeSpans(text);
  const re = new RegExp(`(^|[^\\p{L}\\p{N}_.])(\\u2068?@(${patterns.join("|")})\\u2069?)(?![\\p{L}\\p{N}_-])`, "giu");
  const out: MentionSpan<T>[] = [];
  let match: RegExpExecArray | null;
  while ((match = re.exec(masked)) !== null) {
    const start = match.index + match[1]!.length;
    const raw = text.slice(start, start + match[2]!.length);
    const entry = byKey.get(normalizeMentionKey(match[3]!));
    if (entry) {
      out.push({ start, end: start + raw.length, raw, entry });
    }
    re.lastIndex = start + raw.length;
  }
  return out;
}

/** Exact characters stored in the draft for a tag (NBSP when kept together, FSI/PDI inside RTL text). */
export function formatMentionToken(name: string, options: { keepTogether: boolean; rtl: boolean }): string {
  const clean = name.trim().replace(/^@/, "");
  const body = `@${options.keepTogether ? clean.replace(/\s+/g, NBSP) : clean}`;
  return options.rtl ? `${FSI}${body}${PDI}` : body;
}

/** Keeps every known mention tag in its canonical NBSP / FSI-PDI form, strips orphaned marks, and shifts `caret`. */
export function tidyMentionText<T extends MentionTagEntry>(
  text: string,
  entries: readonly T[],
  caret = text.length,
  keepTogether: (name: string) => boolean = (name) => name.length < 25,
): { text: string; caret: number } {
  const spans = findMentionSpans(text, entries);
  const rtl = RTL_RE.test(text);
  let out = "";
  let cursor = 0;
  let delta = 0;
  const appendPlain = (end: number) => {
    if (end <= cursor) return;
    const rawSlice = text.slice(cursor, end);
    const cleaned = stripMentionMarks(rawSlice);
    out += cleaned;
    if (cleaned.length !== rawSlice.length) {
      if (caret >= end) {
        delta += cleaned.length - rawSlice.length;
      } else if (caret > cursor) {
        const prefixLen = caret - cursor;
        delta += stripMentionMarks(rawSlice.slice(0, prefixLen)).length - prefixLen;
      }
    }
  };
  for (const span of spans) {
    appendPlain(span.start);
    const replacement = formatMentionToken(span.entry.name, {
      keepTogether: keepTogether(span.entry.name),
      rtl,
    });
    out += replacement;
    if (caret >= span.end) delta += replacement.length - (span.end - span.start);
    else if (caret > span.start) delta += replacement.length - (caret - span.start);
    cursor = span.end;
  }
  appendPlain(text.length);
  return { text: out, caret: Math.max(0, Math.min(out.length, caret + delta)) };
}

/** Direction from the first strong letter after removing mention tags. */
export function mentionDirection(text: string, spans: readonly { start: number; end: number }[]): "rtl" | "ltr" {
  let bare = text;
  for (let i = spans.length - 1; i >= 0; i -= 1) {
    const span = spans[i]!;
    bare = bare.slice(0, span.start) + bare.slice(span.end);
  }
  const match = STRONG_LETTER_RE.exec(bare);
  return match && RTL_RE.test(match[0]) ? "rtl" : "ltr";
}

/** Finds a mention hit immediately before `caret` (or separated by one space) for single Backspace removal. */
export function hitMentionBackward<T extends MentionTagEntry>(
  text: string,
  caret: number,
  spans: readonly MentionSpan<T>[],
): MentionSpan<T> | null {
  return spans.find((g) => g.end === caret || (g.end === caret - 1 && text[caret - 1] === " ")) ?? null;
}

/** Finds a mention starting right at `caret` for single Forward Delete removal. */
export function hitMentionForward<T extends MentionTagEntry>(caret: number, spans: readonly MentionSpan<T>[]): MentionSpan<T> | null {
  return spans.find((g) => g.start === caret) ?? null;
}

/** Removes `[start, end)` and collapses an adjacent double/leading space cleanly. */
export function cutMentionRange(text: string, start: number, end: number): { text: string; caret: number } {
  let cutEnd = end;
  if ((start === 0 || text[start - 1] === " ") && text[cutEnd] === " ") cutEnd += 1;
  return { text: `${text.slice(0, start)}${text.slice(cutEnd)}`, caret: start };
}

/** Snaps caret/selection edges out of any mention interior. */
export function snapSelectionOutsideMentions(
  start: number,
  end: number,
  prev: [number, number] | null,
  spans: readonly { start: number; end: number }[],
  direction: "forward" | "backward" | "none" = "none",
): { start: number; end: number; snapped: boolean } {
  let a = start;
  let b = end;
  const moveEdge = (x: number, p: number | undefined, g: { start: number; end: number }) => {
    if (p == null) return x - g.start < g.end - x ? g.start : g.end;
    if (p <= g.start) return g.end;
    if (p >= g.end) return g.start;
    return x - g.start < g.end - x ? g.start : g.end;
  };
  for (const g of spans) {
    if (a === b) {
      if (a > g.start && a < g.end) a = b = moveEdge(a, prev?.[0], g);
    } else {
      if (a > g.start && a < g.end) a = direction === "backward" && prev && prev[0] <= g.start ? g.end : g.start;
      if (b > g.start && b < g.end) b = direction !== "backward" && prev && prev[1] >= g.end ? g.start : g.end;
    }
  }
  const lo = Math.min(a, b);
  const hi = Math.max(a, b);
  return { start: lo, end: hi, snapped: lo !== start || hi !== end };
}

/** Plain text sent to `/api/talk`: dashed handles for safe names, strips NBSP/FSI/PDI, maps unnamed default assistant to `@main`. */
export function prepareMentionTextForSend(text: string, entries?: readonly MentionTagEntry[]): string {
  if (!entries || entries.length === 0) return stripMentionMarks(text).trim();
  const spans = findMentionSpans(text, entries);
  if (spans.length === 0) return stripMentionMarks(text).trim();
  let out = "";
  let cursor = 0;
  for (const span of spans) {
    out += text.slice(cursor, span.start) + wireMentionToken(span.entry);
    cursor = span.end;
  }
  out += text.slice(cursor);
  return stripMentionMarks(out).trim();
}
