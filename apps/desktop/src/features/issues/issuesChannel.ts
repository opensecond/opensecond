import type { ChatMsg, Issue, RoomRow } from "@/api/types.ts";
import { ringIssueStateOf } from "./ringsModel.ts";

export const ISSUES_CHANNEL_NAME = "issues";

/** Returns `true` when `room` is an ongoing `# issues` channel (never a task thread or DM). */
export function isIssuesChannel(room: Pick<RoomRow, "name" | "task" | "kind"> | null | undefined): boolean {
  if (!room || room.task != null || room.kind === "direct") return false;
  return room.name.trim().toLowerCase() === ISSUES_CHANNEL_NAME;
}

/** Live Space-level issue counts and preview line for the `# issues` row in the sidebar. */
export function issuesChannelSummary(
  issues: readonly Issue[] | null | undefined,
  spaceId: number | null = null,
  hasSharedSpaces = false,
): { openCount: number; needsCount: number; preview: string } {
  let openCount = 0;
  let needsCount = 0;
  for (const issue of issues ?? []) {
    if (hasSharedSpaces && spaceId !== null && issue.spaceId != null && issue.spaceId !== spaceId) continue;
    const st = ringIssueStateOf(issue);
    if (!st) continue;
    openCount += 1;
    if (st === "needs") needsCount += 1;
  }
  if (openCount === 0) return { openCount: 0, needsCount: 0, preview: "No open issues" };
  if (needsCount > 0) {
    return {
      openCount,
      needsCount,
      preview: `${needsCount} need${needsCount === 1 ? "s" : ""} you, ${openCount} open`,
    };
  }
  return { openCount, needsCount: 0, preview: `${openCount} open` };
}

/** Returns the existing linked issue/task id for a chat message, or `null` if untracked. */
export function linkedIssueIdOf(message: ChatMsg): number | null {
  const threadTask = message.threads?.find((t) => t.task > 0)?.task;
  if (threadTask != null) return threadTask;
  for (const block of message.blocks ?? []) {
    if (block.kind === "issue_card" && block.payload && typeof block.payload === "object" && "taskId" in block.payload) {
      const id = (block.payload as { taskId?: unknown }).taskId;
      if (typeof id === "number" && id > 0) return id;
    }
  }
  const refTask = message.refs?.find((r) => r.kind === "task" && typeof r.task === "number" && r.task > 0)?.task;
  return refTask ?? null;
}
