export interface SliceLayout {
  weights: readonly number[];
  visibleCount: number;
  overflowCount: number;
}

export interface DonePillInput {
  scrolledUp: boolean;
  unreadSinceScroll: number;
  lastAssistantSettled?: boolean;
  lastAssistantPreview?: string | null;
}

export interface DonePillState {
  visible: boolean;
  label: string;
  count: number;
  preview: string | null;
}

export interface AnswerPeekEvent {
  roomId: number;
  roomTitle: string;
  authorName: string | null;
  preview: string;
  messageId: number | null;
  receivedAtMs: number;
}

export interface CreateAnswerPeekEventInput {
  activeRoomId: number | null;
  incomingRoomId: number;
  roomTitle: string;
  authorName?: string | null;
  preview: string;
  messageId?: number | null;
  nowMs?: number;
}

export interface FoldedWorkSummaryInput {
  durationMs?: number | null;
  steps?: number | null;
  files?: number | null;
  added?: number | null;
  removed?: number | null;
  commands?: number | null;
}

export interface UploadAttachmentLike {
  status?: "queued" | "uploading" | "uploaded" | "ready" | "failed" | "error" | (string & {});
  failed?: boolean;
  error?: string | null;
}

const DEFAULT_MAX_VISIBLE_SLICES = 6;
const MAX_PREVIEW_CHARS = 120;
const DEFAULT_PUSH_SUPPRESSION_WINDOW_MS = 8_000;

function positiveInt(value: number | null | undefined): number {
  if (typeof value !== "number" || !Number.isFinite(value)) return 0;
  return Math.max(0, Math.floor(value));
}

function isFailedAttachment(attachment: UploadAttachmentLike): boolean {
  const status = attachment.status?.trim().toLowerCase();
  return attachment.failed === true || status === "failed" || status === "error" || Boolean(attachment.error);
}

/** Computes relative flex weights for expandable chat slice rails while keeping siblings visible. */
export function computeSliceLayout(totalCount: number, activeIndex: number | null, maxVisible = DEFAULT_MAX_VISIBLE_SLICES): SliceLayout {
  const safeTotal = positiveInt(totalCount);
  const safeMax = Number.isFinite(maxVisible) ? Math.max(1, Math.floor(maxVisible)) : DEFAULT_MAX_VISIBLE_SLICES;
  const visibleCount = Math.min(safeTotal, safeMax);
  const overflowCount = Math.max(0, safeTotal - visibleCount);

  if (visibleCount <= 1) {
    return {
      weights: visibleCount === 1 ? [1] : [],
      visibleCount,
      overflowCount,
    };
  }

  if (activeIndex === null || !Number.isInteger(activeIndex) || activeIndex < 0 || activeIndex >= visibleCount) {
    return {
      weights: Array<number>(visibleCount).fill(1),
      visibleCount,
      overflowCount,
    };
  }

  const expandedWeight = Math.min(4.2, Math.max(2.2, visibleCount * 0.85));
  const weights = Array.from({ length: visibleCount }, (_, idx) => (idx === activeIndex ? expandedWeight : 1));
  return { weights, visibleCount, overflowCount };
}

/** Derives visibility, label, count, and preview text for the scrolled-up Done/New reply pill. */
export function deriveDonePillState(input: DonePillInput): DonePillState {
  const unread = positiveInt(input.unreadSinceScroll);
  if (!input.scrolledUp || (unread <= 0 && !input.lastAssistantSettled)) {
    return { visible: false, label: "", count: 0, preview: null };
  }

  const trimmed = input.lastAssistantPreview?.trim() ?? "";
  const trimmedPreview = trimmed.length > 0 ? trimmed : null;

  if (input.lastAssistantSettled && unread <= 1) {
    return {
      visible: true,
      label: "Done",
      count: Math.max(1, unread),
      preview: trimmedPreview,
    };
  }

  if (unread === 1) {
    return {
      visible: true,
      label: "New reply",
      count: 1,
      preview: trimmedPreview,
    };
  }

  return {
    visible: true,
    label: `${unread} new replies`,
    count: unread,
    preview: trimmedPreview,
  };
}

