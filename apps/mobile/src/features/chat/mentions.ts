import {
  FSI,
  NBSP,
  PDI,
  RTL_RE,
  extractActiveMentionQuery,
  filterMentionCandidates,
  findMentionSpans as coreFindMentionSpans,
  formatMentionToken,
  handleOf,
  maskCodeSpans,
  stripMentionMarks,
  wireMentionToken,
} from "@opensecond/content-core/mentions";
import type { AgentAvailabilityStatus, AgentMode, AgentRow, ChatMsg, ExternalConnection, ScopeAgent } from "@/api";

export { FSI, NBSP, PDI, RTL_RE, formatMentionToken, handleOf, stripMentionMarks, wireMentionToken };

/** One name the `@` typeahead offers: an Agent or a person, in the Scope already or elsewhere in the Space. */
export interface MentionCandidate {
  /** The Agent's id, or the person's address. */
  id: string;
  name: string;
  kind: "agent" | "person";
  /** In this Scope already (its roster, or a person let into it); else one of the Space's other Agents. */
  here: boolean;
  /** What goes after the `@`: the name with dashes for spaces, as the server reads a mention. */
  handle: string;
  /** Optional W13 metadata from `/api/rooms/{id}/mention-candidates`. */
  mode?: AgentMode;
  isLead?: boolean;
  isGuest?: boolean;
  homeSpaceName?: string;
  role?: string | null;
  availabilityStatus?: AgentAvailabilityStatus;
  defaultSharePastMessages?: boolean;
  fromServer?: boolean;
}

const STRONG_LETTER_RE = /[A-Za-z\u00C0-\u024F\u0590-\u08FF\uFB1D-\uFDFF\uFE70-\uFEFC]/;

type MentionEntry = Pick<MentionCandidate, "id" | "name" | "kind" | "handle">;

export interface MentionSpan<T extends MentionEntry = MentionCandidate> {
  start: number;
  end: number;
  raw: string;
  candidate: T;
}

function wordPattern(name: string): string {
  return name
    .trim()
    .split(/[\s\u00A0-]+/)
    .filter(Boolean)
    .map(escape)
    .join("[ \\u00A0-]+");
}

/** Finds all known `@name` / `@handle` spans in `text`, longest name first. */
export function findMentionSpans<T extends MentionEntry>(text: string, candidates: readonly T[]): MentionSpan<T>[] {
  if (!text || candidates.length === 0) return [];
  const unique: T[] = [];
  const seen = new Set<string>();
  for (const c of candidates) {
    const idKey = `${c.kind}:${c.id}`;
    if (seen.has(idKey)) continue;
    seen.add(idKey);
    unique.push(c);
  }
  return coreFindMentionSpans(text, unique).map((span) => ({
    start: span.start,
    end: span.end,
    raw: span.raw,
    candidate: span.entry,
  }));
}

