import { useState } from "react";
import { cn, Icon } from "@/design-system/index.ts";
import { eventLines, eventSummary, isIgnoredEventOnly, noticedLine } from "./eventRows.ts";

export interface EventBatchProps {
  text: string;
  noticer: string;
  ids?: readonly number[];
  isHighlighted?: boolean;
}

/** Quiet collapsible 1-line summary of consecutive non-conversation server event lines. */
export function EventBatch({ text, noticer, ids, isHighlighted = false }: EventBatchProps) {
  const [open, setOpen] = useState(false);
  if (isIgnoredEventOnly(text)) return null;
  const lines = eventLines(text);
  const canExpand = lines.length > 0;
  const summary = canExpand ? eventSummary(lines) : text.replace(/\s+/g, " ").trim();
  const label = noticedLine(noticer, summary);

  return (
    <div
      data-testid="chat-event-batch"
      data-event-ids={ids?.join(",")}
      data-message-id={ids?.[0]}
      className={cn(
        "my-1 flex flex-col items-center gap-2 rounded-[12px] px-4 transition-all duration-200",
        isHighlighted && "bg-[var(--eh-selected-bg)] py-1.5 ring-2 ring-[var(--eh-text)]",
      )}
    >
      <button
        type="button"
        onClick={() => setOpen((prev) => !prev)}
        disabled={!canExpand}
        aria-expanded={canExpand ? open : undefined}
        aria-label={`${noticer} noticed: ${summary}`}
        className={cn(
          "inline-flex max-w-[520px] items-center gap-1 rounded-[var(--eh-radius-sm)] px-1.5 py-0.5 text-caption leading-[1.4] text-[var(--eh-text-faint)] transition-colors duration-150",
          canExpand ? "cursor-pointer hover:text-[var(--eh-text-muted)]" : "cursor-default",
        )}
      >
        <span className="truncate">{label}</span>
        {canExpand &&
          (open ? (
            <Icon name="chevron-down" className="h-3 w-3 shrink-0 opacity-75" aria-hidden="true" />
          ) : (
            <Icon name="chevron-right" className="h-3 w-3 shrink-0 opacity-75" aria-hidden="true" />
          ))}
      </button>

      {open && canExpand && (
        <div
          data-testid="chat-event-batch-details"
          className="w-full max-w-[520px] rounded-[12px] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] px-3.5 py-2.5 text-left"
        >
          <ul className="flex flex-col gap-2">
            {lines.map((line, index) => (
              <li key={`${line.kind}-${index}`} className="flex items-start gap-2 text-caption leading-[1.45] text-[var(--eh-text-muted)]">
                {line.kind === "checkin" ? (
                  <Icon name="alarm" className="mt-0.5 h-3.5 w-3.5 shrink-0 text-[var(--eh-text-faint)]" aria-hidden="true" />
                ) : (
                  <span className="mt-1.5 h-1.5 w-1.5 shrink-0 rounded-full bg-[var(--eh-text-faint)]" aria-hidden="true" />
                )}
                <span className="line-clamp-2 min-w-0 flex-1 break-words">{line.text}</span>
              </li>
            ))}
          </ul>
        </div>
      )}
    </div>
  );
}
