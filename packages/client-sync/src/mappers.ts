import type {
  ActorKind,
  Agent,
  AgentAvailabilityStatus,
  AgentBrainView,
  AgentInfoResponse,
  AgentMode,
  AgentPrincipalKind,
  AgentRow,
  Approval,
  AssignmentRole,
  ChatFile,
  ChatMsg,
  ChatQuote,
  CheckKind,
  CheckStatus,
  ClosureKind,
  EvidenceKind,
  EvidenceState,
  EvidenceTrustLevel,
  GroupInfoResponse,
  GroupMemberView,
  NotificationMode,
  OpenSecondState,
  PinnedMessage,
  ProofCheckView,
  RelationKind,
  RoomContextUsage,
  RoomNotificationPage,
  RoomNotificationPrefs,
  RoomRow,
  RoomUpdateResponse,
  ScopeAgent,
  SpaceView,
  ThreadMeta,
  ThreadSummary,
  WorkAssignment,
  WorkEventKind,
  WorkEventView,
  WorkEvidenceView,
  WorkItemDetail,
  WorkItemSummary,
  WorkKind,
  WorkRelationRef,
  WorkStatus,
} from "@opensecond/api-types";
import { safeMirrorJson } from "./serverId";

/** Alias for the canonical OpenAPI `RoomUpdateResponse` schema. */
export type RoomPatchResponse = RoomUpdateResponse;

/** Canonical chat message extended with forward-compatible sync/outbox/guest-isolation fields. */
export type MirrorChatMsg = ChatMsg & {
  clientId?: string | null;
  isGuestAuthored?: boolean | null;
  senderKind?: string | null;
  senderId?: string | null;
  authorName?: string | null;
  updatedAt?: string | null;
};

/** Sync cursor and schema metadata row (`sync_meta`). */
export interface MirrorSyncMeta {
  serverId: string;
  lastSeq: number;
  bootstrapAt: string | null;
  schemaVersion: number;
  serverSchemaEpoch: string | null;
  etag: string | null;
  updatedAt: string;
}

export interface MirrorSpaceRecord {
  serverId: string;
  id: number;
  name: string;
  kind: string;
  icon: string | null;
  isPersonal: boolean;
  sortOrder: number;
  archived: boolean;
  data: SpaceView;
  updatedAt: string;
  deletedAt: string | null;
}

export interface MirrorRoomRecord {
  serverId: string;
  id: number;
  spaceId: number;
  parentId: number | null;
  taskId: number | null;
  name: string;
  kind: string;
  visibility: string;
  archived: boolean;
  starred: boolean;
  unreadCount: number;
  needsCount: number;
  lastMessageId: number | null;
  lastMessagePreview: string | null;
  lastMessageAt: string | null;
  lastMine: boolean;
  leadAgentId: string | null;
  groupBrief: string | null;
  groupBriefVersion: number;
  groupBriefUpdatedBy: string | null;
  notificationMode: string | null;
  oldestLoadedMsgId: number | null;
  newestLoadedMsgId: number | null;
  hasEarlier: boolean;
  data: RoomRow;
  updatedAt: string;
  deletedAt: string | null;
}

export interface MirrorAgentRecord {
  serverId: string;
  id: string;
  name: string;
  role: string | null;
  personaSummary: string | null;
  instructions: string | null;
  avatar: string | null;
  homeSpaceId: number;
  principalKind: AgentPrincipalKind;
  active: boolean;
  availabilityStatus: string;
  dmRoomId: number | null;
  brainModel: string | null;
  brainProvider: string | null;
  brain: AgentBrainView | null;
  spaces: number[];
  notificationMode: string | null;
  monthlyLimitCents: number | null;
  budgetSpentCents: number;
  data: Agent | AgentRow | AgentInfoResponse;
  etag: string | null;
  updatedAt: string;
  deletedAt: string | null;
}

export interface MirrorRoomMemberRecord {
  serverId: string;
  roomId: number;
  agentId: string;
  mode: AgentMode;
  isLead: boolean;
  isGuest: boolean;
  sharePastMessages: boolean;
  historyCutoffMessageId: number | null;
  joinedAt: string;
  availabilityStatus: string;
  data: GroupMemberView;
  updatedAt: string;
}

export interface MirrorThreadRecord {
  serverId: string;
  id: number;
  roomId: number | null;
  spaceId: number | null;
  parentRoomId: number | null;
  taskId: number | null;
  title: string;
  status: string;
  phase: string | null;
  urgencyTier: string | null;
  assigneeAgentId: string | null;
  needsYou: boolean;
  workStage: WorkStatus | null;
  workKind: WorkKind | null;
  closureKind: ClosureKind | null;
  firstDoneAt: string | null;
  needsDecision: boolean;
  blocked: boolean;
  shippedLabel: string | null;
  regressionFound: boolean;
  leadKind: ActorKind | null;
  leadAgentId: string | null;
  summary: ThreadSummary;
  detailJson: string | null;
  etag: string | null;
  detailFetchedAt: string | null;
  updatedAt: string;
  deletedAt: string | null;
}

export type WorkItemRelationDirection = "outgoing" | "incoming";

export interface MirrorWorkItemAssignmentRecord {
  serverId: string;
  threadId: number;
  id: number;
  principalKind: ActorKind;
  agentId: string | null;
  displayName: string;
  role: AssignmentRole;
  assignedAt: string;
  data: WorkAssignment;
  updatedAt: string;
}

export interface MirrorWorkItemCheckRecord {
  serverId: string;
  threadId: number;
  id: number;
  kind: CheckKind;
  label: string;
  targetRef: string | null;
  required: boolean;
  status: CheckStatus;
  satisfiedByEvidenceId: number | null;
  satisfiedAt: string | null;
  waiveReason: string | null;
  data: ProofCheckView;
  updatedAt: string;
}

