import {
  RTL_RE,
  findMentionSpans,
  formatMentionToken,
  stripMentionMarks,
  wireMentionToken,
  type MentionSpan,
  type MentionTagEntry,
} from "@opensecond/content-core/mentions";

export {
  FSI,
  NBSP,
  PDI,
  RTL_RE,
  findMentionSpans,
  formatMentionToken,
  handleOf,
  maskCodeSpans,
  normalizeMentionKey,
  stripMentionMarks,
  wireMentionToken,
  type MentionSpan,
  type MentionTagEntry,
} from "@opensecond/content-core/mentions";

const STRONG_LETTER_RE = /[A-Za-z\u00C0-\u024F\u0590-\u08FF\uFB1D-\uFDFF\uFE70-\uFEFC]/;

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
