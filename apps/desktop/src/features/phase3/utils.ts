export function isoDayOffset(daysOffset: number, base = new Date()): string {
  const next = new Date(base.getTime());
  next.setUTCHours(12, 0, 0, 0);
  next.setUTCDate(next.getUTCDate() + daysOffset);
  return next.toISOString().slice(0, 10);
}

export function todayIsoDay(now = new Date()): string {
  const yyyy = now.getFullYear();
  const mm = String(now.getMonth() + 1).padStart(2, "0");
  const dd = String(now.getDate()).padStart(2, "0");
  return `${yyyy}-${mm}-${dd}`;
}

export function formatRelativeTime(iso: string | null | undefined, nowMs = Date.now()): string {
  if (!iso) return "";
  const ts = Date.parse(iso);
  if (!Number.isFinite(ts)) return iso;
  const diffSec = Math.round((nowMs - ts) / 1000);
  if (diffSec < 0) {
    const absSec = Math.abs(diffSec);
    if (absSec < 60) return "in <1m";
    if (absSec < 3600) return `in ${Math.round(absSec / 60)}m`;
    if (absSec < 86_400) return `in ${Math.round(absSec / 3600)}h`;
    return `in ${Math.round(absSec / 86_400)}d`;
  }
  if (diffSec < 45) return "just now";
  if (diffSec < 3600) return `${Math.floor(diffSec / 60)}m ago`;
  if (diffSec < 86_400) return `${Math.floor(diffSec / 3600)}h ago`;
  const days = Math.floor(diffSec / 86_400);
  if (days < 14) return `${days}d ago`;
  return new Date(ts).toLocaleDateString(undefined, { month: "short", day: "numeric" });
}

export function formatDayLabel(day: string | null | undefined, today = todayIsoDay()): string {
  if (!day) return "";
  if (day === today) return "Today";
  const a = Date.parse(`${day}T12:00:00Z`);
  const b = Date.parse(`${today}T12:00:00Z`);
  if (Number.isFinite(a) && Number.isFinite(b)) {
    const deltaDays = Math.round((a - b) / 86_400_000);
    if (deltaDays === -1) return "Yesterday";
    if (deltaDays === 1) return "Tomorrow";
    if (deltaDays < -1) return `${Math.abs(deltaDays)}d overdue`;
    if (deltaDays <= 7) return `In ${deltaDays}d`;
  }
  return day;
}

export function formatElapsedSince(iso: string | null | undefined, nowMs = Date.now()): string {
  if (!iso) return "0s";
  const ts = Date.parse(iso);
  if (!Number.isFinite(ts)) return "0s";
  const sec = Math.max(0, Math.floor((nowMs - ts) / 1000));
  if (sec < 60) return `${sec}s`;
  const min = Math.floor(sec / 60);
  const remSec = sec % 60;
  if (min < 60) return `${min}m ${String(remSec).padStart(2, "0")}s`;
  const hr = Math.floor(min / 60);
  return `${hr}h ${min % 60}m`;
}

export function formatBytes(bytes: number | null | undefined): string {
  if (bytes === null || bytes === undefined || !Number.isFinite(bytes)) return "Unknown size";
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  if (bytes < 1024 * 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
  return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GB`;
}

export function formatCurrency(cents: number | null | undefined, currency?: string | null): string | null {
  if (cents === null || cents === undefined || !Number.isFinite(cents)) return null;
  const code = (currency ?? "USD").toUpperCase();
  try {
    return new Intl.NumberFormat(undefined, { style: "currency", currency: code }).format(cents / 100);
  } catch {
    return `${(cents / 100).toFixed(2)} ${code}`;
  }
}

export function shortSha(sha256: string | null | undefined): string {
  if (!sha256) return "";
  return sha256.length <= 14 ? sha256 : `${sha256.slice(0, 12)}…`;
}

export function goalDotVar(goalId: number | null | undefined): string {
  if (!goalId || goalId < 1) return "var(--eh-text-faint)";
  const idx = ((goalId - 1) % 7) + 1;
  return `var(--eh-goal-${idx})`;
}

export async function copyToClipboard(text: string): Promise<boolean> {
  const clipboard = typeof navigator !== "undefined" ? navigator.clipboard : undefined;
  if (!clipboard?.writeText) return false;
  try {
    await clipboard.writeText(text);
    return true;
  } catch {
    return false;
  }
}

/** Attaches a `.catch` handler to optional async event actions so callbacks never float unhandled rejections. */
export function fireAndForget(task: Promise<unknown> | void): void {
  if (task instanceof Promise) {
    task.catch(() => undefined);
  }
}
