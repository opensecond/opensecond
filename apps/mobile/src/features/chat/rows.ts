import type { ChatMsg, ChatQuote, GroupEventBlock, Issue } from "@/api";
import { isLegacyRecheckMessage } from "./decisionCards";
import { getGroupEventBlock } from "./groupEvents";
import { hasIncidentReportBlock } from "./opsBlocks";
import { normalizeQuoteExcerpt } from "./quoteSelection";
import { isFoldableFinishedUpdate, isLatestAskInTimeline, latestAskIdByThread } from "./threadUpdates";

// The chat as rows: each message on its own, group event pills standalone, every run of the server's event lines folded
// into one, 3+ consecutive bare finished thread updates folded into one expandable row, a time over a row when 15
// minutes passed since the one before (as Messages does).

export type Row =
  | { kind: "message"; key: string; msg: ChatMsg; stamp: Date | null; isLatestAskForThread?: boolean }
  | { kind: "threadUpdateFold"; key: string; msgs: ChatMsg[]; ids: number[]; stamp: Date | null }
  | { kind: "groupEvent"; key: string; msg: ChatMsg; block: GroupEventBlock; stamp: Date | null }
  | { kind: "events"; key: string; text: string; ids: number[]; stamp: Date | null };

const gapMs = 15 * 60_000;
const EVENT_LINE_RE = /^- \[(\w+)\] (.*)$/;
const IGNORED_EVENT_KINDS = new Set(["rollup", "link"]);

/** Whether an event message is a structured child thread roll-up (kept standalone, never batched). */
export function isRollup(m: ChatMsg): boolean {
  return m.rollup != null || Boolean(m.refs?.some((r) => r.kind === "thread")) || hasIncidentReportBlock(m.blocks);
}

/** Whether `text` contains at least one structured `- [kind] ...` event line. */
export function hasStructuredEventLines(text: string): boolean {
  return text.split(/\r?\n/).some((raw) => EVENT_LINE_RE.test(raw));
}

/** True when all structured event lines are `rollup`/`link` (already represented by thread update rows). */
export function isIgnoredEventOnly(text: string): boolean {
  return hasStructuredEventLines(text) && eventLines(text).length === 0;
}

export function buildRows(chat: readonly ChatMsg[], issues?: readonly Issue[]): Row[] {
  const out: Row[] = [];
  const latestAsk = latestAskIdByThread(chat);
  let last: number | null = null;
  for (const m of chat) {
    if (isLegacyRecheckMessage(m)) continue;
    const at = m.at ? Date.parse(m.at) : NaN;
    const prev = out.at(-1);
    const stamp = Number.isNaN(at) || (last !== null && at - last <= gapMs) ? null : new Date(at);
    const groupBlock = getGroupEventBlock(m);
    if (groupBlock) {
      out.push({ kind: "groupEvent", key: String(m.id), msg: m, block: groupBlock, stamp });
      if (!Number.isNaN(at)) last = at;
      continue;
    }
    const eventRow = Boolean(m.event) && !isRollup(m);
    if (eventRow && isIgnoredEventOnly(m.text)) {
      continue;
    }
    if (eventRow && prev?.kind === "events") {
      out[out.length - 1] = { ...prev, text: `${prev.text}\n${m.text}`, ids: [...prev.ids, m.id] };
    } else {
      out.push(
        eventRow
          ? { kind: "events", key: String(m.id), text: m.text, ids: [m.id], stamp }
          : isLatestAskInTimeline(m, latestAsk)
            ? { kind: "message", key: String(m.id), msg: m, stamp }
            : { kind: "message", key: String(m.id), msg: m, stamp, isLatestAskForThread: false },
      );
    }
    if (!Number.isNaN(at)) last = at;
  }
  return foldFinishedThreadUpdates(out, issues);
}

function foldFinishedThreadUpdates(rows: Row[], issues?: readonly Issue[]): Row[] {
  const folded: Row[] = [];
  let i = 0;
  while (i < rows.length) {
    const row = rows[i]!;
    if (row.kind === "message" && isFoldableFinishedUpdate(row.msg, issues)) {
      let end = i + 1;
      while (end < rows.length) {
        const next = rows[end]!;
        if (next.kind === "message" && isFoldableFinishedUpdate(next.msg, issues)) end += 1;
        else break;
      }
      if (end - i >= 3) {
        const run = rows.slice(i, end) as Extract<Row, { kind: "message" }>[];
        folded.push({
          kind: "threadUpdateFold",
          key: `fold-${run[0]!.msg.id}`,
          msgs: run.map((r) => r.msg),
          ids: run.map((r) => r.msg.id),
          stamp: run[0]!.stamp,
        });
      } else {
        for (let j = i; j < end; j += 1) folded.push(rows[j]!);
      }
      i = end;
      continue;
    }
    folded.push(row);
    i += 1;
  }
  return folded;
}

export interface EventLine {
  kind: string;
  text: string;
}

/** The server writes what it told OpenSecond as "- [kind] text" lines; skips `rollup`/`link` lines. */
export function eventLines(text: string): EventLine[] {
  return text.split(/\r?\n/).flatMap((raw) => {
    const m = EVENT_LINE_RE.exec(raw);
    if (!m || IGNORED_EVENT_KINDS.has(m[1]!)) return [];
    return [{ kind: m[1]!, text: m[2]! }];
  });
}

/** "checkin" reads "check-in", "new_mail" "new mail". */
const eventName = (kind: string): string => (kind === "checkin" ? "check-in" : kind.replace(/_/g, " "));

/** "1 check-in · 2 notes": each kind once, in the order they came, counted. */
export function eventSummary(lines: readonly EventLine[]): string {
  const counts = new Map<string, number>();
  for (const l of lines) counts.set(eventName(l.kind), (counts.get(eventName(l.kind)) ?? 0) + 1);
  return [...counts]
    .map(([name, n]) =>
      n === 1 || name.endsWith("s") ? `${n} ${name}` : name.endsWith("y") ? `${n} ${name.slice(0, -1)}ies` : `${n} ${name}s`,
    )
    .join(" · ");
}

/** A run of events' quiet line: `Juniper noticed · 1 check-in · 2 notes`, said by who noticed them. */
export function noticedLine(noticer: string, summary: string): string {
  return `${noticer} noticed · ${summary}`;
}

/** A message as a reply quotes it: who, when, a short preview, its first picture or video. */
export function quoteOf(m: ChatMsg): ChatQuote {
  return { id: m.id, mine: m.mine, at: m.at ?? null, text: m.text.slice(0, 160), file: m.files?.find((f) => f.kind !== "file") ?? null };
}

/** A message as a reply quotes a user-selected excerpt: who, when, the exact excerpt (`quoted: true`), and its first picture or video. */
export function quoteExcerptOf(m: ChatMsg, excerpt: string): ChatQuote | null {
  if (m.event) return null;
  const text = normalizeQuoteExcerpt(excerpt);
  if (text === null) return null;
  return {
    id: m.id,
    mine: m.mine,
    at: m.at ?? null,
    text,
    file: m.files?.find((f) => f.kind !== "file") ?? null,
    quoted: true,
  };
}
