import type {
  AgentGroupMembership,
  AgentInfoResponse,
  AvailableGroupSummary,
  GroupInfoResponse,
  GroupMemberView,
  OpenSecondState,
  SpaceView,
} from "@/api/types.ts";
import { modeBadgeLabel } from "../groupInfoModel.ts";

export const CARD = "overflow-hidden rounded-[var(--eh-radius-lg)] border border-[var(--eh-border-subtle)] bg-[var(--eh-card-bg)]";
export const ROW = "flex w-full items-center gap-2.5 px-3.5 py-2.5 text-left text-list";
export const ROW_HOVER = `${ROW} hover:bg-[var(--eh-hover)]`;
export const SUB_PANEL = "flex flex-col gap-2 border-t border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] px-3.5 py-2.5";
export const BADGE_BASE = "shrink-0 rounded-full border px-1.5 py-0.5 text-micro font-semibold";
export const GUEST_CLS = `${BADGE_BASE} border-[var(--eh-guest-border)] bg-[var(--eh-guest-bg)] text-[var(--eh-guest-ink)]`;
export const LEAD_CLS = `${BADGE_BASE} border-[var(--eh-lead-border)] bg-[var(--eh-lead-bg)] text-[var(--eh-lead-ink)]`;
export const MODE_CLS = `${BADGE_BASE} border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] text-[var(--eh-text-muted)]`;

export function GuestBadge() {
  return <span className={GUEST_CLS}>Guest</span>;
}

export function LeadBadge() {
  return <span className={LEAD_CLS}>Lead</span>;
}

export function ModeBadge({ mode }: { mode: GroupMemberView["mode"] }) {
  return <span className={MODE_CLS}>{modeBadgeLabel(mode)}</span>;
}

const spaceNameFor = (spaces: readonly SpaceView[], id: number, fallback = "Personal") => spaces.find((s) => s.id === id)?.name ?? fallback;

export function buildPreviewGroupInfo(
  roomId: number,
  roomName: string,
  state: OpenSecondState | null,
  spaces: readonly SpaceView[],
  muted: boolean,
): GroupInfoResponse {
  const room = state?.rooms?.find((r) => r.id === roomId);
  const spaceId = room?.space ?? 1;
  const spaceName = spaceNameFor(spaces, spaceId);
  const members: GroupMemberView[] = (room?.agents ?? []).map((r) => {
    const a = state?.agents?.find((row) => row.id === r.agent);
    const homeId = a?.homeSpace ?? spaceId;
    return {
      agentId: r.agent,
      name: a?.name ?? r.name ?? r.agent,
      availabilityStatus: a?.enabled === false ? "offline" : "active",
      homeSpaceId: homeId,
      homeSpaceName: spaceNameFor(spaces, homeId, spaceName),
      isGuest: homeId !== spaceId || r.role === "channel_guest" || r.role === "thread_guest",
      isLead: r.agent === "main",
      joinedAt: "",
      mode: r.mode === "active" || r.mode === "mention" ? r.mode : "listen",
      principalKind: a?.principalKind ?? "internal_specialist",
      scopeRole: r.role,
      sharePastMessages: homeId === spaceId,
    };
  });
  return {
    room: roomId,
    name: room?.name ?? roomName,
    spaceId,
    spaceName,
    visibility: room?.visibility ?? "private",
    kind: room?.kind ?? "ongoing",
    archived: false,
    starred: Boolean(room?.starred),
    muted,
    memberCount: 1 + members.length + (room?.externalConnections?.length ?? 0),
    agentCount: members.length,
    guestCount: members.filter((m) => m.isGuest).length,
    counts: { threads: (state?.issues ?? []).filter((t) => t.channelId === roomId).length, appsTools: 0, media: 0, pinned: 0 },
    notifications: {
      room: roomId,
      notifications: room?.notifications ?? { mode: muted ? "muted" : "all", priority: "normal", sound: "ember", preview: "full" },
      effectiveMode: muted ? "muted" : "all",
      updatedAt: "",
    },
    members,
  };
}

export function buildPreviewAgentInfo(agentId: string, state: OpenSecondState | null, spaces: readonly SpaceView[]): AgentInfoResponse {
  const row = state?.agents?.find((a) => a.id === agentId);
  const homeSpaceId = row?.homeSpace ?? 1;
  const homeSpaceName = spaceNameFor(spaces, homeSpaceId);
  const rooms = state?.rooms ?? [];
  const groupsInCommon: AgentGroupMembership[] = rooms
    .filter((r) => r.kind === "ongoing" && (r.agents ?? []).some((m) => m.agent === agentId))
    .map((r) => {
      const m = (r.agents ?? []).find((x) => x.agent === agentId)!;
      const sid = r.space ?? 1;
      return {
        room: r.id,
        name: r.name,
        spaceId: sid,
        spaceName: spaceNameFor(spaces, sid, homeSpaceName),
        isGuest: sid !== homeSpaceId,
        isLead: agentId === "main",
        joinedAt: "",
        memberCount: 1 + (r.agents?.length ?? 0),
        mode: m.mode === "active" || m.mode === "mention" ? m.mode : "listen",
        sharePastMessages: sid === homeSpaceId,
      };
    });
  const inIds = new Set(groupsInCommon.map((g) => g.room));
  const availableGroups: AvailableGroupSummary[] = rooms
    .filter((r) => r.kind === "ongoing" && !inIds.has(r.id))
    .map((r) => {
      const sid = r.space ?? 1;
      return {
        room: r.id,
        name: r.name,
        spaceId: sid,
        spaceName: spaceNameFor(spaces, sid, homeSpaceName),
        memberCount: 1 + (r.agents?.length ?? 0),
        defaultSharePastMessages: sid === homeSpaceId,
        wouldJoinAsGuest: sid !== homeSpaceId,
      };
    });
  return {
    id: agentId,
    name: row?.name ?? agentId,
    active: row?.enabled ?? true,
    availabilityStatus: row?.enabled === false ? "offline" : "active",
    homeSpaceId,
    homeSpaceName,
    dmRoomId: row?.dmRoomId ?? row?.room ?? null,
    principal: "owner",
    principalKind: row?.principalKind ?? "internal_specialist",
    notifications: "all",
    counts: { threads: 0, media: 0, memory: 0, starred: 0 },
    appsTools: { count: 0, items: [] },
    approvalsLimits: {
      summary: "Ask outward",
      pendingApprovals: row?.pendingApprovals ?? 0,
      escalationPolicy: row?.escalationPolicy ?? "one_hop",
      maxConcurrentThreads: row?.maxConcurrentThreads ?? 4,
      workerShell: false,
      exemptionsCount: 0,
    },
    modelCompute: { label: "Auto" },
    monthlyLimit: {
      brake: "ok",
      limitCents: row?.budgetLimitCents ?? null,
      spentCents: row?.budgetSpentCents ?? 0,
      reservedCents: 0,
      periodMonth: "",
    },
    groupsInCommon,
    availableGroups,
  };
}