/** Rewrites every known tag in `text` to its canonical NBSP / FSI-PDI form, strips orphaned marks, and shifts `caret`. */
export function tidyMentionText<T extends MentionEntry>(
  text: string,
  candidates: readonly T[],
  caret = text.length,
  keepTogether: (name: string) => boolean = (name) => name.length < 25,
): { text: string; caret: number } {
  const spans = findMentionSpans(text, candidates);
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
    const replacement = formatMentionToken(span.candidate.name, {
      keepTogether: keepTogether(span.candidate.name),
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

/** Text direction from the first strong letter after stripping mention tags. */
export function mentionDirection(text: string, spans: readonly { start: number; end: number }[]): "rtl" | "ltr" {
  let bare = text;
  for (let i = spans.length - 1; i >= 0; i -= 1) {
    const s = spans[i]!;
    bare = bare.slice(0, s.start) + bare.slice(s.end);
  }
  const match = STRONG_LETTER_RE.exec(bare);
  return match && RTL_RE.test(match[0]) ? "rtl" : "ltr";
}

/** The `@` being typed at the end of `text` (or before `caret`): where it starts and what follows it, or null. */
export function mentionAt(
  text: string,
  caret = text.length,
  candidates?: readonly Pick<MentionCandidate, "name" | "id">[],
): { start: number; query: string } | null {
  const active = extractActiveMentionQuery(text, caret, candidates);
  return active ? { start: active.start, query: active.query } : null;
}

/**
 * The typeahead's names, best first: the Scope's Agents and the people let into it, then the Space's other Agents (the
 * owner's assistant as `main`, by `assistant`); each matched by `query` against its name, handle or id.
 */
export function mentionCandidates(
  query: string,
  roster: readonly ScopeAgent[],
  guests: readonly ExternalConnection[],
  agents: readonly AgentRow[] | null | undefined,
  assistant: string,
): MentionCandidate[] {
  const nameOf = (id: string, given?: string | null) =>
    id === "main" ? (given && given !== "Main" ? given : assistant) : given || agents?.find((a) => a.id === id)?.name || id;
  const agentHandle = (id: string, name: string) => (id === "main" && name === "Your assistant" ? "main" : handleOf(name));
  const out: MentionCandidate[] = [];
  const seen = new Set<string>();
  const add = (c: MentionCandidate) => {
    if (seen.has(`${c.kind}:${c.id}`)) return;
    seen.add(`${c.kind}:${c.id}`);
    out.push(c);
  };
  for (const a of roster) {
    const name = nameOf(a.agent, a.name);
    add({ id: a.agent, name, kind: "agent", here: true, handle: agentHandle(a.agent, name) });
  }
  for (const g of guests) {
    const name = g.name?.trim() || g.address;
    add({ id: g.address, name, kind: "person", here: true, handle: handleOf(g.name?.trim() || g.address.split("@")[0]!) });
  }
  const space = [{ id: "main", name: assistant }, ...(agents ?? []).filter((a) => a.id !== "main" && a.enabled)];
  for (const a of space) {
    const name = nameOf(a.id, a.name);
    add({ id: a.id, name, kind: "agent", here: false, handle: agentHandle(a.id, name) });
  }
  return filterMentionCandidates(out, query);
}

/** `text` with the `@` typed at `start` (and what follows it, up to `caret`) as the chosen mention and a space after it. */
export function insertMention(text: string, start: number, tokenOrHandle: string, caret = text.length): string {
  const token = tokenOrHandle.startsWith("@") || tokenOrHandle.startsWith(`${FSI}@`) ? tokenOrHandle : `@${tokenOrHandle}`;
  const rest = text.slice(caret);
  const eat = rest.startsWith(" ") ? 1 : 0;
  return `${text.slice(0, start)}${token} ${rest.slice(eat)}`;
}

/**
 * Computes the next draft text and caret after a text edit in the mobile composer:
 * - One Backspace (or range delete) touching a mention removes the whole tag and collapses an adjacent space.
 * - Typing punctuation right after an auto-inserted trailing space replaces that space with the punctuation.
 * - Normal edits / pastes normalize any typed or legacy hyphenated tags into NBSP / FSI-PDI form.
 */
export function applyMentionTextChange<T extends MentionEntry>(
  prevText: string,
  nextText: string,
  candidates: readonly T[],
  autoSpacePos: number | null,
  keepTogether?: (name: string) => boolean,
): { text: string; selection: number; changedOutOfBand: boolean; autoSpacePos: number | null; removedNames: string[] } {
  let p = 0;
  const minLen = Math.min(prevText.length, nextText.length);
  while (p < minLen && prevText[p] === nextText[p]) p += 1;
  let s = 0;
  while (s < minLen - p && prevText[prevText.length - 1 - s] === nextText[nextText.length - 1 - s]) s += 1;
  const deletedStart = p;
  const deletedEnd = prevText.length - s;
  const inserted = nextText.slice(p, nextText.length - s);

  if (inserted === "" && deletedEnd > deletedStart) {
    const prevSpans = findMentionSpans(prevText, candidates);
    const hitSpans = prevSpans.filter(
      (span) =>
        (deletedStart < span.end && deletedEnd > span.start) ||
        (deletedStart === span.end && deletedEnd === span.end + 1 && prevText[span.end] === " "),
    );
    if (hitSpans.length > 0) {
      const cutStart = Math.min(deletedStart, ...hitSpans.map((m) => m.start));
      let cutEnd = Math.max(deletedEnd, ...hitSpans.map((m) => m.end));
      if ((cutStart === 0 || prevText[cutStart - 1] === " ") && prevText[cutEnd] === " ") cutEnd += 1;
      const after = prevText.slice(0, cutStart) + prevText.slice(cutEnd);
      const tidied = tidyMentionText(after, candidates, cutStart, keepTogether);
      return {
        text: tidied.text,
        selection: tidied.caret,
        changedOutOfBand: true,
        autoSpacePos: null,
        removedNames: hitSpans.map((span) => span.candidate.name),
      };
    }
  }

  if (
    inserted.length === 1 &&
    /^[,.?!:;)]$/.test(inserted) &&
    deletedStart === deletedEnd &&
    autoSpacePos === deletedStart &&
    prevText[deletedStart - 1] === " "
  ) {
    const after = prevText.slice(0, deletedStart - 1) + inserted + prevText.slice(deletedStart);
    const tidied = tidyMentionText(after, candidates, deletedStart, keepTogether);
    return { text: tidied.text, selection: tidied.caret, changedOutOfBand: true, autoSpacePos: null, removedNames: [] };
  }

  const tidied = tidyMentionText(nextText, candidates, p + inserted.length, keepTogether);
  return {
    text: tidied.text,
    selection: tidied.caret,
    changedOutOfBand: tidied.text !== nextText,
    autoSpacePos: null,
    removedNames: [],
  };
}

/** Keeps selection edges outside any mention span so taps/caret never land inside a tag. */
export function snapSelectionOutsideMentions(
  start: number,
  end: number,
  prev: [number, number] | null,
  spans: readonly { start: number; end: number }[],
): { start: number; end: number; snapped: boolean } {
  let a = start;
  let b = end;
  const moveEdge = (x: number, p: [number, number] | null, g: { start: number; end: number }) => {
    if (p && p[0] === p[1]) {
      if (p[0] === g.start && x <= g.start + 2) return g.end;
      if (p[0] === g.end && x >= g.end - 2) return g.start;
    }
    return x - g.start < g.end - x ? g.start : g.end;
  };
  for (const g of spans) {
    if (a === b) {
      if (a > g.start && a < g.end) a = b = moveEdge(a, prev, g);
    } else {
      if (a > g.start && a < g.end) a = g.start;
      if (b > g.start && b < g.end) b = g.end;
    }
  }
  const lo = Math.min(a, b);
  const hi = Math.max(a, b);
  return { start: lo, end: hi, snapped: lo !== start || hi !== end };
}

/** Clean text sent to the server: dashed handles for safe names, strips NBSP/FSI/PDI, maps unnamed default assistant to `@main`. */
export function prepareMentionTextForSend(text: string, candidates: readonly MentionCandidate[]): string {
  const spans = findMentionSpans(text, candidates);
  if (spans.length === 0) return stripMentionMarks(text).trim();
  let out = "";
  let cursor = 0;
  for (const span of spans) {
    out += text.slice(cursor, span.start) + wireMentionToken(span.candidate);
    cursor = span.end;
  }
  out += text.slice(cursor);
  return stripMentionMarks(out).trim();
}

/**
 * Who an Agent's reply answers: the person who `@mention`ed it in the message just before (yours: "you"), for the
 * `replying to @…` line; null when nothing mentioned it.
 */
export function replyingTo(messages: readonly ChatMsg[], index: number, handles: readonly string[]): string | null {
  const reply = messages[index];
  if (!reply || reply.mine || reply.event) return null;
  for (let i = index - 1; i >= 0; i -= 1) {
    const before = messages[i]!;
    if (before.event) continue;
    if (!before.mine) return null;
    const said = stripMentionMarks(maskCodeSpans(before.text)).toLowerCase();
    const named = handles.some((h) => {
      const pattern = wordPattern(h.toLowerCase());
      if (!pattern) return false;
      return new RegExp(`(^|[^\\p{L}\\p{N}_.])@${pattern}(?![\\p{L}\\p{N}_-])`, "u").test(said);
    });
    return named ? "you" : null;
  }
  return null;
}

function escape(text: string): string {
  return text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

/** Finds all candidates currently mentioned in `text`, preserving first-seen order without duplicates. */
export function extractMentions(text: string, candidates: readonly MentionCandidate[]): MentionCandidate[] {
  const seen = new Set<string>();
  const out: MentionCandidate[] = [];
  for (const span of findMentionSpans(text, candidates)) {
    const key = `${span.candidate.kind}:${span.candidate.id}`;
    if (seen.has(key)) continue;
    seen.add(key);
    out.push(span.candidate);
  }
  return out;
}

/** Removes `@handle` (and a single adjacent space) from the draft. */
export function removeMentionHandle(text: string, handle: string): string {
  const pattern = wordPattern(handle);
  if (!pattern) return text;
  return text
    .replace(new RegExp(`(^|\\s)\\u2068?@${pattern}\\u2069?(?![\\p{L}\\p{N}_-])\\s?`, "giu"), "$1")
    .replace(/[ \t]{2,}/g, " ")
    .replace(/^\s+/, "");
}

/** Finds a trailing `@handle` (optionally followed by one space) at the end of `text` for atomic Backspace deletion. */
export function trailingMentionToken(text: string, handles: readonly string[]): { handle: string; start: number; end: number } | null {
  const clean = [...new Set(handles.map((h) => h.trim()).filter(Boolean))].sort((a, b) => b.length - a.length);
  for (const handle of clean) {
    const pattern = wordPattern(handle);
    if (!pattern) continue;
    const match = new RegExp(`(^|\\s)(\\u2068?@${pattern}\\u2069?)(\\s?)$`, "iu").exec(text);
    if (!match) continue;
    const leadLen = match[1]?.length ?? 0;
    return { handle, start: match.index + leadLen, end: text.length };
  }
  return null;
}