export interface MirrorWorkItemEvidenceRecord {
  serverId: string;
  threadId: number;
  id: number;
  kind: EvidenceKind;
  externalUri: string;
  externalId: string | null;
  commitSha: string | null;
  state: EvidenceState;
  trustLevel: EvidenceTrustLevel;
  sourcePlugin: string;
  observedAt: string;
  updatedAt: string;
  data: WorkEvidenceView;
}

export interface MirrorWorkItemRelationRecord {
  serverId: string;
  threadId: number;
  id: number;
  direction: WorkItemRelationDirection;
  kind: RelationKind;
  relatedThreadId: number;
  relatedKey: string;
  relatedTitle: string;
  relatedStage: WorkStatus;
  note: string | null;
  createdAt: string;
  data: WorkRelationRef;
  updatedAt: string;
}

export interface MirrorWorkItemEventRecord {
  serverId: string;
  threadId: number;
  id: number;
  kind: WorkEventKind;
  fromStatus: WorkStatus | null;
  toStatus: WorkStatus | null;
  actorKind: ActorKind;
  actorId: string | null;
  reason: string | null;
  evidenceId: number | null;
  at: string;
  data: WorkEventView;
  updatedAt: string;
}

export interface MirrorEntityCacheRecord<T = unknown> {
  serverId: string;
  kind: string;
  entityKey: string;
  roomId: number | null;
  payload: T;
  etag: string | null;
  syncSeq: number;
  updatedAt: string;
  expiresAt: string | null;
}

export interface MirrorDraftRecord {
  serverId: string;
  roomId: number;
  text: string;
  quotes: ChatQuote[];
  attachments: ChatFile[];
  updatedAt: string;
}

export type OutboxStatus = "pending" | "sending" | "failed" | "review";

export interface MirrorOutboxRecord {
  serverId: string;
  clientId: string;
  kind: string;
  roomId: number | null;
  targetId: string | null;
  payloadJson: string;
  status: OutboxStatus;
  attempts: number;
  nextRetryAt: string | null;
  lastError: string | null;
  createdAt: string;
  updatedAt: string;
}

export interface MirrorMediaRecord {
  serverId: string;
  mediaKey: string;
  localPath: string;
  mimeType: string;
  width: number | null;
  height: number | null;
  byteSize: number;
  etag: string | null;
  lastAccessedAt: string;
  createdAt: string;
}

export interface HydratedMirrorState {
  syncMeta: MirrorSyncMeta | null;
  spaces: MirrorSpaceRecord[];
  rooms: MirrorRoomRecord[];
  agents: MirrorAgentRecord[];
  roomMembersByRoom: Record<number, MirrorRoomMemberRecord[]>;
  activeMessages: MirrorChatMsg[];
  threads: MirrorThreadRecord[];
  drafts: MirrorDraftRecord[];
  pendingOutbox: MirrorOutboxRecord[];
  entities: MirrorEntityCacheRecord[];
}

export const ENTITY_KINDS = {
  STATE_ENVELOPE: "state_envelope",
  APPROVALS: "approvals",
  FACTS: "facts",
  NOTES: "notes",
  CONNECTIONS: "connections",
  MACHINES: "machines",
  PROVIDERS: "providers",
  POOLS: "pools",
  ROOM_NOTIFICATIONS: "room_notifications",
  MESSAGE_TRACES: "message_traces",
  PINNED_MESSAGES: "pinned_messages",
  ROOM_CONTEXT: "room_context",
  GROUP_INFO: "group_info",
  AGENT_INFO: "agent_info",
  AGENT_SUMMARY: "agent_summary",
  GROUP_SUMMARY: "group_summary",
  PINNED_COUNT: "pinned_count",
  WORK_ITEM_DETAIL: "work_item_detail",
} as const;

export function normalizeAgentMode(raw: string | null | undefined): AgentMode {
  if (raw === "active" || raw === "listen" || raw === "mention") return raw;
  return "listen";
}

export function normalizePrincipalKind(raw: string | null | undefined): AgentPrincipalKind {
  return raw === "external_principal" ? "external_principal" : "internal_specialist";
}

function normalizeAvailability(raw: string | null | undefined): AgentAvailabilityStatus {
  if (raw === "active" || raw === "busy" || raw === "idle" || raw === "offline") return raw;
  return "active";
}

function normalizeNotificationMode(raw: string | null | undefined): NotificationMode {
  if (raw === "all" || raw === "important" || raw === "muted") return raw;
  return "all";
}

export function parseJsonSafe<T>(raw: string | null | undefined, fallback: T): T {
  if (!raw) return fallback;
  try {
    return JSON.parse(raw) as T;
  } catch {
    return fallback;
  }
}

export function asString(value: unknown, fallback = ""): string {
  if (typeof value === "string") return value;
  if (typeof value === "number" || typeof value === "bigint" || typeof value === "boolean") return String(value);
  return fallback;
}

export function previewOfText(text: string): string | null {
  const collapsed = text.replace(/\s+/g, " ").trim();
  if (!collapsed) return null;
  return collapsed.length > 160 ? `${collapsed.slice(0, 159)}…` : collapsed;
}

/**
 * Normalizes a `ChatFile` while preserving optional intrinsic dimensions (`width`, `height`)
 * and `thumbhash` placeholder metadata for frame-0 image layout.
 */
export function normalizeChatFile(file: ChatFile): ChatFile {
  const out: ChatFile = {
    name: file.name,
    url: file.url,
    kind: file.kind,
    ...(file.path !== undefined ? { path: file.path } : {}),
  };
  if (typeof file.width === "number" && Number.isFinite(file.width) && file.width > 0) {
    out.width = file.width;
  }
  if (typeof file.height === "number" && Number.isFinite(file.height) && file.height > 0) {
    out.height = file.height;
  }
  if (typeof file.thumbhash === "string" && file.thumbhash.length > 0) {
    out.thumbhash = file.thumbhash;
  }
  return out;
}

