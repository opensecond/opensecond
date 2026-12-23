import { Suspense, lazy, useState } from "react";
import { isDelegationTerminal, type DelegationGroupBlock, type DelegationGroupBlockChild, type DelegationState } from "@/api/types.ts";
import { CastTile, Icon, cn, useToast } from "@/design-system/index.ts";
import { castRoleFor } from "@/features/shell/castRole.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";

const LazyDelegationChildSlideOver = lazy(() =>
  import("./DelegationChildSlideOver.tsx").then((m) => ({ default: m.DelegationChildSlideOver })),
);

const STATE_LABEL: Record<DelegationState, string> = {
  queued: "Queued",
  running: "Running",
  waiting_approval: "Needs approval",
  waiting_children: "Waiting",
  blocked: "Blocked",
  completed: "Done",
  failed: "Failed",
  canceled: "Canceled",
};

const DOT_CLS: Record<DelegationState, string> = {
  queued: "bg-[var(--eh-text-faint)]",
  running: "bg-[var(--eh-success)] eh-working-dot motion-reduce:animate-none",
  waiting_approval: "bg-[var(--eh-warn)]",
  waiting_children: "bg-[var(--eh-text-muted)]",
  blocked: "bg-[var(--eh-warn)]",
  completed: "bg-[var(--eh-success)]",
  failed: "bg-[var(--eh-danger)]",
  canceled: "bg-[var(--eh-text-faint)]",
};

const PILL_CLS: Record<DelegationState, string> = {
  queued: "text-[var(--eh-text-muted)] bg-[var(--eh-surface-raised)]",
  running: "text-[var(--eh-text)] bg-[var(--eh-surface-raised)]",
  waiting_approval: "text-[var(--eh-warn-text)] bg-[var(--eh-surface-raised)]",
  waiting_children: "text-[var(--eh-text-muted)] bg-[var(--eh-surface-raised)]",
  blocked: "text-[var(--eh-warn-text)] bg-[var(--eh-surface-raised)]",
  completed: "text-[var(--eh-success-text,var(--eh-text))] bg-[var(--eh-surface-raised)]",
  failed: "text-[var(--eh-danger)] bg-[var(--eh-surface-raised)]",
  canceled: "text-[var(--eh-text-faint)] bg-[var(--eh-surface-raised)]",
};

const fmtUsd = (cents: number): string => `$${(cents / 100).toFixed(2)}`;

export interface DelegationGroupCardProps {
  block: DelegationGroupBlock;
  roomId: number;
  onGroupUpdated?: () => void;
}

