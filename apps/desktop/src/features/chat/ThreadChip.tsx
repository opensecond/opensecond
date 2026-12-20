import type { AnchorThread } from "@/api/types.ts";
import { CastTile, type TeammateRole } from "@/design-system/index.ts";

/** What a thread is at, in a word or two: "4/5" while working on a plan, its own line otherwise. */
export function threadChipDetail(t: AnchorThread): { text: string; label: string } {
  const hasPlan = typeof t.planTotal === "number" && t.planTotal > 0;
  if (t.status === "working" && hasPlan) {
    return { text: `${t.planDone ?? 0}/${t.planTotal}`, label: `Working, ${t.planDone ?? 0} of ${t.planTotal} steps` };
  }
  if (t.status === "done") return { text: "Resolved", label: "Resolved" };
  if (t.status === "canceled") return { text: "Stopped", label: "Stopped" };
  const live = t.live?.trim();
  if (live) return { text: live, label: live };
  if (t.status === "waiting") return { text: "waiting on you", label: "Waiting on you" };
  if (t.status === "working") return { text: "working", label: "Working" };
  const replies = t.replies > 0 ? `${t.replies} ${t.replies === 1 ? "reply" : "replies"}` : "new";
  return { text: replies, label: replies };
}

/**
 * A working thread under the reply that started it (W1.1): `↳ [face] Billing PR · 4/5 · Open →`. It opens the thread in
 * the right sidebar.
 */
export function ThreadChip({ thread, role, onOpen }: { thread: AnchorThread; role: TeammateRole; onOpen: () => void }) {
  const detail = threadChipDetail(thread);
  const testIdKey = thread.task > 0 ? thread.task : thread.room;
  return (
    <button
      type="button"
      data-testid={`anchor-thread-${testIdKey}`}
      data-status={thread.status}
      aria-label={`${thread.title}: ${detail.label}. Open thread`}
      onClick={onOpen}
      className="inline-flex h-8 max-w-full items-center gap-[7px] rounded-full border border-[var(--eh-border-subtle)] pr-[13px] pl-2.5 text-list text-[var(--eh-text-muted)] transition-colors duration-150 hover:border-[var(--eh-border-heavy)] focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--eh-focus-ring)]"
    >
      <span aria-hidden="true" className="shrink-0 text-[var(--eh-text-faint)]">
        ↳
      </span>
      <CastTile role={role} size={18} radius={6} />
      <span className="max-w-[200px] truncate font-semibold text-[var(--eh-text)]">{thread.title}</span>
      <span aria-hidden="true" className="text-[var(--eh-text-faint)]">
        ·
      </span>
      <span className="truncate tabular-nums">{detail.text}</span>
      <span aria-hidden="true" className="text-[var(--eh-text-faint)]">
        ·
      </span>
      <span className="shrink-0 font-medium whitespace-nowrap text-[var(--eh-text)]">Open →</span>
    </button>
  );
}