export function isAgentInfoResponse(value: unknown): value is AgentInfoResponse {
  return (
    typeof value === "object" &&
    value !== null &&
    "approvalsLimits" in value &&
    "appsTools" in value &&
    "modelCompute" in value &&
    "monthlyLimit" in value &&
    "counts" in value
  );
}

export function isFullAgent(value: unknown): value is Agent {
  return typeof value === "object" && value !== null && "enabled" in value && !isAgentInfoResponse(value);
}

export function serializeSpace(space: SpaceView, sortOrder: number, nowIso: string) {
  return {
    id: space.id,
    name: space.name,
    kind: space.kind,
    icon: space.accent ?? null,
    is_personal: space.personal ? 1 : 0,
    sort_order: sortOrder,
    archived: 0,
    data_json: safeMirrorJson(space),
    updated_at: space.createdAt || nowIso,
  };
}

export function serializeRoom(
  room: RoomRow,
  nowIso: string,
  extra?: Partial<{
    spaceId: number;
    archived: boolean;
    groupBrief: string | null;
    groupBriefVersion: number;
    groupBriefUpdatedBy: string | null;
    leadAgentId: string | null;
  }>,
) {
  const spaceId = extra?.spaceId ?? room.space ?? 1;
  const archived = extra?.archived ?? !room.active;
  const brief = extra?.groupBrief !== undefined ? extra.groupBrief : (room.groupBrief ?? null);
  const briefVersion = extra?.groupBriefVersion !== undefined ? extra.groupBriefVersion : (room.groupBriefVersion ?? 0);
  const briefUpdatedBy = extra?.groupBriefUpdatedBy !== undefined ? extra.groupBriefUpdatedBy : (room.groupBriefUpdatedBy ?? null);
  const leadAgentId = extra?.leadAgentId !== undefined ? extra.leadAgentId : (room.leadAgentId ?? null);
  const normalizedData: RoomRow = {
    ...room,
    space: spaceId,
    active: !archived,
    groupBrief: brief,
    groupBriefVersion: briefVersion,
    groupBriefUpdatedBy: briefUpdatedBy,
    leadAgentId,
  };
  return {
    id: room.id,
    space_id: spaceId,
    parent_id: room.parent ?? null,
    task_id: room.task ?? null,
    name: room.name,
    kind: room.kind ?? "ongoing",
    visibility: room.visibility ?? "private",
    archived: archived ? 1 : 0,
    starred: room.starred ? 1 : 0,
    unread_count: room.unread ?? 0,
    needs_count: 0,
    last_message_id: room.lastId ?? null,
    last_message_preview: room.last ?? null,
    last_message_at: room.lastAt ?? null,
    last_mine: room.lastMine ? 1 : 0,
    lead_agent_id: leadAgentId,
    group_brief: brief,
    group_brief_version: briefVersion,
    group_brief_updated_by: briefUpdatedBy,
    notification_mode: room.notifications?.mode ?? null,
    data_json: safeMirrorJson(normalizedData),
    updated_at: room.lastAt ?? nowIso,
  };
}

export function roomPatchToRow(prev: RoomRow | undefined, patch: RoomPatchResponse): RoomRow {
  return {
    ...(prev ?? {
      active: !patch.archived,
      busy: false,
      id: patch.id,
      name: patch.name,
      needs: 0,
      project: patch.projectId ?? null,
      unread: 0,
    }),
    id: patch.id,
    name: patch.name,
    kind: patch.kind,
    visibility: patch.visibility,
    space: patch.spaceId,
    active: !patch.archived,
    groupBrief: patch.groupBrief ?? null,
    groupBriefVersion: patch.groupBriefVersion ?? prev?.groupBriefVersion ?? 0,
    groupBriefUpdatedBy: patch.groupBriefUpdatedBy ?? null,
    leadAgentId: patch.leadAgentId ?? null,
  };
}

export function serializeAgent(input: Agent | AgentRow | AgentInfoResponse, nowIso: string, etag?: string | null) {
  if (isAgentInfoResponse(input)) {
    const brain = input.modelCompute.brain ?? null;
    const spaceIds = [...new Set([input.homeSpaceId, ...(input.groupsInCommon ?? []).map((g) => g.spaceId)])];
    return {
      id: input.id,
      name: input.name,
      role: input.role ?? null,
      persona_summary: input.role ?? null,
      instructions: input.instructions ?? null,
      avatar: null,
      home_space_id: input.homeSpaceId,
      principal_kind: normalizePrincipalKind(input.principalKind),
      active: input.active ? 1 : 0,
      availability_status: input.availabilityStatus,
      dm_room_id: input.dmRoomId ?? null,
      brain_model: brain?.primary?.model ?? input.modelCompute.defaultModel ?? null,
      brain_provider: brain?.primary?.driver ?? input.modelCompute.defaultProvider ?? null,
      brain_json: brain ? safeMirrorJson(brain) : null,
      spaces_json: safeMirrorJson(spaceIds),
      notification_mode: input.notifications ?? null,
      monthly_limit_cents: input.monthlyLimit.limitCents ?? null,
      budget_spent_cents: input.monthlyLimit.spentCents ?? 0,
      data_json: safeMirrorJson(input),
      etag: etag ?? null,
      updated_at: nowIso,
    };
  }

  const full = isFullAgent(input) ? input : null;
  const homeSpace = input.homeSpace ?? 1;
  const brain = full?.brain ?? null;
  const persona = full?.persona ?? null;
  const notificationMode = full?.notificationMode ?? null;
  return {
    id: input.id,
    name: input.name,
    role: null,
    persona_summary: persona ? persona.slice(0, 240) : null,
    instructions: persona,
    avatar: null,
    home_space_id: homeSpace,
    principal_kind: normalizePrincipalKind(input.principalKind),
    active: input.enabled ? 1 : 0,
    availability_status: input.enabled ? "active" : "offline",
    dm_room_id: input.dmRoomId ?? input.room ?? null,
    brain_model: brain?.primary?.model ?? null,
    brain_provider: brain?.primary?.driver ?? null,
    brain_json: brain ? safeMirrorJson(brain) : null,
    spaces_json: safeMirrorJson([homeSpace]),
    notification_mode: notificationMode,
    monthly_limit_cents: input.budgetLimitCents ?? input.budget?.limitCents ?? null,
    budget_spent_cents: input.budgetSpentCents ?? input.budget?.ownSpentCents ?? 0,
    data_json: safeMirrorJson(input),
    etag: etag ?? null,
    updated_at: nowIso,
  };
}

