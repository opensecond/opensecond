import type { AgentAvailabilityStatus, AgentMode, ChatMsg, GroupEventBlock, GroupEventKind } from "@/api";

const GROUP_EVENT_KINDS = new Set<GroupEventKind>([
  "member_added",
  "member_removed",
  "mode_changed",
  "lead_changed",
  "history_sharing_changed",
  "brief_updated",
]);

/** Extracts a structured `group_event` pill block from a chat message when present. */
export function getGroupEventBlock(msg: Pick<ChatMsg, "blocks">): GroupEventBlock | null {
  for (const block of msg.blocks ?? []) {
    if (block.kind !== "group_event" || !block.payload || typeof block.payload !== "object") continue;
    const raw = block.payload as Partial<GroupEventBlock>;
    if (typeof raw.kind === "string" && GROUP_EVENT_KINDS.has(raw.kind as GroupEventKind) && typeof raw.text === "string") {
      return raw as GroupEventBlock;
    }
  }
  return null;
}

/** Canonical UI badge label for turn-taking mode (`active`, `listen` -> Smart, `mention` -> @only). */
export function modeBadgeLabel(mode: AgentMode | string | null | undefined): string {
  switch (mode) {
    case "active":
      return "Active";
    case "mention":
      return "@only";
    case "listen":
    default:
      return "Smart";
  }
}

/** One-line description for canonical turn-taking mode. */
export function modeDescription(mode: AgentMode): string {
  switch (mode) {
    case "active":
      return "Answers every message in this group.";
    case "listen":
      return "Listens quietly, jumps in when relevant or @mentioned.";
    case "mention":
      return "Answers only when @mentioned.";
  }
}

/** Human-readable availability status label. */
export function availabilityLabel(status: AgentAvailabilityStatus | string | null | undefined): string {
  switch (status) {
    case "busy":
      return "Busy";
    case "idle":
      return "Idle";
    case "offline":
      return "Offline";
    case "active":
    default:
      return "Available";
  }
}

/** Canonical v1 defaults when adding an agent to a group channel. */
export function defaultJoinOptions(isCrossSpaceGuest: boolean): { mode: AgentMode; sharePastMessages: boolean } {
  return {
    mode: "listen",
    sharePastMessages: !isCrossSpaceGuest,
  };
}
