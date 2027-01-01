import { useEffect, useState, type ReactNode } from "react";
import { cn } from "../utils/cn.ts";
import { AgentMentionChip, type MentionChipRole } from "./AgentMentionChip.tsx";

/** Formats elapsed waiting time in whole minutes; marks items waiting 15+ min as aged. */
export function formatWaitingMinutes(iso: string | null | undefined, nowMs = Date.now()): { label: string; aged: boolean } | null {
  if (!iso) return null;
  const t = Date.parse(iso);
  if (!Number.isFinite(t)) return null;
  const minutes = Math.floor(Math.max(0, nowMs - t) / 60_000);
  if (minutes < 1) return { label: "Waiting <1 min", aged: false };
  return { label: `Waiting ${minutes} min`, aged: minutes >= 15 };
}

export interface NeedsYouHeaderProps {
  agentName: string;
  role?: MentionChipRole;
  /** Blocker or room/project context displayed beside the mention chip. */
  context?: string | null;
  /** ISO timestamp when this ask started waiting on the user. */
  askedAt?: string | null;
  /** Optional extra label on the right (e.g. "Held until midnight"). */
  trailing?: ReactNode;
  className?: string;
}

/**
 * Unified attention card header: 28px Eclipse-Cut agent mention chip (presence="waiting"),
 * blocker/project context, and live 30s-ticking tabular-nums "Waiting N min" badge.
 */
export function NeedsYouHeader({ agentName, role = "lead", context, askedAt, trailing, className }: NeedsYouHeaderProps) {
  const [nowMs, setNowMs] = useState(() => Date.now());
  const hasValidAskedAt = Boolean(askedAt && Number.isFinite(Date.parse(askedAt)));

  useEffect(() => {
    if (!hasValidAskedAt) return undefined;
    const id = window.setInterval(() => setNowMs(Date.now()), 30_000);
    return () => window.clearInterval(id);
  }, [hasValidAskedAt]);

  const waiting = hasValidAskedAt ? formatWaitingMinutes(askedAt, nowMs) : null;

  return (
    <div
      className={cn("flex flex-wrap items-center gap-2 text-list text-[var(--eh-text-muted)]", className)}
      data-testid="needs-you-card-header"
    >
      <AgentMentionChip name={agentName} role={role} size="header" presence="waiting" data-testid="needs-you-agent-chip" />
      {context && (
        <span className="min-w-0 truncate text-list text-[var(--eh-text-muted)]" data-testid="needs-you-context">
          {context}
        </span>
      )}
      <div className="ml-auto flex shrink-0 items-center gap-2">
        {trailing && <span className="text-caption text-[var(--eh-text-faint)]">{trailing}</span>}
        {waiting && (
          <span
            data-testid="needs-you-waiting-badge"
            data-aged={waiting.aged ? "true" : undefined}
            className={cn(
              "inline-flex h-[22px] items-center rounded-full px-2 text-micro font-medium tabular-nums whitespace-nowrap",
              waiting.aged
                ? "bg-[var(--eh-sun-soft)] text-[var(--eh-sun-text)]"
                : "bg-[var(--eh-control-fill)] text-[var(--eh-text-muted)]",
            )}
          >
            {waiting.label}
          </span>
        )}
      </div>
    </div>
  );
}