export function serializeRoomMember(roomId: number, member: GroupMemberView, nowIso: string) {
  return {
    room_id: roomId,
    agent_id: member.agentId,
    mode: normalizeAgentMode(member.mode),
    is_lead: member.isLead ? 1 : 0,
    is_guest: member.isGuest ? 1 : 0,
    share_past_messages: member.sharePastMessages ? 1 : 0,
    history_cutoff_message_id: member.historyCutoffMessageId ?? null,
    joined_at: member.joinedAt || nowIso,
    availability_status: member.availabilityStatus || "available",
    data_json: safeMirrorJson(member),
    updated_at: nowIso,
  };
}

export function scopeAgentToGroupMember(agent: ScopeAgent, nowIso: string): GroupMemberView {
  return {
    agentId: agent.agent,
    availabilityStatus: "active",
    avatar: null,
    historyCutoffMessageId: null,
    homeSpaceId: agent.homeSpace ?? 1,
    homeSpaceName: agent.homeSpaceName ?? "Personal",
    isGuest: Boolean(agent.isGuest ?? (agent.role === "channel_guest" || agent.role === "thread_guest")),
    isLead: Boolean(agent.isLead),
    joinedAt: agent.joinedAt ?? nowIso,
    mode: normalizeAgentMode(agent.mode),
    name: agent.name ?? agent.agent,
    principalKind: normalizePrincipalKind(agent.principalKind),
    role: null,
    scopeRole: agent.role || "member",
    sharePastMessages: agent.sharePastMessages ?? true,
  };
}

export function groupMemberToScopeAgent(member: MirrorRoomMemberRecord): ScopeAgent {
  return {
    agent: member.agentId,
    homeSpace: member.data.homeSpaceId,
    homeSpaceName: member.data.homeSpaceName,
    isGuest: member.isGuest,
    isLead: member.isLead,
    joinedAt: member.joinedAt,
    lanePolicy: "per_channel",
    mode: member.mode,
    name: member.data.name,
    principalKind: member.data.principalKind,
    role: member.data.scopeRole || (member.isGuest ? "channel_guest" : "member"),
    sharePastMessages: member.sharePastMessages,
  };
}

export function serializeMessage(roomId: number, msg: MirrorChatMsg, nowIso: string) {
  const senderKind = msg.senderKind ?? (msg.event ? "event" : msg.mine ? "owner" : "assistant");
  const senderId = msg.senderId ?? (msg.mine ? "owner" : (msg.authorAgentId ?? null));
  const files = msg.files ? msg.files.map(normalizeChatFile) : undefined;
  const envelope = {
    at: msg.at,
    time: msg.time,
    mine: msg.mine,
    ...(msg.event !== undefined ? { event: msg.event } : {}),
    ...(msg.pinned !== undefined ? { pinned: msg.pinned } : {}),
    ...(msg.queued !== undefined ? { queued: msg.queued } : {}),
    ...(msg.blocks ? { blocks: msg.blocks } : {}),
    ...(files ? { files } : {}),
    ...(msg.proposals ? { proposals: msg.proposals } : {}),
    ...(msg.quotes ? { quotes: msg.quotes } : {}),
    ...(msg.refs ? { refs: msg.refs } : {}),
    ...(msg.reply !== undefined ? { reply: msg.reply } : {}),
    ...(msg.rollup !== undefined ? { rollup: msg.rollup } : {}),
    ...(msg.suggestedReplies ? { suggestedReplies: msg.suggestedReplies } : {}),
    ...(msg.threads ? { threads: msg.threads } : {}),
    ...(msg.trace !== undefined ? { trace: msg.trace } : {}),
  };
  return {
    room_id: roomId,
    id: msg.id,
    client_id: msg.clientId ?? null,
    sender_kind: senderKind,
    sender_id: senderId,
    agent_id: msg.authorAgentId ?? null,
    author_name: msg.authorName ?? null,
    body_text: msg.text ?? "",
    blocks_json: safeMirrorJson(envelope),
    reply_to_id: msg.reply?.id ?? msg.quotes?.[0]?.id ?? null,
    is_guest_authored: msg.isGuestAuthored ? 1 : 0,
    created_at: msg.at || nowIso,
    updated_at: msg.updatedAt ?? msg.at ?? nowIso,
  };
}