/** Calm inline rollup card for parallel delegated child Threads, loaded lazily via `MessageBlocks`. */
export function DelegationGroupCard({ block, roomId, onGroupUpdated }: DelegationGroupCardProps) {
  const store = useWorkspaceStoreApi();
  const agents = useWorkspace((s) => s.state?.agents);
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const { pushToast } = useToast();
  const [selectedChild, setSelectedChild] = useState<DelegationGroupBlockChild | null>(null);
  const [canceledIds, setCanceledIds] = useState<ReadonlySet<number>>(() => new Set());
  const [canceling, setCanceling] = useState(false);

  const children = block.children.map((c) => (canceledIds.has(c.threadId) ? { ...c, state: "canceled" as const } : c));
  const total = Math.max(block.total, children.length, 1);
  const completed = children.filter((c) => c.state === "completed").length;
  const running = children.filter((c) => c.state === "running").length;
  const failed = children.filter((c) => c.state === "failed").length;
  const canceled = children.filter((c) => c.state === "canceled").length;
  const hasActive = children.some((c) => !isDelegationTerminal(c.state));

  const cappedChildren = children.filter((c) => c.budgetAllocatedCents != null && c.budgetAllocatedCents > 0);
  const totalCap = cappedChildren.reduce((sum, c) => sum + (c.budgetAllocatedCents ?? 0), 0);
  const totalSpent = cappedChildren.reduce((sum, c) => sum + (c.budgetSpentCents ?? 0), 0);

  const summaryParts: string[] = [];
  if (running > 0) summaryParts.push(`${running} running`);
  summaryParts.push(`${completed}/${block.total || children.length} done`);
  if (failed > 0) summaryParts.push(`${failed} failed`);
  if (canceled > 0) summaryParts.push(`${canceled} canceled`);

  const handleCancelGroup = async () => {
    if (canceling || !hasActive) return;
    setCanceling(true);
    try {
      const client = connectionMode === "preview" ? null : store.getState().getClient();
      const canceledList = client
        ? (await client.cancelThreadDelegation(block.parentThreadId, { mode: "cascade" })).canceledThreadIds
        : children.filter((c) => !isDelegationTerminal(c.state)).map((c) => c.threadId);
      setCanceledIds((prev) => new Set([...prev, ...canceledList]));
      onGroupUpdated?.();
      pushToast({ title: "Canceled delegated work", tone: "info" });
    } catch (err) {
      pushToast({
        title: "Could not cancel delegation",
        description: err instanceof Error ? err.message : undefined,
        tone: "danger",
      });
    } finally {
      setCanceling(false);
    }
  };

  const progressPct = Math.round(((completed + failed + canceled) / total) * 100);

  return (
    <>
      <div
        data-testid="message-block-delegation-group"
        className="overflow-hidden rounded-[var(--eh-radius-lg)] border border-[var(--eh-border)] bg-[var(--eh-card-bg)]"
      >
        <div className="flex flex-wrap items-center gap-2.5 border-b border-[var(--eh-border-subtle)] px-4 py-3 text-caption">
          <b className="text-list font-semibold text-[var(--eh-text)]">{block.summaryTitle || "Delegated work"}</b>
          <span data-testid="delegation-group-summary" className="tabular-nums text-[var(--eh-text-faint)]">
            {summaryParts.join(" · ")}
          </span>
          {totalCap > 0 && (
            <span data-testid="delegation-group-budget" className="tabular-nums text-[var(--eh-text-faint)]">
              · {fmtUsd(totalSpent)} / {fmtUsd(totalCap)}
            </span>
          )}
          <span className="ml-auto flex items-center gap-2.5">
            <span aria-hidden="true" className="block h-1 w-16 overflow-hidden rounded-full bg-[var(--eh-surface-raised)]">
              <span className="block h-full bg-[var(--eh-text)] transition-[width] duration-200" style={{ width: `${progressPct}%` }} />
            </span>
            {hasActive && (
              <button
                type="button"
                data-testid="delegation-group-cancel"
                disabled={canceling}
                onClick={() => {
                  handleCancelGroup().catch(() => undefined);
                }}
                className="text-caption font-medium text-[var(--eh-text-muted)] transition-colors hover:text-[var(--eh-text)] disabled:opacity-50"
              >
                {canceling ? "Canceling…" : "Cancel"}
              </button>
            )}
          </span>
        </div>

        <ul className="flex flex-col divide-y divide-[var(--eh-border-subtle)]">
          {children.map((child) => {
            const agent = child.assigneeAgentId ? agents?.find((a) => a.id === child.assigneeAgentId) : undefined;
            const agentName = agent?.name ?? child.assigneeAgentId ?? "Unassigned";
            const role = castRoleFor(agent ?? { id: child.assigneeAgentId ?? "main", name: agentName });
            const hasCap = child.budgetAllocatedCents != null && child.budgetAllocatedCents > 0;
            return (
              <li key={child.threadId}>
                <button
                  type="button"
                  data-testid={`delegation-child-${child.threadId}`}
                  onClick={() => setSelectedChild(child)}
                  className="flex w-full items-center gap-3 px-4 py-2.5 text-left transition-colors hover:bg-[var(--eh-hover)]"
                >
                  <CastTile role={role} size={24} radius={7} />
                  <span className="min-w-0 flex-1">
                    <span className="block truncate text-list font-medium text-[var(--eh-text)]">{child.title}</span>
                    <span className="block truncate text-caption text-[var(--eh-text-faint)]">
                      {agentName}
                      {hasCap ? ` · ${fmtUsd(child.budgetSpentCents ?? 0)} / ${fmtUsd(child.budgetAllocatedCents!)}` : ""}
                    </span>
                  </span>
                  <span
                    data-testid={`delegation-child-state-${child.threadId}`}
                    className={cn(
                      "inline-flex shrink-0 items-center gap-1.5 rounded-full px-2.5 py-0.5 text-micro font-medium",
                      PILL_CLS[child.state],
                    )}
                  >
                    <span aria-hidden="true" className={cn("h-1.5 w-1.5 rounded-full", DOT_CLS[child.state])} />
                    <span>{STATE_LABEL[child.state]}</span>
                  </span>
                  <Icon name="chevron-right" className="h-3.5 w-3.5 shrink-0 text-[var(--eh-text-faint)]" aria-hidden="true" />
                </button>
              </li>
            );
          })}
        </ul>
      </div>

      {selectedChild && (
        <Suspense fallback={null}>
          <LazyDelegationChildSlideOver
            child={selectedChild}
            roomId={roomId}
            onClose={() => setSelectedChild(null)}
            onCanceled={(tid) => {
              setCanceledIds((prev) => new Set([...prev, tid]));
              onGroupUpdated?.();
            }}
          />
        </Suspense>
      )}
    </>
  );
}
