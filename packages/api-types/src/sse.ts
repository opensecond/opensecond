import type { components } from "./generated.js";

type ApprovalState = components["schemas"]["ApprovalState"];
type ChatMsg = components["schemas"]["ChatMessage"];
type Live = components["schemas"]["Live"];
type LiveActivityGroup = components["schemas"]["LiveActivityGroup"];
type LivePlanItem = components["schemas"]["LivePlanItem"];
type LiveStep = components["schemas"]["LiveStep"];
type LiveSubagent = components["schemas"]["LiveSubagent"];
type LiveTypingEvent = components["schemas"]["LiveTypingEvent"];
type NotificationMode = components["schemas"]["NotificationMode"];
type QueuedMessage = components["schemas"]["QueuedMessage"];
type RoomNotificationPrefs = components["schemas"]["RoomNotificationPrefs"];
type ThinkingStep = components["schemas"]["ThinkingStep"];
type Timestamp = components["schemas"]["Timestamp"];

/** SSE payloads for the room live stream (`GET /api/live`). */
export const LIVE_STREAM_V5 = 5;

export interface LiveSnapshot {
  seq: number;
  live: Live | null;
  /** Other Agents' live turns running beside the room's own (`?v=4`), each naming its Agent. */
  lanes?: Live[];
}

export interface LiveDelta {
  turn: number;
  seq: number;
  start?: boolean;
  text: string;
  agentId?: string | null;
  agentName?: string | null;
}

export interface LiveThink {
  turn: number;
  seq: number;
  start?: boolean;
  text: string;
  heading?: string | null;
  agentId?: string | null;
  agentName?: string | null;
}

export interface LiveStepEvent {
  turn: number;
  seq: number;
  doing?: string | null;
  steps?: LiveStep[];
  groups?: LiveActivityGroup[];
  agentId?: string | null;
  agentName?: string | null;
}

export interface LivePlanEvent {
  turn: number;
  seq: number;
  source?: string | null;
  items: LivePlanItem[];
  thinkingSteps?: ThinkingStep[];
  agentId?: string | null;
  agentName?: string | null;
}

export interface LiveSubagentEvent {
  turn: number;
  seq: number;
  subagents: LiveSubagent[];
  agentId?: string | null;
  agentName?: string | null;
}

export interface LiveMessageEvent {
  seq?: number | null;
  roomId?: number | null;
  turn?: number | null;
  message: ChatMsg;
  agentId?: string | null;
  agentName?: string | null;
  clientId?: string | null;
  isGuestAuthored?: boolean;
}

export type TurnEndReason = "replied" | "no_reply" | "stopped" | "failed" | "idle" | (string & {});

export interface LiveTurnEnd {
  turn: number;
  seq: number;
  reason: TurnEndReason;
  messageId?: number | null;
  agentId?: string | null;
  agentName?: string | null;
}

export interface LiveQueueEvent {
  queued: QueuedMessage[];
}

export type RoomStreamEvent =
  | { kind: "snapshot"; payload: LiveSnapshot }
  | { kind: "delta"; payload: LiveDelta }
  | { kind: "think"; payload: LiveThink }
  | { kind: "step"; payload: LiveStepEvent }
  | { kind: "plan"; payload: LivePlanEvent }
  | { kind: "subagent"; payload: LiveSubagentEvent }
  | { kind: "typing"; payload: LiveTypingEvent }
  | { kind: "chat_message"; payload: LiveMessageEvent }
  | { kind: "turn_end"; payload: LiveTurnEnd }
  | { kind: "queue"; payload: LiveQueueEvent };

/** SSE payload for approval updates. */
export interface ApprovalsEvent {
  id: number;
  status?: string;
  state: ApprovalState;
  pending: number;
}

/** SSE payload for room notification preference updates. */
export interface RoomNotificationsEvent {
  room: number;
  notifications: RoomNotificationPrefs;
  effectiveMode: NotificationMode;
  updatedAt: Timestamp;
}

/** SSE payload for goal updates. */
export interface GoalsEvent {
  goalId?: number | null;
  change: "set" | "dropped" | "links" | "snoozed" | (string & {});
}