export function deserializeMessage(row: Record<string, unknown>): MirrorChatMsg {
  const parsed = parseJsonSafe<Partial<MirrorChatMsg>>(row.blocks_json as string | undefined, {});
  const senderKind = (row.sender_kind as string | undefined) ?? "assistant";
  const mine = parsed.mine !== undefined ? Boolean(parsed.mine) : senderKind === "owner";
  const clientId = (row.client_id as string | null | undefined) ?? null;
  const agentId = (row.agent_id as string | null | undefined) ?? null;
  const isGuestAuthored = Number(row.is_guest_authored ?? 0) === 1;
  const files = Array.isArray(parsed.files) ? parsed.files.map(normalizeChatFile) : undefined;
  return {
    id: Number(row.id),
    text: asString(row.body_text),
    at: asString(parsed.at ?? row.created_at),
    time: asString(parsed.time),
    mine,
    ...(parsed.event !== undefined ? { event: parsed.event } : senderKind === "event" ? { event: true } : {}),
    ...(parsed.pinned !== undefined ? { pinned: parsed.pinned } : {}),
    ...(parsed.queued !== undefined ? { queued: parsed.queued } : {}),
    ...(agentId !== null ? { authorAgentId: agentId } : {}),
    ...(parsed.blocks ? { blocks: parsed.blocks } : {}),
    ...(files ? { files } : {}),
    ...(parsed.proposals ? { proposals: parsed.proposals } : {}),
    ...(parsed.quotes ? { quotes: parsed.quotes } : {}),
    ...(parsed.refs ? { refs: parsed.refs } : {}),
    ...(parsed.reply !== undefined ? { reply: parsed.reply } : {}),
    ...(parsed.rollup !== undefined ? { rollup: parsed.rollup } : {}),
    ...(parsed.suggestedReplies ? { suggestedReplies: parsed.suggestedReplies } : {}),
    ...(parsed.threads ? { threads: parsed.threads } : {}),
    ...(parsed.trace !== undefined ? { trace: parsed.trace } : {}),
    ...(clientId !== null ? { clientId } : {}),
    ...(isGuestAuthored ? { isGuestAuthored: true } : {}),
    senderKind,
    senderId: (row.sender_id as string | null | undefined) ?? null,
    authorName: (row.author_name as string | null | undefined) ?? null,
    updatedAt: (row.updated_at as string | null | undefined) ?? null,
  };
}

export function serializeThread(thread: ThreadSummary, nowIso: string) {
  const phaseKind = thread.phase?.kind ?? null;
  const urgency = (thread as { urgencyTier?: string | null }).urgencyTier ?? null;
  const taskId = thread.work?.taskId ?? null;
  const wi = thread.workItem ?? null;
  const legacyNeedsYou =
    thread.surface === "needs_you" || urgency === "high" || urgency === "urgent" || phaseKind === "waiting" || thread.status === "waiting";
  const needsYou = wi ? wi.needsYou : legacyNeedsYou;
  const assigneeAgentId = wi ? (wi.lead?.agentId ?? null) : (thread.assigneeAgentId ?? thread.work?.assigneeAgentId ?? null);
  return {
    id: thread.id,
    room_id: thread.id,
    space_id: thread.spaceId ?? null,
    parent_room_id: thread.parentThreadId ?? thread.channelId ?? null,
    task_id: taskId,
    title: thread.title,
    status: thread.status,
    phase: phaseKind,
    urgency_tier: urgency,
    assignee_agent_id: assigneeAgentId,
    needs_you: needsYou ? 1 : 0,
    work_stage: wi?.stage ?? null,
    work_kind: wi?.workKind ?? null,
    closure_kind: wi?.closureKind ?? null,
    first_done_at: wi?.firstDoneAt ?? null,
    needs_decision: wi?.needsDecision ? 1 : 0,
    blocked: wi?.blocked ? 1 : 0,
    shipped_label: wi?.shippedLabel ?? null,
    regression_found: wi?.regressionFound ? 1 : 0,
    lead_kind: wi?.lead?.principalKind ?? null,
    lead_agent_id: wi?.lead?.agentId ?? null,
    summary_json: safeMirrorJson(thread),
    updated_at: thread.lastAt ?? thread.updatedAt ?? thread.createdAt ?? nowIso,
  };
}

export function serializeWorkItemAssignment(threadId: number, assignment: WorkAssignment, nowIso: string) {
  return {
    thread_id: threadId,
    id: assignment.id,
    principal_kind: assignment.principalKind,
    agent_id: assignment.agentId ?? null,
    display_name: assignment.displayName,
    role: assignment.role,
    assigned_at: assignment.assignedAt || nowIso,
    data_json: safeMirrorJson(assignment),
    updated_at: nowIso,
  };
}

export function serializeWorkItemCheck(threadId: number, check: ProofCheckView, nowIso: string) {
  return {
    thread_id: threadId,
    id: check.id,
    kind: check.kind,
    label: check.label,
    target_ref: check.targetRef ?? null,
    required: check.required ? 1 : 0,
    status: check.status,
    satisfied_by_evidence_id: check.satisfiedByEvidenceId ?? null,
    satisfied_at: check.satisfiedAt ?? null,
    waive_reason: check.waiveReason ?? null,
    data_json: safeMirrorJson(check),
    updated_at: nowIso,
  };
}

export function serializeWorkItemEvidence(threadId: number, evidence: WorkEvidenceView, nowIso: string) {
  return {
    thread_id: threadId,
    id: evidence.id,
    kind: evidence.kind,
    external_uri: evidence.externalUri,
    external_id: evidence.externalId ?? null,
    commit_sha: evidence.commitSha ?? null,
    state: evidence.state,
    trust_level: evidence.trustLevel,
    source_plugin: evidence.sourcePlugin,
    observed_at: evidence.observedAt || nowIso,
    updated_at: evidence.updatedAt || nowIso,
    data_json: safeMirrorJson(evidence),
  };
}

export function serializeWorkItemRelation(
  threadId: number,
  direction: WorkItemRelationDirection,
  relation: WorkRelationRef,
  nowIso: string,
) {
  return {
    thread_id: threadId,
    id: relation.id,
    direction,
    kind: relation.kind,
    related_thread_id: relation.threadId,
    related_key: relation.key,
    related_title: relation.title,
    related_stage: relation.stage,
    note: relation.note ?? null,
    created_at: relation.createdAt || nowIso,
    data_json: safeMirrorJson(relation),
    updated_at: nowIso,
  };
}

export function serializeWorkItemEvent(threadId: number, event: WorkEventView, nowIso: string) {
  return {
    thread_id: threadId,
    id: event.id,
    kind: event.kind,
    from_status: event.fromStatus ?? null,
    to_status: event.toStatus ?? null,
    actor_kind: event.actor.kind,
    actor_id: event.actor.id ?? null,
    reason: event.reason ?? null,
    evidence_id: event.evidenceId ?? null,
    at: event.at || nowIso,
    data_json: safeMirrorJson(event),
    updated_at: nowIso,
  };
}

