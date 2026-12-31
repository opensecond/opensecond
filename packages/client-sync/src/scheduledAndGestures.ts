export type SendScheduleChoice = "now" | "after_this" | "tonight";

export interface SendOption {
  id: SendScheduleChoice;
  label: string;
  detail: string;
  /** Busy send mode when applicable ("interrupt" for now when busy, "queue" for after_this). */
  mode?: "interrupt" | "queue";
  /** RFC 3339 ISO timestamp when scheduled ("tonight"). */
  sendAt?: string;
}

export interface ScheduledMessageItem {
  id: number;
  roomId: number;
  text: string;
  deliverAt: string;
  status: string;
  createdAt: string;
}

export interface PullBackCheckMessage {
  id: number;
  mine: boolean;
  event?: boolean;
  text?: string;
}

export interface PullBackResult {
  recalled: boolean;
  cancelledTurn: boolean;
  messageId: number;
  roomId: number;
  text: string;
}

export type GalleryDetent = "keyboard" | "expanded";
export type GalleryDetentOutcome = GalleryDetent | "closed";

export const GALLERY_DETENTS = {
  keyboardSlotRatio: 0.36,
  expandedRatio: 0.88,
} as const;

const TONIGHT_HOUR = 20;
const TONIGHT_LABEL_MIN_HOUR = 18;
const SHORT_MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"] as const;

function isSameLocalDay(a: Date, b: Date): boolean {
  return a.getFullYear() === b.getFullYear() && a.getMonth() === b.getMonth() && a.getDate() === b.getDate();
}

function formatLocalTime(date: Date): string {
  const hours24 = date.getHours();
  const period = hours24 >= 12 ? "PM" : "AM";
  const hours12 = hours24 % 12 === 0 ? 12 : hours24 % 12;
  const minutes = String(date.getMinutes()).padStart(2, "0");
  return `${hours12}:${minutes} ${period}`;
}

function clampIndex(index: number, maxIndex: number): number {
  const safe = Number.isFinite(index) ? Math.trunc(index) : 0;
  return Math.max(0, Math.min(maxIndex, safe));
}

/**
 * Computes 20:00:00.000 local time on `now`'s calendar day, or the next calendar day
 * when `now` is already at or past 20:00 local time. Returns an RFC 3339 UTC ISO string.
 */
export function computeTonightTimestamp(now: Date = new Date()): string {
  const target = new Date(now.getTime());
  if (target.getHours() >= TONIGHT_HOUR) {
    target.setDate(target.getDate() + 1);
  }
  target.setHours(TONIGHT_HOUR, 0, 0, 0);
  return target.toISOString();
}

/**
 * Formats an ISO timestamp for compact scheduled-send chips using local calendar dates.
 * Returns `iso` unchanged if it cannot be parsed as a valid date.
 */
export function formatScheduledTimeLabel(iso: string, now: Date = new Date()): string {
  const target = new Date(iso);
  if (Number.isNaN(target.getTime())) {
    return iso;
  }

  const timeLabel = formatLocalTime(target);
  if (isSameLocalDay(target, now)) {
    return target.getHours() >= TONIGHT_LABEL_MIN_HOUR ? `Tonight ${timeLabel}` : `Today ${timeLabel}`;
  }

  const tomorrow = new Date(now.getFullYear(), now.getMonth(), now.getDate() + 1);
  if (isSameLocalDay(target, tomorrow)) {
    return `Tomorrow ${timeLabel}`;
  }

  const month = SHORT_MONTHS[target.getMonth()] ?? "Jan";
  return `${month} ${target.getDate()}, ${timeLabel}`;
}

/** Builds the hold-to-send scheduling options for idle vs. busy room states. */
export function buildSendOptions(isBusy: boolean, now: Date = new Date()): SendOption[] {
  const sendAt = computeTonightTimestamp(now);
  const nowOption: SendOption = isBusy
    ? {
        id: "now",
        label: "Now",
        detail: "Interrupt and send right away",
        mode: "interrupt",
      }
    : {
        id: "now",
        label: "Now",
        detail: "Send right away",
      };

  const options: SendOption[] = [nowOption];
  if (isBusy) {
    options.push({
      id: "after_this",
      label: "After this one",
      detail: "Queue behind the running turn",
      mode: "queue",
    });
  }
  options.push({
    id: "tonight",
    label: "Tonight",
    detail: formatScheduledTimeLabel(sendAt, now),
    sendAt,
  });

  return options;
}

/**
 * Returns true when `messageId` is a user-authored non-event message with no subsequent
 * non-user, non-event reply committed after it.
 */
export function canPullBackMessage(messages: readonly PullBackCheckMessage[], messageId: number): boolean {
  const target = messages.find((m) => m.id === messageId);
  if (!target || !target.mine || target.event === true) {
    return false;
  }
  return !messages.some((m) => m.id > target.id && !m.mine && !m.event);
}

/** Uses the custom in-app photo gallery sheet only on iOS; Android uses the native System Photo Picker. */
export function shouldUseInAppPhotoGallery(platform: string): boolean {
  return platform === "ios";
}

/** Returns the inclusive ascending index range between `anchorIndex` and `currentIndex`, clamped to `[0, totalCount - 1]`. */
export function computeDragSelectionRange(anchorIndex: number, currentIndex: number, totalCount: number): number[] {
  if (!Number.isFinite(totalCount) || totalCount <= 0) {
    return [];
  }
  const maxIndex = Math.floor(totalCount) - 1;
  if (maxIndex < 0) {
    return [];
  }
  const a = clampIndex(anchorIndex, maxIndex);
  const b = clampIndex(currentIndex, maxIndex);
  const start = Math.min(a, b);
  const end = Math.max(a, b);
  return Array.from({ length: end - start + 1 }, (_, offset) => start + offset);
}

/** Applies a drag-selection sweep over `[anchorIndex..currentIndex]` starting from `initialSelected`. */
export function applyDragSelection(
  initialSelected: ReadonlySet<string>,
  itemIds: readonly string[],
  anchorIndex: number,
  currentIndex: number,
  mode: "select" | "deselect",
): string[] {
  const range = computeDragSelectionRange(anchorIndex, currentIndex, itemIds.length);
  const next = new Set(initialSelected);
  for (const idx of range) {
    const id = itemIds[idx];
    if (id === undefined) continue;
    if (mode === "select") {
      next.add(id);
    } else {
      next.delete(id);
    }
  }
  return Array.from(next);
}

/** Resolves the resting detent (or close outcome) for the two-detent in-app photo gallery sheet. */
export function resolveGalleryDetent(current: GalleryDetent, dragDy: number, velocityY: number): GalleryDetentOutcome {
  if (current === "keyboard") {
    if (dragDy <= -60 || velocityY <= -500) return "expanded";
    if (dragDy >= 80 || velocityY >= 600) return "closed";
    return "keyboard";
  }

  if (dragDy >= 220 || velocityY >= 1200) return "closed";
  if (dragDy >= 70 || velocityY >= 500) return "keyboard";
  return "expanded";
}
