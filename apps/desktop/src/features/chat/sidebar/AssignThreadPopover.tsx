import { useState } from "react";
import { ApiError, apiErrorCode } from "@/api/client.ts";
import type { AgentRow, AssignThreadRequest, AssignThreadResponse } from "@/api/types.ts";
import { Button, CastTile, Icon, Input, cn, useToast } from "@/design-system/index.ts";
import { castRoleFor } from "@/features/shell/castRole.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";

export interface AssignThreadPopoverProps {
  threadRef: string | number;
  spaceId: number;
  assigneeKind: "human" | "agent" | null;
  assigneeAgentId: string | null;
  agents: readonly AgentRow[];
  onAssigned: (res: AssignThreadResponse) => void;
  onRefreshThread: () => Promise<void>;
  onClose: () => void;
}

/** Lazy popover for reassigning a bounded Thread's DRI (`human` or `agent`) with `409 stale_fence` recovery. */
export function AssignThreadPopover({
  threadRef,
  spaceId,
  assigneeKind,
  assigneeAgentId,
  agents,
  onAssigned,
  onRefreshThread,
  onClose,
}: AssignThreadPopoverProps) {
  const store = useWorkspaceStoreApi();
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const { pushToast } = useToast();
  const [handoffNote, setHandoffNote] = useState("");
  const [submitting, setSubmitting] = useState<string | null>(null);
  const [errorText, setErrorText] = useState<string | null>(null);
  const [staleAttempt, setStaleAttempt] = useState<AssignThreadRequest | null>(null);

  const enabled = agents.filter((a) => a.enabled);
  const members = enabled.filter((a) => (a.homeSpace ?? 1) === spaceId);
  const guests = enabled.filter((a) => (a.homeSpace ?? 1) !== spaceId);

  const submit = async (req: AssignThreadRequest, key: string) => {
    if (submitting) return;
    setSubmitting(key);
    setErrorText(null);
    setStaleAttempt(null);
    try {
      const client = connectionMode === "preview" ? null : store.getState().getClient();
      const res: AssignThreadResponse = client
        ? await client.assignThread(threadRef, req)
        : {
            threadId: typeof threadRef === "number" ? threadRef : 0,
            assigneeKind: req.assigneeKind,
            assigneeAgentId: req.assigneeAgentId ?? null,
            previousAgentId: assigneeAgentId,
            fenceToken: 1,
            withdrawnApprovals: 0,
          };
      onAssigned(res);
      pushToast({
        title: req.assigneeKind === "human" ? "Assigned to you" : "Thread reassigned",
        tone: "success",
      });
      onClose();
    } catch (err) {
      const code = apiErrorCode(err);
      const isStale =
        err instanceof ApiError && err.status === 409 && (code === "stale_fence" || err.message.toLowerCase().includes("stale"));
      if (isStale) {
        setStaleAttempt(req);
        return;
      }
      if (err instanceof ApiError && err.status === 409 && code === "delegation_cycle") {
        setErrorText("Can't assign here — that teammate is already in this thread's delegation chain.");
        return;
      }
      setErrorText(err instanceof Error ? err.message : "Could not reassign thread.");
    } finally {
      setSubmitting(null);
    }
  };

  const handleRefreshAndRetry = async () => {
    if (!staleAttempt || submitting) return;
    setSubmitting("retry");
    try {
      await onRefreshThread();
      setSubmitting(null);
      await submit(staleAttempt, staleAttempt.assigneeAgentId ?? "human");
    } catch (err) {
      setSubmitting(null);
      setErrorText(err instanceof Error ? err.message : "Could not refresh thread.");
    }
  };

  const renderAgentOption = (agent: AgentRow, isGuest: boolean) => {
    const selected = assigneeKind === "agent" && assigneeAgentId === agent.id;
    const role = castRoleFor(agent);
    const active = agent.workSummary?.active;
    const max = agent.maxConcurrentThreads;
    return (
      <button
        key={agent.id}
        type="button"
        data-testid={`assign-option-${agent.id}`}
        disabled={submitting !== null}
        onClick={() => {
          submit(
            {
              assigneeKind: "agent",
              assigneeAgentId: agent.id,
              guest: isGuest,
              ...(handoffNote.trim() ? { handoffNote: handoffNote.trim() } : {}),
            },
            agent.id,
          ).catch(() => undefined);
        }}
        className={cn(
          "flex w-full items-center gap-2.5 rounded-[var(--eh-radius-md)] px-2.5 py-2 text-left text-caption transition-colors hover:bg-[var(--eh-hover)] disabled:opacity-50",
          selected && "bg-[var(--eh-selected-bg)]",
        )}
      >
        <CastTile role={role} size={22} radius={6} />
        <span className="min-w-0 flex-1">
          <span className="block truncate text-list font-medium text-[var(--eh-text)]">{agent.name}</span>
          {isGuest && <span className="block text-micro text-[var(--eh-text-faint)]">Guest · this thread only</span>}
        </span>
        {active != null && max != null && (
          <span className="shrink-0 tabular-nums text-micro text-[var(--eh-text-faint)]">
            {active}/{max}
          </span>
        )}
        {selected && <Icon name="check" className="h-3.5 w-3.5 shrink-0 text-[var(--eh-text)]" aria-hidden="true" />}
      </button>
    );
  };

  return (
    <div
      role="dialog"
      aria-label="Assign thread"
      data-testid="assign-thread-popover"
      className="absolute right-0 top-full z-40 mt-1.5 w-[272px] rounded-[var(--eh-radius-lg)] border border-[var(--eh-border)] bg-[var(--eh-surface-popover)] p-2.5 shadow-[var(--eh-shadow-lg)]"
    >
      <div className="mb-1.5 flex items-center justify-between px-1">
        <span className="text-micro font-semibold uppercase tracking-wide text-[var(--eh-text-faint)]">Assignee</span>
        <button
          type="button"
          aria-label="Close assignee picker"
          onClick={onClose}
          className="rounded p-0.5 text-[var(--eh-text-faint)] hover:bg-[var(--eh-hover)] hover:text-[var(--eh-text)]"
        >
          <Icon name="x" className="h-3.5 w-3.5" aria-hidden="true" />
        </button>
      </div>

      {staleAttempt && (
        <div
          data-testid="assign-stale-fence-banner"
          className="mb-2 flex flex-col gap-2 rounded-[var(--eh-radius-md)] border border-[var(--eh-border)] bg-[var(--eh-surface-raised)] p-2.5 text-caption"
        >
          <span className="text-[var(--eh-warn-text)]">
            This thread changed elsewhere. Refresh to sync the latest assignee, then retry.
          </span>
          <div className="flex items-center gap-1.5">
            <Button
              size="sm"
              variant="primary"
              data-testid="assign-stale-fence-retry"
              loading={submitting === "retry"}
              onClick={() => {
                handleRefreshAndRetry().catch(() => undefined);
              }}
            >
              Refresh &amp; retry
            </Button>
            <Button
              size="sm"
              variant="ghost"
              onClick={() => {
                onRefreshThread()
                  .then(() => setStaleAttempt(null))
                  .catch(() => undefined);
              }}
            >
              Refresh only
            </Button>
          </div>
        </div>
      )}

      {errorText && (
        <p data-testid="assign-error-text" className="mb-2 px-1 text-caption text-[var(--eh-danger)]">
          {errorText}
        </p>
      )}

      <div className="flex max-h-[240px] flex-col gap-0.5 overflow-y-auto">
        <button
          type="button"
          data-testid="assign-option-human"
          disabled={submitting !== null}
          onClick={() => {
            submit(
              {
                assigneeKind: "human",
                assigneeAgentId: null,
                ...(handoffNote.trim() ? { handoffNote: handoffNote.trim() } : {}),
              },
              "human",
            ).catch(() => undefined);
          }}
          className={cn(
            "flex w-full items-center gap-2.5 rounded-[var(--eh-radius-md)] px-2.5 py-2 text-left text-caption transition-colors hover:bg-[var(--eh-hover)] disabled:opacity-50",
            assigneeKind === "human" && "bg-[var(--eh-selected-bg)]",
          )}
        >
          <span className="grid h-[22px] w-[22px] shrink-0 place-items-center rounded-[6px] bg-[var(--eh-surface-raised)] text-[var(--eh-text)]">
            <Icon name="user" className="h-3.5 w-3.5" aria-hidden="true" />
          </span>
          <span className="min-w-0 flex-1 truncate text-list font-medium text-[var(--eh-text)]">You</span>
          {assigneeKind === "human" && <Icon name="check" className="h-3.5 w-3.5 shrink-0 text-[var(--eh-text)]" aria-hidden="true" />}
        </button>

        {members.map((a) => renderAgentOption(a, false))}

        {guests.length > 0 && (
          <>
            <div className="mt-1.5 px-2.5 py-1 text-micro font-medium text-[var(--eh-text-faint)]">Other Spaces (guest)</div>
            {guests.map((a) => renderAgentOption(a, true))}
          </>
        )}
      </div>

      <div className="mt-2 border-t border-[var(--eh-border-subtle)] pt-2">
        <Input
          inputSize="sm"
          data-testid="assign-handoff-note"
          value={handoffNote}
          onChange={(e) => setHandoffNote(e.target.value)}
          placeholder="Optional handoff note…"
          aria-label="Handoff note"
        />
      </div>
    </div>
  );
}