export interface DirectedWorkRelationEntry {
  direction: WorkItemRelationDirection;
  relation: WorkRelationRef;
}

export function extractWorkItemSummaryRelations(summary: WorkItemSummary): DirectedWorkRelationEntry[] {
  const byId = new Map<number, DirectedWorkRelationEntry>();
  const add = (direction: WorkItemRelationDirection, relation: WorkRelationRef | null | undefined) => {
    if (!relation || byId.has(relation.id)) return;
    byId.set(relation.id, { direction, relation });
  };
  for (const rel of summary.startsAfter ?? []) {
    add(rel.kind === "depends_on" ? "outgoing" : "incoming", rel);
  }
  for (const rel of summary.blocks ?? []) {
    add(rel.kind === "blocks" ? "outgoing" : "incoming", rel);
  }
  for (const rel of summary.regressions ?? []) {
    add("incoming", rel);
  }
  add("outgoing", summary.regressionOf);
  return [...byId.values()];
}

export function extractWorkItemDetailRelations(detail: WorkItemDetail): DirectedWorkRelationEntry[] {
  const byId = new Map<number, DirectedWorkRelationEntry>();
  for (const entry of extractWorkItemSummaryRelations(detail)) {
    byId.set(entry.relation.id, entry);
  }
  for (const rel of detail.regressionLinks ?? []) {
    if (byId.has(rel.id)) continue;
    const direction: WorkItemRelationDirection = detail.regressionOf?.id === rel.id ? "outgoing" : "incoming";
    byId.set(rel.id, { direction, relation: rel });
  }
  return [...byId.values()];
}

export function isWorkItemDetail(value: unknown): value is WorkItemDetail {
  if (typeof value !== "object" || value === null) return false;
  const obj = value as Record<string, unknown>;
  return (
    typeof obj.threadId === "number" &&
    typeof obj.stage === "string" &&
    typeof obj.workKind === "string" &&
    Array.isArray(obj.children) &&
    Array.isArray(obj.proofChecks) &&
    Array.isArray(obj.evidence) &&
    Array.isArray(obj.regressionLinks) &&
    Array.isArray(obj.statusHistory)
  );
}

export function extractWorkItemDetailFromThreadDetail(detail: unknown): WorkItemDetail | null {
  if (typeof detail !== "object" || detail === null || !("workItemDetail" in detail)) return null;
  const candidate = (detail as { workItemDetail?: unknown }).workItemDetail;
  return isWorkItemDetail(candidate) ? candidate : null;
}

export function extractWorkItemSummaryFromDetail(detail: WorkItemDetail): WorkItemSummary {
  const summary: WorkItemSummary = {
    threadId: detail.threadId,
    key: detail.key,
    workKind: detail.workKind,
    stage: detail.stage,
    childRequired: detail.childRequired,
    needsYou: detail.needsYou,
    needsDecision: detail.needsDecision,
    blocked: detail.blocked,
    buildTrackingEnabled: detail.buildTrackingEnabled,
    regressionFound: detail.regressionFound,
    proofSummary: detail.proofSummary,
    statusLine: detail.statusLine,
  };
  if (detail.closureKind !== undefined) summary.closureKind = detail.closureKind;
  if (detail.firstDoneAt !== undefined) summary.firstDoneAt = detail.firstDoneAt;
  if (detail.needsDecisionReason !== undefined) summary.needsDecisionReason = detail.needsDecisionReason;
  if (detail.blockedReason !== undefined) summary.blockedReason = detail.blockedReason;
  if (detail.blockedSince !== undefined) summary.blockedSince = detail.blockedSince;
  if (detail.buildLabel !== undefined) summary.buildLabel = detail.buildLabel;
  if (detail.shippedLabel !== undefined) summary.shippedLabel = detail.shippedLabel;
  if (detail.regressions !== undefined) summary.regressions = detail.regressions;
  if (detail.regressionOf !== undefined) summary.regressionOf = detail.regressionOf;
  if (detail.lead !== undefined) summary.lead = detail.lead;
  if (detail.helpers !== undefined) summary.helpers = detail.helpers;
  if (detail.startsAfter !== undefined) summary.startsAfter = detail.startsAfter;
  if (detail.blocks !== undefined) summary.blocks = detail.blocks;
  if (detail.latestStatusEvent !== undefined) summary.latestStatusEvent = detail.latestStatusEvent;
  return summary;
}

export function toAgentRow(record: MirrorAgentRecord): AgentRow {
  if (isAgentInfoResponse(record.data)) {
    const info = record.data;
    return {
      id: info.id,
      name: info.name,
      enabled: info.active,
      homeSpace: info.homeSpaceId,
      principal: info.homeSpaceName,
      principalKind: info.principalKind,
      dmRoomId: info.dmRoomId ?? null,
      room: info.dmRoomId ?? null,
      pendingApprovals: info.approvalsLimits.pendingApprovals,
      maxConcurrentThreads: info.approvalsLimits.maxConcurrentThreads,
      escalationPolicy: info.approvalsLimits.escalationPolicy,
      budgetLimitCents: info.monthlyLimit.limitCents ?? null,
      budgetSpentCents: info.monthlyLimit.spentCents,
      budget: {
        limitCents: info.monthlyLimit.limitCents ?? null,
        ownSpentCents: info.monthlyLimit.spentCents,
        brake: info.monthlyLimit.brake,
        utilizationPct: info.monthlyLimit.utilizationPct ?? null,
        subtreeSpentCents: info.monthlyLimit.spentCents,
      },
    };
  }
  const existing = record.data as AgentRow;
  return {
    ...existing,
    id: record.id,
    name: record.name,
    enabled: record.active,
    homeSpace: record.homeSpaceId,
    principalKind: record.principalKind,
    dmRoomId: record.dmRoomId ?? existing.dmRoomId ?? existing.room ?? null,
    budgetLimitCents: record.monthlyLimitCents,
    budgetSpentCents: record.budgetSpentCents,
    principal: existing.principal ?? "owner",
  };
}

