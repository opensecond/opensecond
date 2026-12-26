import type {
  Agent,
  AgentInfoResponse,
  AgentRow,
  Approval,
  GroupInfoResponse,
  GroupMemberView,
  RoomContextUsage,
  RoomNotificationPrefs,
  RoomRow,
  SpaceView,
  SyncAgentSummary,
  SyncGroupSummary,
  ThreadDetail,
  ThreadSummary,
} from "@opensecond/api-types";
import type { MirrorChatMsg, RoomPatchResponse } from "./mappers";

export interface SyncEnvelopeTombstone {
  entityKind: "space" | "room" | "agent" | "room_member" | "message" | "thread" | "work_item" | "approval" | "entity_cache";
  entityId: string;
  roomId?: number | null;
  seq?: number;
}

/** Optional category emitted on `thread_updated` frames for work-item mutations. */
export type WorkItemChangeKind = "status" | "evidence" | "check" | "assignment" | "relation" | "build" | (string & {});

export interface SyncEnvelopeRoomMemberInput {
  roomId: number;
  member: GroupMemberView;
}

export interface SyncEnvelopeEntityInput {
  kind: string;
  entityKey: string;
  roomId?: number | null;
  payload: unknown;
  etag?: string | null;
  syncSeq?: number;
  expiresAt?: string | null;
}

export interface SyncEnvelopeInput {
  seq: number;
  reset?: boolean;
  hasMore?: boolean;
  serverTime?: string;
  serverSchemaEpoch?: string | null;
  spaces?: readonly SpaceView[];
  rooms?: readonly RoomRow[];
  agents?: readonly (Agent | AgentRow | AgentInfoResponse)[];
  roomMembers?: readonly SyncEnvelopeRoomMemberInput[];
  messagesByRoom?: Readonly<Record<string, readonly MirrorChatMsg[]>>;
  threads?: readonly ThreadSummary[];
  approvals?: readonly Approval[];
  entities?: readonly SyncEnvelopeEntityInput[];
  tombstones?: readonly SyncEnvelopeTombstone[];
  agentSummaries?: readonly SyncAgentSummary[];
  groupSummaries?: readonly SyncGroupSummary[];
  roomContexts?: Readonly<Record<string, RoomContextUsage>>;
  pinnedCounts?: Readonly<Record<string, number>>;
  roomNotifications?: Readonly<Record<string, RoomNotificationPrefs>>;
}

/** Typed entity delta envelope returned by `GET /api/sync?since=&rooms=&limit=`. */
export type SyncEnvelope = SyncEnvelopeInput;

/** Discriminated union of all typed entity events delivered over SSE `v=5` (room or `scope=home`). */
export type SyncSseEvent =
  | {
      kind: "chat_message";
      seq: number | null;
      roomId: number;
      turn?: number | null;
      agentId?: string | null;
      clientId?: string | null;
      message: MirrorChatMsg;
    }
  | {
      kind: "agent_updated";
      seq: number | null;
      agentId: string;
      deleted?: boolean;
      agent?: Agent | AgentInfoResponse | AgentRow;
    }
  | {
      kind: "room_updated";
      seq: number | null;
      roomId: number;
      deleted?: boolean;
      room?: RoomRow | RoomPatchResponse;
    }
  | {
      kind: "group_info_updated";
      seq: number | null;
      roomId: number;
      groupInfo?: GroupInfoResponse;
      members?: GroupMemberView[];
      member?: GroupMemberView;
      removedAgentId?: string;
    }
  | {
      kind: "thread_updated";
      seq: number | null;
      threadId: number;
      deleted?: boolean;
      changeKind?: WorkItemChangeKind | null;
      thread?: ThreadSummary | ThreadDetail;
    }
  | {
      kind: "approval_updated";
      seq: number | null;
      approvalId: number;
      deleted?: boolean;
      approval?: Approval;
    }
  | {
      kind: "space_updated";
      seq: number | null;
      spaceId: number;
      deleted?: boolean;
      space?: SpaceView;
    };

/** Conflict notice emitted when a `group_brief` write returns `409 Conflict` on `group_brief_version`. */
export interface GroupBriefConflict {
  serverId: string;
  roomId: number;
  localBrief: string | null;
  serverBrief: string | null;
  serverVersion: number;
  updatedBy: string | null;
  message: string;
  at: string;
}

/** Parses a strictly positive integer monotonic `seq` from SSE `id:` or JSON payload `seq`. */
export function parseSseSeq(idHeader?: string | null, bodySeq?: unknown): number | null {
  if (typeof bodySeq === "number" && Number.isInteger(bodySeq) && bodySeq > 0) {
    return bodySeq;
  }
  if (typeof idHeader === "string" && idHeader.trim() !== "") {
    const parsed = Number(idHeader.trim());
    if (Number.isInteger(parsed) && parsed > 0) {
      return parsed;
    }
  }
  return null;
}

/** Extracts an optional room ID from wire payloads using `room`, `roomId`, or `fallback`. */
export function extractRoomId(value: Record<string, unknown>, fallback?: number): number | null {
  if (typeof value.roomId === "number" && Number.isFinite(value.roomId)) return value.roomId;
  if (typeof value.room === "number" && Number.isFinite(value.room)) return value.room;
  if (fallback !== undefined && Number.isFinite(fallback)) return fallback;
  return null;
}
