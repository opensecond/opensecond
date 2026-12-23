import { useEffect, useState } from "react";
import { isDelegationTerminal, type DelegationGroupBlockChild, type DelegationState, type ThreadDetail } from "@/api/types.ts";
import { Badge, Button, CastTile, Drawer, Icon, useToast } from "@/design-system/index.ts";
import { castRoleFor } from "@/features/shell/castRole.ts";
import { openThreadInPane } from "@/features/chat/sidebar/openThread.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";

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

const STATE_TONE: Record<DelegationState, "neutral" | "info" | "warn" | "success" | "danger"> = {
  queued: "neutral",
  running: "info",
  waiting_approval: "warn",
  waiting_children: "neutral",
  blocked: "warn",
  completed: "success",
  failed: "danger",
  canceled: "neutral",
};

const fmtUsd = (cents: number): string => `$${(cents / 100).toFixed(2)}`;

export interface DelegationChildSlideOverProps {
  child: DelegationGroupBlockChild | null;
  roomId: number;
  onClose: () => void;
  onCanceled?: (threadId: number) => void;
}

/** Lazy slide-over drawer inspecting one delegated child Thread without leaving the parent Thread. */
export function DelegationChildSlideOver({ child, roomId, onClose, onCanceled }: DelegationChildSlideOverProps) {
  const store = useWorkspaceStoreApi();
  const agents = useWorkspace((s) => s.state?.agents);
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const { pushToast } = useToast();
  const [detail, setDetail] = useState<ThreadDetail | null>(null);
  const [loading, setLoading] = useState(false);
  const [canceling, setCanceling] = useState(false);

  useEffect(() => {
    if (!child) {
      setDetail(null);
      return undefined;
    }
    const client = connectionMode === "preview" ? null : store.getState().getClient();
    if (!client) return undefined;
    let active = true;
    setLoading(true);
    client
      .getThread(child.threadId)
      .then((res) => {
        if (active) setDetail(res);
      })
      .catch(() => undefined)
      .finally(() => {
        if (active) setLoading(false);
      });
    return () => {
      active = false;
    };
  }, [child, connectionMode, store]);

  if (!child) return null;

  const agent = child.assigneeAgentId ? agents?.find((a) => a.id === child.assigneeAgentId) : undefined;
  const agentName = agent?.name ?? child.assigneeAgentId ?? "Unassigned";
  const role = castRoleFor(agent ?? { id: child.assigneeAgentId ?? "main", name: agentName });
  const state = detail?.delegationState ?? child.state;
  const terminal = isDelegationTerminal(state);
  const hasCap = child.budgetAllocatedCents != null && child.budgetAllocatedCents > 0;
  const recent = (detail?.messages ?? []).slice(-4);

  const handleOpenFull = () => {
    onClose();
    openThreadInPane(store, { kind: "threadRoom", threadRoomId: child.threadId, hostRoomId: roomId });
  };

  const handleCancel = async () => {
    if (canceling || terminal) return;
    setCanceling(true);
    try {
      const client = connectionMode === "preview" ? null : store.getState().getClient();
      if (client) {
        await client.cancelThreadDelegation(child.threadId, { mode: "single" });
      }
      onCanceled?.(child.threadId);
      pushToast({ title: "Canceled child thread", description: child.title, tone: "info" });
      onClose();
    } catch (err) {
      pushToast({
        title: "Could not cancel thread",
        description: err instanceof Error ? err.message : undefined,
        tone: "danger",
      });
    } finally {
      setCanceling(false);
    }
  };

  return (
    <Drawer
      open
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
      title={child.title}
      subtitle={
        <span className="inline-flex items-center gap-2">
          <span>{agentName}</span>
          <Badge tone={STATE_TONE[state]}>{STATE_LABEL[state]}</Badge>
        </span>
      }
      widthPx={400}
      footer={
        <div className="flex items-center justify-between gap-2">
          {!terminal ? (
            <Button
              size="sm"
              variant="ghost"
              data-testid={`delegation-child-cancel-${child.threadId}`}
              loading={canceling}
              onClick={() => {
                handleCancel().catch(() => undefined);
              }}
            >
              Cancel thread
            </Button>
          ) : (
            <span />
          )}
          <Button size="sm" variant="primary" data-testid={`delegation-child-open-${child.threadId}`} onClick={handleOpenFull}>
            Open full thread
          </Button>
        </div>
      }
    >
      <div data-testid="delegation-child-slideover" className="flex flex-col gap-4 px-5 py-4 text-caption text-[var(--eh-text)]">
        <div className="flex items-center gap-3 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)]/50 p-3">
          <CastTile role={role} size={32} radius={9} />
          <div className="min-w-0 flex-1">
            <div className="truncate text-list font-semibold">{agentName}</div>
            <div className="text-caption text-[var(--eh-text-muted)]">{detail?.statusSummary || STATE_LABEL[state]}</div>
          </div>
          {hasCap && (
            <span className="shrink-0 tabular-nums text-[var(--eh-text-muted)]">
              {fmtUsd(child.budgetSpentCents ?? 0)} / {fmtUsd(child.budgetAllocatedCents!)}
            </span>
          )}
        </div>

        {loading && <div className="text-[var(--eh-text-faint)]">Loading latest activity…</div>}

        {recent.length > 0 ? (
          <div className="flex flex-col gap-2">
            <div className="text-micro font-semibold text-[var(--eh-text-faint)] uppercase tracking-wide">Recent updates</div>
            {recent.map((m) => (
              <div key={m.id} className="rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-bg)] px-3 py-2">
                <div className="mb-0.5 flex items-center justify-between text-micro text-[var(--eh-text-faint)]">
                  <span>{m.mine ? "You" : agentName}</span>
                  <span className="tabular-nums">{m.time}</span>
                </div>
                <p className="line-clamp-4 whitespace-pre-wrap text-caption leading-relaxed text-[var(--eh-text)]">{m.text}</p>
              </div>
            ))}
          </div>
        ) : !loading ? (
          <div className="flex items-center gap-2 text-[var(--eh-text-faint)]">
            <Icon name="message" className="h-3.5 w-3.5" aria-hidden="true" />
            <span>No messages yet.</span>
          </div>
        ) : null}
      </div>
    </Drawer>
  );
}