/**
 * Projects a render-ready `OpenSecondState` synchronously from the local SQLite mirror.
 * Live transient fields (`busy`, `live`, `queued`) are cleared at rest on cold hydration.
 */
export function projectOpenSecondState(hydrated: HydratedMirrorState, roomId: number): OpenSecondState | undefined {
  const envelopeEntity = hydrated.entities.find((e) => e.kind === ENTITY_KINDS.STATE_ENVELOPE && e.entityKey === "workspace");
  const baseEnvelope = (envelopeEntity?.payload as Partial<OpenSecondState> | undefined) ?? undefined;
  const hasCoreRows = hydrated.rooms.length > 0 || hydrated.agents.length > 0 || hydrated.activeMessages.length > 0;
  if (!baseEnvelope && !hasCoreRows) return undefined;

  const approvalsEntity = hydrated.entities.filter((e) => e.kind === ENTITY_KINDS.APPROVALS);
  const approvals = approvalsEntity.length > 0 ? approvalsEntity.map((e) => e.payload as Approval) : (baseEnvelope?.approvals ?? undefined);

  const notifEntity = hydrated.entities.find((e) => e.kind === ENTITY_KINDS.ROOM_NOTIFICATIONS && e.entityKey === String(roomId));
  const notifPage = notifEntity?.payload as RoomNotificationPage | undefined;

  const sameBaseRoom = baseEnvelope?.room === roomId;

  const contextEntity = hydrated.entities.find((e) => e.kind === ENTITY_KINDS.ROOM_CONTEXT && e.entityKey === String(roomId));
  const roomContext = contextEntity
    ? (contextEntity.payload as RoomContextUsage | null)
    : sameBaseRoom
      ? (baseEnvelope?.roomContext ?? null)
      : null;

  const pinnedEntity = hydrated.entities.find((e) => e.kind === ENTITY_KINDS.PINNED_MESSAGES && e.entityKey === String(roomId));
  const pinned = pinnedEntity ? (pinnedEntity.payload as PinnedMessage[]) : sameBaseRoom ? (baseEnvelope?.pinned ?? []) : [];

  const roomRows: RoomRow[] = hydrated.rooms.map((room) => {
    const members = hydrated.roomMembersByRoom[room.id];
    const base = room.data;
    return {
      ...base,
      id: room.id,
      name: room.name,
      space: room.spaceId,
      parent: room.parentId,
      task: room.taskId,
      kind: room.kind,
      visibility: room.visibility,
      active: !room.archived,
      starred: room.starred,
      unread: room.unreadCount,
      last: room.lastMessagePreview,
      lastAt: room.lastMessageAt,
      lastId: room.lastMessageId,
      lastMine: room.lastMine,
      leadAgentId: room.leadAgentId,
      groupBrief: room.groupBrief,
      groupBriefVersion: room.groupBriefVersion,
      groupBriefUpdatedBy: room.groupBriefUpdatedBy,
      busy: false,
      doing: null,
      working: [],
      ...(members && members.length > 0 ? { agents: members.map(groupMemberToScopeAgent) } : {}),
    };
  });

  const activeRoom = hydrated.rooms.find((r) => r.id === roomId);
  const activeThreadRecord = hydrated.threads.find((t) => t.id === roomId || t.roomId === roomId);
  const threadTaskId = activeRoom?.taskId ?? activeThreadRecord?.taskId ?? activeThreadRecord?.summary.work?.taskId ?? null;
  const threadParentId =
    activeRoom?.parentId ??
    activeThreadRecord?.parentRoomId ??
    activeThreadRecord?.summary.parentThreadId ??
    activeThreadRecord?.summary.channelId ??
    null;
  const projectedThread: ThreadMeta | null =
    sameBaseRoom && baseEnvelope?.thread && baseEnvelope.thread.room === roomId
      ? { ...baseEnvelope.thread, running: false }
      : threadTaskId !== null
        ? {
            room: roomId,
            parent: threadParentId ?? 1,
            parentName: hydrated.rooms.find((r) => r.id === (threadParentId ?? 1))?.name ?? "Main",
            task: threadTaskId,
            anchor: activeRoom?.data.anchor ?? activeThreadRecord?.summary.anchorMessageId ?? null,
            anchorPreview: activeThreadRecord?.summary.anchorPreview ?? null,
            running: false,
          }
        : null;
  const agents: AgentRow[] = hydrated.agents.map(toAgentRow);
  const starred = hydrated.rooms.filter((r) => r.starred).map((r) => r.id);
  const committedMessages = hydrated.activeMessages.filter((m) => m.id > 0);

  return {
    ...(baseEnvelope ?? {}),
    on: baseEnvelope?.on ?? true,
    room: roomId,
    busy: false,
    live: null,
    unread: activeRoom ? activeRoom.unreadCount > 0 : false,
    earlier: activeRoom ? activeRoom.hasEarlier : false,
    chat: committedMessages,
    rooms: roomRows,
    agents,
    agentsNow: [],
    executions: [],
    queued: [],
    starred,
    thread: projectedThread,
    ...(approvals ? { approvals } : {}),
    ...(notifPage ? { roomNotifications: notifPage } : {}),
    roomContext,
    pinned,
  } as OpenSecondState;
}

