import { CircularProgressRing, Icon, cn } from "@/design-system/index.ts";
import { useFocusAvailable, useWorkStripItems } from "./workStripItems.ts";
import { setFocusOpen, setFocusPeek, useRoomStrip, useWorkStripState } from "./workStripStore.ts";

/**
 * The room header's calm Focus chip: shows or hides the Focus rail beside the chat. While a task is docked beside the
 * chat, Focus tucks into it (its active frame's ring and steps) and a click peeks the rail over the chat.
 */
export function FocusToggle({ roomId }: { roomId: number }) {
  const focusOn = useFocusAvailable();
  const focusOpen = useWorkStripState((s) => s.focusOpen);
  const focusPeek = useWorkStripState((s) => s.focusPeek);
  const { split } = useRoomStrip(roomId);
  const { items } = useWorkStripItems(roomId);
  if (!focusOn) return null;

  const tucked = split != null;
  const open = tucked ? focusPeek : focusOpen;
  const lead = tucked ? items.find((i) => i.focusActive) : undefined;
  return (
    <button
      type="button"
      data-testid="chat-inspector-toggle"
      data-tucked={tucked || undefined}
      aria-expanded={open}
      aria-label={open ? "Hide Focus rail" : "Show Focus rail"}
      title={tucked ? "Focus is tucked while a task is docked · click to peek" : undefined}
      onClick={() => (tucked ? setFocusPeek(!focusPeek) : setFocusOpen(!focusOpen))}
      className={cn(
        "inline-flex h-7 items-center gap-1.5 rounded-full border px-2.5 text-caption font-medium transition-colors",
        open
          ? "border-[var(--eh-accent)]/40 bg-[var(--eh-accent-soft)] text-[var(--eh-accent-text)]"
          : "border-[var(--eh-border-subtle)] bg-[var(--eh-surface)]/90 text-[var(--eh-text-muted)] hover:border-[var(--eh-border)] hover:bg-[var(--eh-hover)] hover:text-[var(--eh-text)]",
      )}
    >
      <Icon name="layers" className="h-3.5 w-3.5 shrink-0" />
      <span>Focus</span>
      {lead?.total ? (
        <>
          <CircularProgressRing done={lead.done ?? 0} total={lead.total} state={lead.ring === "idle" ? "running" : lead.ring} size={13} />
          <span className="text-micro tabular-nums">
            {lead.done ?? 0}/{lead.total}
          </span>
        </>
      ) : null}
    </button>
  );
}
