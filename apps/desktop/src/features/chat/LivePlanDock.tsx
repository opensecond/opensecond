import { useState } from "react";
import type { LivePlanItem } from "@/api/types.ts";
import { Badge, ProgressBar, cn, Icon } from "@/design-system/index.ts";

export interface LivePlanDockProps {
  items: readonly LivePlanItem[];
}

function stepStatusIcon(status: LivePlanItem["status"]) {
  switch (status) {
    case "done":
      return <Icon name="check" className="h-3.5 w-3.5 text-[var(--eh-success)]" aria-hidden="true" />;
    case "in_progress":
      return <span className="inline-block h-2.5 w-2.5 animate-pulse rounded-full bg-[var(--eh-text)]" aria-hidden="true" />;
    case "failed":
      return <Icon name="x" className="h-3.5 w-3.5 text-[var(--eh-danger)]" aria-hidden="true" />;
    case "skipped":
      return <Icon name="minus" className="h-3.5 w-3.5 text-[var(--eh-text-faint)]" aria-hidden="true" />;
    default:
      return <Icon name="circle" className="h-3 w-3 text-[var(--eh-text-faint)]" aria-hidden="true" />;
  }
}

/** Collapsible bottom-docked live checklist above the chat composer while a turn reports plan steps. */
export function LivePlanDock({ items }: LivePlanDockProps) {
  const [open, setOpen] = useState(false);

  if (items.length === 0) return null;

  const doneCount = items.filter((item) => item.status === "done").length;
  const totalCount = items.length;
  const activeItem = items.find((item) => item.status === "in_progress") ?? items.find((item) => item.status === "pending");
  const headline = open ? "Plan" : (activeItem?.activeLabel ?? activeItem?.title ?? "Plan");
  const ratio = totalCount > 0 ? Math.round((doneCount / totalCount) * 100) : 0;

  return (
    <div className="shrink-0 px-5 pt-1 pb-1">
      <div
        data-testid="live-plan-dock"
        className="mx-auto w-full max-w-column rounded-[var(--eh-radius-card)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)]/65 px-3.5 py-2"
      >
        <button
          type="button"
          onClick={() => setOpen((v) => !v)}
          aria-expanded={open}
          aria-label={`Turn plan: ${doneCount} of ${totalCount} done, ${open ? "collapse" : "expand"}`}
          className="flex w-full items-center gap-2 text-left"
        >
          <Icon name="list-checks" className="h-3.5 w-3.5 shrink-0 text-[var(--eh-text-muted)]" aria-hidden="true" />
          <span className="min-w-0 flex-1 truncate text-caption font-medium text-[var(--eh-text)]">{headline}</span>
          <div className="hidden w-20 sm:block">
            <ProgressBar value={ratio} size="sm" tone={doneCount === totalCount ? "success" : "accent"} />
          </div>
          <Badge tone={doneCount === totalCount ? "success" : "neutral"} variant="soft">
            {doneCount}/{totalCount}
          </Badge>
          {open ? (
            <Icon name="chevron-down" className="h-3.5 w-3.5 shrink-0 text-[var(--eh-text-faint)]" aria-hidden="true" />
          ) : (
            <Icon name="chevron-right" className="h-3.5 w-3.5 shrink-0 text-[var(--eh-text-faint)]" aria-hidden="true" />
          )}
        </button>

        {open && (
          <ul className="mt-2 flex flex-col gap-1 border-t border-[var(--eh-border-subtle)] pt-2">
            {items.map((item) => (
              <li
                key={item.id}
                className={cn(
                  "flex items-start gap-2 rounded-[var(--eh-radius-row)] px-2 py-1 text-caption",
                  item.status === "in_progress" && "bg-[var(--eh-selected-bg)]",
                )}
              >
                <span className="mt-0.5 flex h-4 w-4 shrink-0 items-center justify-center">{stepStatusIcon(item.status)}</span>
                <span
                  className={cn(
                    "flex-1",
                    item.status === "done" || item.status === "skipped"
                      ? "text-[var(--eh-text-faint)] line-through"
                      : "text-[var(--eh-text)]",
                  )}
                >
                  {item.title}
                  {item.status === "in_progress" && item.activeLabel && item.activeLabel !== item.title && (
                    <span className="ml-1.5 text-micro text-[var(--eh-text-muted)]">— {item.activeLabel}</span>
                  )}
                </span>
              </li>
            ))}
          </ul>
        )}
      </div>
    </div>
  );
}