/** Creates an in-app answer peek banner event for messages arriving outside the active room. */
export function createAnswerPeekEvent(input: CreateAnswerPeekEventInput): AnswerPeekEvent | null {
  if (input.incomingRoomId === input.activeRoomId) return null;

  const collapsed = input.preview.replace(/\s+/g, " ").trim();
  if (collapsed.length === 0) return null;

  const preview = collapsed.length > MAX_PREVIEW_CHARS ? `${collapsed.slice(0, MAX_PREVIEW_CHARS - 1).trimEnd()}…` : collapsed;
  const author = input.authorName?.trim() ?? "";

  return {
    roomId: input.incomingRoomId,
    roomTitle: input.roomTitle.trim(),
    authorName: author.length > 0 ? author : null,
    preview,
    messageId: input.messageId ?? null,
    receivedAtMs: input.nowMs ?? Date.now(),
  };
}

/** Returns true when a foreground push duplicates a recently shown answer peek event. */
export function shouldSuppressForegroundPush(
  recentPeeks: readonly AnswerPeekEvent[],
  roomId: number,
  messageId: number | null | undefined,
  nowMs: number,
  windowMs = DEFAULT_PUSH_SUPPRESSION_WINDOW_MS,
): boolean {
  if (!Number.isFinite(nowMs) || !Number.isFinite(windowMs) || windowMs < 0) return false;

  return recentPeeks.some((peek) => {
    if (peek.roomId !== roomId) return false;
    const ageMs = nowMs - peek.receivedAtMs;
    if (ageMs < 0 || ageMs > windowMs) return false;
    return messageId == null || peek.messageId == null || peek.messageId === messageId;
  });
}

function formatWorkedDuration(durationMs: number | null | undefined): string | null {
  if (typeof durationMs !== "number" || !Number.isFinite(durationMs) || durationMs < 1000) {
    return null;
  }

  const totalSeconds = Math.floor(durationMs / 1000);
  if (totalSeconds < 60) {
    return `Worked for ${totalSeconds}s`;
  }

  const totalMinutes = Math.floor(totalSeconds / 60);
  if (totalMinutes < 60) {
    return `Worked for ${totalMinutes}m`;
  }

  const hours = Math.floor(totalMinutes / 60);
  const minutes = totalMinutes % 60;
  return minutes > 0 ? `Worked for ${hours}h ${minutes}m` : `Worked for ${hours}h`;
}

/** Formats a compact single-line summary for a collapsed work run, or null when empty. */
export function formatFoldedWorkSummary(input: FoldedWorkSummaryInput): string | null {
  const parts: string[] = [];

  const duration = formatWorkedDuration(input.durationMs);
  if (duration) parts.push(duration);

  const files = positiveInt(input.files);
  const added = positiveInt(input.added);
  const removed = positiveInt(input.removed);
  const steps = positiveInt(input.steps);
  const commands = positiveInt(input.commands);

  if (files > 0) {
    const fileLabel = `${files} ${files === 1 ? "file" : "files"}`;
    parts.push(added > 0 || removed > 0 ? `${fileLabel} +${added} -${removed}` : fileLabel);
  } else if (steps > 0) {
    parts.push(`${steps} ${steps === 1 ? "step" : "steps"}`);
  } else if (commands > 0) {
    parts.push(`${commands} ${commands === 1 ? "command" : "commands"}`);
  }

  return parts.length > 0 ? parts.join(" · ") : null;
}

/** Allows optimistic sending with queued/uploading attachments while blocking failed-only sends. */
export function canSendWithPendingUploads(text: string, attachments: readonly UploadAttachmentLike[]): boolean {
  if (text.trim().length > 0) return true;
  if (attachments.length === 0) return false;
  return attachments.every((attachment) => !isFailedAttachment(attachment));
}

/** Returns true when at least one non-failed attachment is still queued or uploading. */
export function hasUploadingAttachments(attachments: readonly UploadAttachmentLike[]): boolean {
  return attachments.some((attachment) => {
    if (isFailedAttachment(attachment)) return false;
    const status = attachment.status?.trim().toLowerCase();
    return status === "uploading" || status === "queued";
  });
}
