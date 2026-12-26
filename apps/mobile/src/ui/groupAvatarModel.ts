import { resolveBotIcon } from "@opensecond/bot-icons";
import type { AgentRow, ScopeAgent } from "@/api";
import type { CastRole } from "@/theme/warm";

/** Maximum number of agent faces rendered inside a group avatar ring. */
export const MAX_GROUP_FACES = 4;

/** Outer SVG ring dimension matching `FaceRing` on the Chats list. */
export const GROUP_RING_BOX = 58;

/** Inner diameter inside the 58 pt ring; unringed chat header clusters scale by `58 / 46`. */
export const GROUP_FACE_SAFE_DIAMETER = 46;

export interface GroupFaceRatio {
  readonly width: number;
  readonly left: number;
  readonly top: number;
}

export interface GroupFaceSlot {
  readonly left: number;
  readonly top: number;
  readonly size: number;
}

/** Normalized slot coordinates (ratio of the outer 58 pt ring box) for 1 to 4 agent faces. */
export const GROUP_FACE_LAYOUTS: Readonly<Record<1 | 2 | 3 | 4, readonly GroupFaceRatio[]>> = {
  1: [{ width: 0.72414, left: 0.13793, top: 0.13785 }],
  2: [
    { width: 0.49808, left: 0.06648, top: 0.25958 },
    { width: 0.49808, left: 0.43544, top: 0.25958 },
  ],
  3: [
    { width: 0.43167, left: 0.28416, top: 0.07612 },
    { width: 0.43167, left: 0.12037, top: 0.43819 },
    { width: 0.43167, left: 0.44796, top: 0.43819 },
  ],
  4: [
    { width: 0.38186, left: 0.16252, top: 0.14844 },
    { width: 0.38186, left: 0.45562, top: 0.14844 },
    { width: 0.38186, left: 0.16252, top: 0.49154 },
    { width: 0.38186, left: 0.45562, top: 0.49154 },
  ],
};

/** Computes absolute face positions and square dimensions inside a stage box of `stageSize` points. */
export function groupFaceSlots(count: number, stageSize: number): GroupFaceSlot[] {
  const clamped = Math.min(MAX_GROUP_FACES, Math.max(0, Math.floor(count)));
  if (clamped === 0) return [];
  const layout = GROUP_FACE_LAYOUTS[clamped as 1 | 2 | 3 | 4];
  return layout.map((slot) => ({
    left: slot.left * stageSize,
    top: slot.top * stageSize,
    size: slot.width * stageSize,
  }));
}

export interface GroupAvatarFace {
  readonly id: string;
  readonly name: string;
  readonly role: CastRole;
  readonly lookKey: string;
  readonly isLead: boolean;
}

export interface GroupMembersInput {
  readonly members?: readonly ScopeAgent[] | null;
  readonly leadAgentId?: string | null;
  readonly agents?: readonly Pick<AgentRow, "id" | "name">[] | null;
  readonly assistantName?: string | null;
}

function cleanDisplayName(raw: string): string {
  return raw.replace(/^agent:/i, "").trim();
}

/**
 * Orders group members deterministically: designated Lead first, then join order (`joinedAt` ascending),
 * falling back to original roster order. Never reads message activity, recency, or busy state.
 */
export function orderGroupMembers(input: GroupMembersInput): GroupAvatarFace[] {
  const members = input.members ?? [];
  if (members.length === 0) return [];

  const agentNames = new Map<string, string>();
  for (const agent of input.agents ?? []) {
    const cleaned = cleanDisplayName(agent.name);
    if (cleaned) agentNames.set(agent.id, cleaned);
  }

  const deduped = new Map<string, { entry: ScopeAgent; isLead: boolean; joinedAtMs: number; index: number }>();

  members.forEach((entry, index) => {
    const id = entry.agent.trim();
    if (!id) return;
    const isLead = Boolean(entry.isLead) || (input.leadAgentId != null && id === input.leadAgentId);
    const existing = deduped.get(id);
    if (existing) {
      if (isLead && !existing.isLead) existing.isLead = true;
      return;
    }
    const parsedJoined = entry.joinedAt ? Date.parse(entry.joinedAt) : Number.NaN;
    deduped.set(id, {
      entry,
      isLead,
      joinedAtMs: Number.isFinite(parsedJoined) ? parsedJoined : Number.NaN,
      index,
    });
  });

  const sorted = [...deduped.values()].sort((a, b) => {
    const leadDiff = Number(b.isLead) - Number(a.isLead);
    if (leadDiff !== 0) return leadDiff;
    const aHas = Number.isFinite(a.joinedAtMs);
    const bHas = Number.isFinite(b.joinedAtMs);
    if (aHas && bHas && a.joinedAtMs !== b.joinedAtMs) return a.joinedAtMs - b.joinedAtMs;
    if (aHas !== bHas) return aHas ? -1 : 1;
    return a.index - b.index;
  });

  return sorted.map(({ entry, isLead }) => {
    const id = entry.agent.trim();
    const rawName =
      id === "main"
        ? input.assistantName?.trim() || "OpenSecond"
        : agentNames.get(id) || (entry.name ? cleanDisplayName(entry.name) : "") || id;
    // Only `"main"` forces the gold `"lead"` character; a non-main group Lead keeps its own face.
    const resolved = resolveBotIcon({ id, name: rawName, lead: id === "main" });
    return {
      id,
      name: rawName,
      role: resolved.role,
      lookKey: `${resolved.role}:${resolved.style}`,
      isLead,
    };
  });
}

/**
 * Selects up to 4 faces from an ordered member list.
 * For 0–4 members, every member is shown. Past 4 members, duplicate visual looks are skipped
 * so distinct looks appear first, backfilling up to 4 in the original order if needed.
 */
export function selectGroupFaces(ordered: readonly GroupAvatarFace[]): GroupAvatarFace[] {
  if (ordered.length <= MAX_GROUP_FACES) return [...ordered];

  const seenLooks = new Set<string>();
  const picked = new Set<string>();
  const distinct: GroupAvatarFace[] = [];

  for (const member of ordered) {
    if (distinct.length >= MAX_GROUP_FACES) break;
    if (seenLooks.has(member.lookKey)) continue;
    seenLooks.add(member.lookKey);
    picked.add(member.id);
    distinct.push(member);
  }

  if (distinct.length < MAX_GROUP_FACES) {
    for (const member of ordered) {
      if (picked.size >= MAX_GROUP_FACES) break;
      if (picked.has(member.id)) continue;
      picked.add(member.id);
    }
  }

  return ordered.filter((member) => picked.has(member.id));
}

/** Convenience helper combining `orderGroupMembers` and `selectGroupFaces`. */
export function resolveGroupFaces(input: GroupMembersInput): GroupAvatarFace[] {
  return selectGroupFaces(orderGroupMembers(input));
}

/** Spoken label for a group avatar ring combining group name, Space tag, members, and ring status. */
export function groupAvatarAccessibilityLabel(
  name: string,
  memberNames: readonly string[],
  ringStatus?: string | null,
  spaceTag?: string | null,
): string {
  const title = spaceTag ? `${name} in ${spaceTag}` : name;
  const cleaned = memberNames.map((n) => n.trim()).filter(Boolean);
  const who =
    cleaned.length === 0
      ? "group with no agents"
      : cleaned.length === 1
        ? `group with ${cleaned[0]}`
        : `group with ${cleaned.slice(0, -1).join(", ")} and ${cleaned[cleaned.length - 1]}`;
  return `${title}, ${who}, ${ringStatus || "no open issues"}`;
}
