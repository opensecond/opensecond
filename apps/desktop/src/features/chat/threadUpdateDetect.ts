import type { ChatMsg, Issue, MessageRef } from "@/api/types.ts";
import { hasIncidentReportBlock } from "./opsBlocks.ts";

export interface ParsedLegacyRollup {
  parsedTitle: string | null;
  parsedVerb: string | null;
  rawBody: string;
  realWords: string | null;
}

const LEGACY_THREAD_RE =
  /^Thread\s+"([^"]+)"\s+(finished|is blocked|needs your decision|was stopped|stopped|failed|is stuck|updated)(?::\s*([\s\S]*)|\.?\s*)$/i;

const BARE_DONE_RE = /^(?:done|finished)\.?$/i;

function stripTrailingPeriod(value: string): string {
  return value.trim().replace(/\.+$/, "").trim().toLowerCase();
}

function escapeRegExp(value: string): string {
  return value.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

export function threadRefOf(msg: ChatMsg): MessageRef | undefined {
  return msg.refs?.find((r) => r.kind === "thread" && (r.room != null || r.task != null));
}

/** Whether a chat message represents a parent-chat thread update (roll-up) rendered as one row or card. */
export function isThreadUpdate(m: ChatMsg): boolean {
  if (m.mine || hasIncidentReportBlock(m.blocks)) return false;
  return m.rollup != null || (Boolean(m.event) && Boolean(threadRefOf(m)));
}

/** Strips legacy `Thread "<title>" <verb>:` and `<key> <verb>:` wrappers and drops empty/"Done"/title-only bodies. */
export function parseLegacyRollupText(text: string, fallbackTitle?: string | null, key?: string | null): ParsedLegacyRollup {
  const trimmed = text.trim();
  let parsedTitle: string | null = null;
  let parsedVerb: string | null = null;
  let rawBody = trimmed;

  const legacyMatch = LEGACY_THREAD_RE.exec(trimmed);
  if (legacyMatch) {
    parsedTitle = legacyMatch[1]!.trim() || null;
    parsedVerb = legacyMatch[2]!.toLowerCase();
    rawBody = (legacyMatch[3] ?? "").trim();
  } else if (key?.trim()) {
    const keyRe = new RegExp(
      `^${escapeRegExp(key.trim())}\\s+(done|finished|blocked|ask|needs your decision|stopped|failed|stuck|updated)(?::\\s*([\\s\\S]*)|\\.?\\s*)$`,
      "i",
    );
    const keyMatch = keyRe.exec(trimmed);
    if (keyMatch) {
      parsedVerb = keyMatch[1]!.toLowerCase();
      rawBody = (keyMatch[2] ?? "").trim();
    }
  }

  const normalizedBody = stripTrailingPeriod(rawBody);
  const matchesFallbackTitle = Boolean(fallbackTitle && normalizedBody && normalizedBody === stripTrailingPeriod(fallbackTitle));
  const matchesParsedTitle = Boolean(parsedTitle && normalizedBody && normalizedBody === stripTrailingPeriod(parsedTitle));
  const realWords = !rawBody || BARE_DONE_RE.test(rawBody) || matchesFallbackTitle || matchesParsedTitle ? null : rawBody;

  return { parsedTitle, parsedVerb, rawBody, realWords };
}

export function inferTriggerFromVerb(verb: string | null): string | null {
  if (!verb) return null;
  if (verb === "finished" || verb === "done") return "done";
  if (verb === "needs your decision" || verb === "ask") return "ask";
  if (verb === "is blocked" || verb === "blocked" || verb === "is stuck" || verb === "stuck" || verb === "failed") return "blocked";
  if (verb === "was stopped" || verb === "stopped") return "stopped";
  if (verb === "updated") return "plan_step";
  return null;
}

export function findMatchedIssue(
  issues: readonly Issue[] | undefined,
  taskId: number | null,
  threadRoomId: number | null,
): Issue | undefined {
  if (!issues || issues.length === 0) return undefined;
  if (taskId != null) {
    const byTask = issues.find((i) => i.id === taskId);
    if (byTask) return byTask;
  }
  if (threadRoomId != null) {
    return issues.find((i) => i.threadRoom === threadRoomId);
  }
  return undefined;
}

export function threadUpdateTrigger(m: ChatMsg, matchedIssue?: Issue): string {
  const ref = threadRefOf(m);
  const rawTitle = m.rollup?.title ?? ref?.title ?? matchedIssue?.title ?? null;
  return (
    m.rollup?.trigger ??
    ref?.trigger ??
    inferTriggerFromVerb(parseLegacyRollupText(m.text, rawTitle, m.rollup?.key ?? null).parsedVerb) ??
    "done"
  ).toLowerCase();
}

function hasKey(a?: string | null, b?: string | null, c?: string | null, d?: string | null): boolean {
  return Boolean((a || b || c || d)?.trim());
}

export function hasUpdateAttachments(m: ChatMsg, matchedIssue: Issue | undefined): boolean {
  if (m.files?.some((f) => hasKey(f.url, f.name))) return true;
  if (m.refs?.some((r) => r.kind !== "thread" && hasKey(r.url, r.name, r.title, r.label))) return true;
  if (matchedIssue?.artifacts?.some((a) => hasKey(a.url, a.name))) return true;
  return false;
}

export interface LatestAskMap {
  byTask: Map<number, number>;
  byRoom: Map<number, number>;
}

export function latestAskIdByThread(chat: readonly ChatMsg[]): LatestAskMap {
  const byTask = new Map<number, number>();
  const byRoom = new Map<number, number>();
  for (const m of chat) {
    if (!isThreadUpdate(m) || threadUpdateTrigger(m) !== "ask") continue;
    const ref = threadRefOf(m);
    const taskId = m.rollup?.task ?? ref?.task ?? null;
    const roomId = m.rollup?.room ?? ref?.room ?? null;
    if (taskId != null) byTask.set(taskId, m.id);
    if (roomId != null) byRoom.set(roomId, m.id);
  }
  return { byTask, byRoom };
}

export function isLatestAskInTimeline(m: ChatMsg, latest: LatestAskMap): boolean {
  if (!isThreadUpdate(m) || threadUpdateTrigger(m) !== "ask") return true;
  const ref = threadRefOf(m);
  const taskId = m.rollup?.task ?? ref?.task ?? null;
  const roomId = m.rollup?.room ?? ref?.room ?? null;
  if (taskId != null && latest.byTask.get(taskId) !== m.id) return false;
  if (roomId != null && latest.byRoom.get(roomId) !== m.id) return false;
  return true;
}

/** Whether a thread update is a bare finished row eligible for folding when 3+ appear in a row. */
export function isFoldableFinishedUpdate(m: ChatMsg, issues?: readonly Issue[]): boolean {
  if (!isThreadUpdate(m)) return false;
  if (m.blocks?.some((b) => b.kind === "decision")) return false;
  const threadRef = threadRefOf(m);
  const taskId = m.rollup?.task ?? threadRef?.task ?? null;
  const roomId = m.rollup?.room ?? threadRef?.room ?? null;
  const matchedIssue = findMatchedIssue(issues, taskId, roomId);
  const rawTitle = m.rollup?.title ?? threadRef?.title ?? matchedIssue?.title ?? null;
  const parsed = parseLegacyRollupText(m.text, rawTitle, m.rollup?.key ?? null);
  const trigger = (m.rollup?.trigger ?? threadRef?.trigger ?? inferTriggerFromVerb(parsed.parsedVerb) ?? "done").toLowerCase();
  if (trigger !== "done") return false;
  if (parsed.realWords !== null) return false;
  return !hasUpdateAttachments(m, matchedIssue);
}
