import { formatScheduledTimeLabel, type ScheduledMessageItem } from "@opensecond/client-sync/scheduledAndGestures";
import { Icon } from "@/design-system/index.ts";

export interface ScheduledMessagesTrayProps {
  items: readonly ScheduledMessageItem[];
  onCancel: (id: number) => void;
  compact?: boolean;
}

/** Displays pending scheduled messages for the room with a cancel action. */
export function ScheduledMessagesTray({ items, onCancel, compact = false }: ScheduledMessagesTrayProps) {
  if (items.length === 0) return null;

  const list = items.map((item) => (
    <div key={item.id} className="flex items-center gap-2 rounded-[var(--eh-radius-md)] px-2 py-1 text-caption text-[var(--eh-text)]">
      <Icon name="clock" className="h-3 w-3 shrink-0 text-[var(--eh-text-faint)]" aria-hidden="true" />
      <span className="min-w-0 flex-1 truncate">{item.text}</span>
      <span className="shrink-0 text-micro text-[var(--eh-text-faint)] tabular-nums">{formatScheduledTimeLabel(item.deliverAt)}</span>
      <button
        type="button"
        data-testid="cancel-scheduled-btn"
        aria-label={`Cancel scheduled message ${item.id}`}
        onClick={() => onCancel(item.id)}
        className="inline-flex h-6 w-6 shrink-0 items-center justify-center rounded-[var(--eh-radius-sm)] text-[var(--eh-text-muted)] transition-colors hover:bg-[var(--eh-hover)] hover:text-[var(--eh-text)]"
      >
        <Icon name="x" className="h-3 w-3" aria-hidden="true" />
      </button>
    </div>
  ));

  if (compact) {
    return (
      <div data-testid="scheduled-messages-tray" className="mt-1 flex flex-col gap-1 border-t border-[var(--eh-border-subtle)] pt-1.5">
        {list}
      </div>
    );
  }

  return (
    <div className="shrink-0 px-5 pt-1.5 pb-1">
      <div
        data-testid="scheduled-messages-tray"
        className="mx-auto flex w-full max-w-column flex-col gap-1 rounded-[var(--eh-radius-card)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)]/65 px-3 py-2"
      >
        {list}
      </div>
    </div>
  );
}
