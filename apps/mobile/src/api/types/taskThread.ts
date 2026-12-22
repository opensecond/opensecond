import type { ChatFile, QuoteInput } from "./chat";
import type { Instant } from "./common";
import type { RoomTarget } from "./roomTarget";
import type { AttentionSurface, CanonicalThreadGroup, ExecutionActivity, ThreadStatus } from "./sessions";
import type { TaskStatus } from "./tasks";

/** Summary of an anchored task thread displayed under its parent message and on the Sessions screen. */
export interface AnchorThread {
  room: number;
  task: number;
  key: string;
  title: string;
  status: TaskStatus;
  live?: string | null;
  planDone?: number | null;
  planTotal?: number | null;
  replies: number;
  unread?: number;
  lastAt?: Instant | null;
  threadGroup?: CanonicalThreadGroup | null;
  surface?: AttentionSurface | null;
  statusSummary?: string | null;
  threadStatus?: ThreadStatus | null;
  executionActivity?: ExecutionActivity | null;
}

/** Metadata carried when viewing a task thread room or task page. */
export interface ThreadMeta {
  room: number;
  parent: number;
  parentName: string;
  task: number;
  anchor?: number | null;
  anchorPreview?: string | null;
  running?: boolean;
}

/** POST /api/messages/{id}/branch request body. */
export interface BranchTaskRequest {
  title?: string;
  brief?: string;
  model?: string;
  target?: RoomTarget;
  start?: boolean;
}

/** POST /api/messages/{id}/branch reply. */
export interface BranchTaskReply {
  ok: boolean;
  task: number;
  key: string;
  room: number;
  parent: number;
  anchor: number;
  thread: AnchorThread;
}

/** POST /api/runner/sessions/{id}/track request body. */
export interface TrackSessionRequest {
  room?: number;
  title?: string;
}

/** POST /api/runner/sessions/{id}/track reply. */
export interface TrackSessionReply {
  ok: boolean;
  task: number;
  key: string;
  room: number;
  parent: number;
  anchor: number;
  session: string;
  thread: AnchorThread;
}

/** POST /api/rooms/{id}/steer request body. */
export interface ThreadSteerRequest {
  text: string;
  files: ChatFile[];
  replyTo?: number;
  /** Exact excerpt quoted from the replied-to message (trimmed; at most 1 000 characters). */
  replyQuote?: string;
  /** Ordered quotes attached to this message (max 8). */
  quotes?: QuoteInput[];
}

/** POST /api/rooms/{id}/steer reply. */
export interface ThreadSteerReply {
  ok: boolean;
  room: number;
  task: number;
  message: number;
  to: "assistant" | "worker" | "session";
  session?: string | null;
  queued?: boolean;
}
