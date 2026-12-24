import type { GroupEventBlock } from "@/api/types.ts";
import { Icon, cn, type IconName } from "@/design-system/index.ts";

function eventIcon(kind: GroupEventBlock["kind"]): IconName {
  switch (kind) {
    case "member_added":
      return "user-plus";
    case "member_removed":
      return "minus-circle";
    case "lead_changed":
      return "star";
    case "history_sharing_changed":
      return "history";
    case "brief_updated":
      return "edit";
    case "mode_changed":
    default:
      return "sliders";
  }
}

export interface GroupEventPillProps {
  block: GroupEventBlock;
  fallbackText?: string;
  id?: number;
  isHighlighted?: boolean;
}

/** Centered in-chat system event pill for `GroupEvent` blocks (no bubble chrome, no "noticed ·" prefix). */
export function GroupEventPill({ block, fallbackText, id, isHighlighted = false }: GroupEventPillProps) {
  const label = block.text.trim() || fallbackText?.trim() || "";
  if (!label) return null;
  return (
    <div data-testid="group-event-pill" data-event-kind={block.kind} data-message-id={id} className="my-1.5 flex justify-center px-4">
      <span
        className={cn(
          "inline-flex max-w-[540px] items-center gap-1.5 rounded-full border border-[var(--eh-event-pill-border)] bg-[var(--eh-event-pill-bg)] px-3 py-1 text-caption font-medium text-[var(--eh-event-pill-ink)]",
          isHighlighted && "ring-2 ring-[var(--eh-text)]",
        )}
      >
        <Icon name={eventIcon(block.kind)} className="h-3.5 w-3.5 shrink-0 opacity-80" aria-hidden="true" />
        <span className="truncate">{label}</span>
      </span>
    </div>
  );
}