/** Projects a complete `GroupInfoResponse` from SQLite mirror rows so Group Info renders at 0 ms. */
export function projectGroupInfo(hydrated: HydratedMirrorState, roomId: number): GroupInfoResponse | undefined {
  const cached = hydrated.entities.find((e) => e.kind === ENTITY_KINDS.GROUP_INFO && e.entityKey === String(roomId));
  const room = hydrated.rooms.find((r) => r.id === roomId);
  const members = hydrated.roomMembersByRoom[roomId] ?? [];

  if (cached?.payload && typeof cached.payload === "object") {
    const base = cached.payload as GroupInfoResponse;
    const space = hydrated.spaces.find((s) => s.id === (room?.spaceId ?? base.spaceId));
    const memberViews = members.length > 0 ? members.map((m) => m.data) : base.members;
    const guestCount = memberViews.filter((m) => m.isGuest).length;
    const extCount = base.externalConnections?.length ?? 0;
    return {
      ...base,
      name: room?.name ?? base.name,
      spaceId: room?.spaceId ?? base.spaceId,
      spaceName: space?.name ?? base.spaceName,
      archived: room?.archived ?? base.archived,
      starred: room?.starred ?? base.starred,
      groupBrief: room ? room.groupBrief : base.groupBrief,
      groupBriefVersion: room ? room.groupBriefVersion : base.groupBriefVersion,
      groupBriefUpdatedBy: room ? room.groupBriefUpdatedBy : base.groupBriefUpdatedBy,
      leadAgentId: room ? room.leadAgentId : base.leadAgentId,
      members: memberViews,
      agentCount: memberViews.length,
      guestCount,
      memberCount: 1 + memberViews.length + extCount,
    };
  }

  if (!room) return undefined;
  const space = hydrated.spaces.find((s) => s.id === room.spaceId);
  const memberViews = members.map((m) => m.data);
  const guestCount = memberViews.filter((m) => m.isGuest).length;
  const notifEntity = hydrated.entities.find((e) => e.kind === ENTITY_KINDS.ROOM_NOTIFICATIONS && e.entityKey === String(roomId));
  const rawNotif = notifEntity?.payload as RoomNotificationPage | RoomNotificationPrefs | undefined;
  const notifPage: RoomNotificationPage =
    rawNotif && typeof rawNotif === "object" && "notifications" in rawNotif && rawNotif.notifications
      ? rawNotif
      : (() => {
          const prefs = rawNotif as RoomNotificationPrefs | undefined;
          const mode = normalizeNotificationMode(prefs?.mode ?? room.notificationMode);
          return {
            room: roomId,
            effectiveMode: mode,
            notifications: prefs ?? { mode },
          };
        })();
  const pinnedCountEntity = hydrated.entities.find((e) => e.kind === ENTITY_KINDS.PINNED_COUNT && e.entityKey === String(roomId));
  const pinnedCount =
    typeof pinnedCountEntity?.payload === "number" && Number.isFinite(pinnedCountEntity.payload) ? pinnedCountEntity.payload : 0;
  return {
    room: room.id,
    name: room.name,
    kind: room.kind,
    visibility: room.visibility,
    spaceId: room.spaceId,
    spaceName: space?.name ?? "Personal",
    archived: room.archived,
    starred: room.starred,
    muted: notifPage.effectiveMode === "muted",
    notifications: notifPage,
    groupBrief: room.groupBrief,
    groupBriefVersion: room.groupBriefVersion,
    groupBriefUpdatedBy: room.groupBriefUpdatedBy,
    leadAgentId: room.leadAgentId,
    members: memberViews,
    agentCount: memberViews.length,
    guestCount,
    memberCount: 1 + memberViews.length,
    counts: {
      appsTools: 0,
      media: 0,
      pinned: pinnedCount,
      threads: hydrated.threads.filter((t) => t.parentRoomId === room.id).length,
    },
  };
}

/** Projects a complete `AgentInfoResponse` from SQLite mirror rows so Agent Info renders at 0 ms. */
export function projectAgentInfo(hydrated: HydratedMirrorState, agentId: string): AgentInfoResponse | undefined {
  const agent = hydrated.agents.find((a) => a.id === agentId);
  if (!agent) return undefined;
  if (isAgentInfoResponse(agent.data)) {
    return agent.data;
  }
  const space = hydrated.spaces.find((s) => s.id === agent.homeSpaceId);
  const nowMonth = new Date().toISOString().slice(0, 7);
  const modelLabel = agent.brainModel ?? "Auto";
  return {
    id: agent.id,
    name: agent.name,
    role: agent.role,
    instructions: agent.instructions,
    homeSpaceId: agent.homeSpaceId,
    homeSpaceName: space?.name ?? "Personal",
    principal: (agent.data as { principal?: string }).principal ?? "owner",
    principalKind: agent.principalKind,
    active: agent.active,
    availabilityStatus: normalizeAvailability(agent.availabilityStatus),
    dmRoomId: agent.dmRoomId,
    notifications: normalizeNotificationMode(agent.notificationMode),
    counts: {
      media: 0,
      memory: 0,
      starred: 0,
      threads: hydrated.threads.filter((t) => t.assigneeAgentId === agent.id).length,
    },
    appsTools: { count: 0, items: [] },
    approvalsLimits: {
      escalationPolicy: "direct_owner",
      exemptionsCount: 0,
      maxConcurrentThreads: 4,
      pendingApprovals: (agent.data as AgentRow).pendingApprovals ?? 0,
      summary: "Default",
      workerShell: true,
    },
    modelCompute: {
      brain: agent.brain,
      defaultModel: agent.brainModel,
      defaultProvider: agent.brainProvider,
      label: modelLabel,
    },
    monthlyLimit: {
      brake: "ok",
      limitCents: agent.monthlyLimitCents,
      periodMonth: nowMonth,
      reservedCents: 0,
      spentCents: agent.budgetSpentCents,
      utilizationPct: agent.monthlyLimitCents ? Math.min(100, Math.round((agent.budgetSpentCents / agent.monthlyLimitCents) * 100)) : null,
    },
    groupsInCommon: [],
    availableGroups: [],
  };
}
