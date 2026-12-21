import type { ChatMsg, PinnedMessage } from "@/api";

/** Human label for the author of a pinned message. */
export function pinnedAuthorLabel(entry: Pick<PinnedMessage, "mine">, assistantName?: string): string {
  if (entry.mine) return "You";
  const trimmed = assistantName?.trim();
  return trimmed && trimmed.length > 0 ? trimmed : "OpenSecond";
}

/** Single-line preview for a pinned message, falling back to its attachment name when empty. */
export function pinnedPreviewText(entry: Pick<PinnedMessage, "text" | "file">): string {
  const normalized = entry.text.replace(/\s+/g, " ").trim();
  if (normalized.length > 0) return normalized;
  const fileName = entry.file?.name?.trim();
  if (fileName && fileName.length > 0) return fileName;
  if (entry.file) return "Attachment";
  return "Pinned message";
}

/** Label shown on the pinned bar pill. */
export function pinnedCountLabel(count: number): string {
  return `${count} pinned`;
}

/** Whether tapping the main pinned bar jumps directly or opens the pinned list sheet. */
export function pinnedBarTapMode(count: number): "jump" | "sheet" {
  return count <= 1 ? "jump" : "sheet";
}

/** Whether `msg` is currently pinned, always returning false for event messages. */
export function isMessagePinned(msg: Pick<ChatMsg, "id" | "event" | "pinned">, pinnedIds?: ReadonlySet<number>): boolean {
  if (msg.event) return false;
  if (pinnedIds) return pinnedIds.has(msg.id);
  return Boolean(msg.pinned);
}

/** Clock label (`HH:MM`) for a pinned entry timestamp. */
export function formatPinnedClock(at?: string | null): string {
  if (!at) return "";
  const parsed = new Date(at);
  if (Number.isNaN(parsed.getTime())) return "";
  return parsed.toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" });
}

export interface ChatTopInsetParams {
  barsTop: number;
  hasConnectionPill?: boolean;
  connectionPillHeight?: number;
  hasRuntimeBar: boolean;
  runtimeBarHeight: number;
  hasThreadBar: boolean;
  threadBarHeight: number;
  pinnedCount: number;
  pinnedBarHeight: number;
  /** How far the top bar's veil takes to fade out under the last bar: the list starts below it. */
  veilFade?: number;
}

export interface ChatTopInsetLayout {
  effectiveConnectionHeight: number;
  effectiveRuntimeHeight: number;
  effectiveThreadHeight: number;
  effectivePinnedHeight: number;
  runtimeBarTop: number;
  threadBarTop: number;
  pinnedBarTop: number;
  /** Where the last of the floating bars ends: the veil holds down to here. */
  barsBottom: number;
  /** Where the list starts: under the bars and the veil's fade. */
  topInset: number;
}

/** Computes floating bar positions and cumulative list `topInset` without overlapping messages. */
export function computeChatTopInset(params: ChatTopInsetParams): ChatTopInsetLayout {
  const effectiveConnectionHeight = params.hasConnectionPill ? Math.max(params.connectionPillHeight || 36, 32) : 0;
  const effectiveRuntimeHeight = params.hasRuntimeBar ? Math.max(params.runtimeBarHeight || 36, 34) : 0;
  const effectiveThreadHeight = params.hasThreadBar ? params.threadBarHeight : 0;
  const effectivePinnedHeight = params.pinnedCount > 0 ? Math.max(params.pinnedBarHeight || 36, 36) : 0;
  const runtimeBarTop = params.barsTop + effectiveConnectionHeight;
  const threadBarTop = runtimeBarTop + effectiveRuntimeHeight;
  const pinnedBarTop = threadBarTop + effectiveThreadHeight;
  const barsBottom = pinnedBarTop + effectivePinnedHeight;
  return {
    effectiveConnectionHeight,
    effectiveRuntimeHeight,
    effectiveThreadHeight,
    effectivePinnedHeight,
    runtimeBarTop,
    threadBarTop,
    pinnedBarTop,
    barsBottom,
    topInset: barsBottom + (params.veilFade ?? 0),
  };
}
