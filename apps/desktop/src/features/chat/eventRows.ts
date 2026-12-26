import type { ChatMsg, GroupEventBlock, Issue } from "@/api/types.ts";
import { isLegacyRecheckMessage } from "./decisionCards.ts";
import { getGroupEventBlock } from "./groupInfoModel.ts";
import { hasIncidentReportBlock } from "./opsBlocks.ts";
import { isFoldableFinishedUpdate, isLatestAskInTimeline, latestAskIdByThread } from "./threadUpdateDetect.ts";

/**
 * Chat timeline row: standalone messages (including structured thread roll-ups), folded runs of 3+ bare finished
 * thread updates, standalone centered GroupEvent pills, or folded runs of consecutive server event notifications.
 */
export type Row =
  | { kind: "message"; key: string; msg: ChatMsg; stamp: Date | null; isLatestAskForThread?: boolean }
  | { kind: "threadUpdateFold"; key: string; msgs: ChatMsg[]; ids: number[]; stamp: Date | null }
  | { kind: "groupEvent"; key: string; msg: ChatMsg; block: GroupEventBlock; stamp: Date | null }
  | { kind: "events"; key: string; text: string; ids: number[]; stamp: Date | null };

export interface EventLine {
  kind: string;
  text: string;
}

const GAP_MS = 15 * 60_000;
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

/** Folds consecutive non-rollup `message.event` rows into collapsible event batches, folds 3+ bare finished updates, and computes 15m timestamps. */
export function buildRows(chat: readonly ChatMsg[], issues?: readonly Issue[]): Row[] {
  const out: Row[] = [];
  const latestAsk = latestAskIdByThread(chat);
  let last: number | null = null;
  for (const m of chat) {
    if (isLegacyRecheckMessage(m)) continue;
    const at = m.at ? Date.parse(m.at) : NaN;
    const prev = out.at(-1);
    const stamp = Number.isNaN(at) || (last !== null && at - last <= GAP_MS) ? null : new Date(at);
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

/** Parses server event lines formatted as `- [kind] text`, ignoring non-matching lines and `rollup`/`link` entries. */
export function eventLines(text: string): EventLine[] {
  return text.split(/\r?\n/).flatMap((raw) => {
    const match = EVENT_LINE_RE.exec(raw);
    if (!match || IGNORED_EVENT_KINDS.has(match[1]!)) return [];
    return [{ kind: match[1]!, text: match[2]! }];
  });
}

const eventName = (kind: string): string => (kind === "checkin" ? "check-in" : kind.replace(/_/g, " "));

/** Formats counted event kinds in order of appearance, e.g. `1 check-in · 2 notes`. */
export function eventSummary(lines: readonly EventLine[]): string {
  const counts = new Map<string, number>();
  for (const line of lines) {
    const name = eventName(line.kind);
    counts.set(name, (counts.get(name) ?? 0) + 1);
  }
  return [...counts]
    .map(([name, n]) =>
      n === 1 || name.endsWith("s") ? `${n} ${name}` : name.endsWith("y") ? `${n} ${name.slice(0, -1)}ies` : `${n} ${name}s`,
    )
    .join(" · ");
}

/** Formats the quiet centered event header line, e.g. `Ember noticed · 1 check-in · 2 notes`. */
export function noticedLine(noticer: string, summary: string): string {
  return `${noticer} noticed · ${summary}`;
}
