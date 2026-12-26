// License: PolyForm-Noncommercial-1.0.0

import type { Pr5BoardCardView } from "@opensecond/client-sync/workItemPresentation";
import { CastTile, cn } from "@/design-system/index.ts";
import { castRoleFor } from "@/features/shell/castRole.ts";
import { WorkItemGlyph } from "./WorkItemGlyph.tsx";

export interface IssueBoardCardProps {
  card: Pr5BoardCardView;
  selected: boolean;
  onSelect: (threadId: number) => void;
}

/**
 * Single PR 5 board card matching Doop `C37X2i8KBN`.
 * Intentionally non-draggable: evidence and explicit actions move cards between stages.
 */
export function IssueBoardCard({ card, selected, onSelect }: IssueBoardCardProps) {
  const leadRole = card.lead ? castRoleFor({ id: card.lead.agentId ?? "main", name: card.lead.displayName }) : null;

  return (
    <button
      type="button"
      data-testid={`issue-board-card-${card.threadId}`}
      data-stage={card.stage}
      data-key={card.key}
      onClick={() => onSelect(card.threadId)}
      className={cn("iss-card", card.isAmberCard && "iss-card-amber", selected && "iss-card-selected")}
    >
      <div className="mb-1.5 text-body-lg leading-5 font-semibold tracking-[-0.015em] text-[var(--eh-text)]">{card.title}</div>

      <div
        className={cn(
          "flex items-start gap-1.5 text-body leading-[19px]",
          card.isNeedsYou
            ? "font-semibold text-[var(--iss-sun)]"
            : card.isFailed
              ? "font-semibold text-[var(--iss-bad)]"
              : "text-[var(--eh-text-muted)]",
        )}
      >
        {!card.isNeedsYou && <WorkItemGlyph state={card.glyph} size={16} className="mt-[1.5px]" />}
        <span className={cn("min-w-0 flex-1", card.wrapStatusLine ? "line-clamp-2 whitespace-normal" : "truncate")}>{card.statusText}</span>
      </div>

      <div className="mt-3 flex items-center justify-between gap-2">
        {card.lead && leadRole ? (
          <div className="flex min-w-0 items-center gap-[7px] text-list font-semibold text-[var(--eh-text)]">
            <CastTile role={leadRole} size={28} radius={999} />
            <span className="truncate">{card.lead.displayName}</span>
            {card.visibleHelpers.length > 0 && (
              <span className="flex shrink-0 items-center">
                {card.visibleHelpers.map((helper, idx) => (
                  <span key={helper.id} className={cn("block overflow-hidden rounded-full", idx > 0 && "-ml-[5px]")}>
                    <CastTile role={castRoleFor({ id: helper.agentId ?? "main", name: helper.displayName })} size={20} radius={999} />
                  </span>
                ))}
              </span>
            )}
            {card.extraHelperCount > 0 && (
              <span className="text-caption font-medium text-[var(--iss-faint)] tabular-nums">+{card.extraHelperCount}</span>
            )}
          </div>
        ) : (
          <div className="flex h-7 items-center gap-[7px] text-list font-semibold text-[var(--eh-text-muted)]">
            <WorkItemGlyph state="q" size={20} />
            <span>No lead yet</span>
          </div>
        )}

        <span
          data-testid={`issue-card-corner-${card.threadId}`}
          data-corner-kind={card.isRegressionCorner ? "regression" : card.isBuildCorner ? "build" : "key"}
          className={cn(
            "shrink-0 text-caption font-medium whitespace-nowrap",
            card.isRegressionCorner || card.isBuildCorner ? "text-[var(--eh-text-muted)]" : "text-[var(--iss-faint)]",
          )}
        >
          {card.cornerLabel}
        </span>
      </div>
    </button>
  );
}
