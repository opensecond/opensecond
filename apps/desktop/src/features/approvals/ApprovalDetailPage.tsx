import { useEffect, useState } from "react";
import type { Approval, ApprovalDecision } from "@/api/types.ts";
import { Badge, Button, EmptyState, useToast, Icon } from "@/design-system/index.ts";
import { PREVIEW_APPROVALS, usePhase3Client } from "@/features/phase3Data.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { openThreadInPane } from "@/features/chat/sidebar/openThread.ts";
import { ApprovalDetailPanel } from "./ApprovalDetailPanel.tsx";

const EMPTY_APPROVALS: readonly Approval[] = [];

export interface ApprovalDetailPageProps {
  approvalId: number;
}

/** Standalone detail route for deep-linking straight to an individual approval (`/approval/:id`). */
export function ApprovalDetailPage({ approvalId }: ApprovalDetailPageProps) {
  const store = useWorkspaceStoreApi();
  const client = usePhase3Client();
  const { pushToast } = useToast();

  const connectionMode = useWorkspace((s) => s.connectionMode);
  const storeApprovals = useWorkspace((s) => s.state?.approvals ?? EMPTY_APPROVALS);
  const connectionsCache = useWorkspace((s) => s.connectionsCache);
  const spaces = useWorkspace((s) => s.spaces);
  const isPreview = connectionMode === "preview";

  const cached =
    storeApprovals.find((a) => a.id === approvalId) ?? (isPreview ? PREVIEW_APPROVALS.find((a) => a.id === approvalId) : undefined) ?? null;

  const [approval, setApproval] = useState<Approval | null>(cached);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [submitting, setSubmitting] = useState(false);
  const [notice, setNotice] = useState<{ text: string; failed: boolean } | null>(null);
  const [reloadTick, setReloadTick] = useState(0);

  useEffect(() => {
    setApproval(cached);
    setError(null);
    setNotice(null);
    if (!client) return undefined;

    const ctrl = new AbortController();
    setLoading(true);
    client
      .getApproval(approvalId, ctrl.signal)
      .then((item) => {
        if (!ctrl.signal.aborted) {
          setApproval(item);
          setLoading(false);
        }
      })
      .catch((err: unknown) => {
        if (!ctrl.signal.aborted) {
          setError(err instanceof Error ? err.message : "Could not load approval");
          setLoading(false);
        }
      });
    return () => ctrl.abort();
  }, [approvalId, cached, client, reloadTick]);

  useEffect(() => {
    if (!client || isPreview || connectionsCache.length > 0) return;
    store
      .getState()
      .refreshConnections()
      .catch(() => undefined);
  }, [client, connectionsCache.length, isPreview, store]);

  const handleDecide = async (decision: ApprovalDecision, reason?: string) => {
    if (!approval) return;
    const prev = approval;
    setSubmitting(true);
    setApproval({
      ...approval,
      state: decision === "approve" ? "approved" : "rejected",
      decidedAt: new Date().toISOString(),
      decidedBy: approval.approverName ?? "Workspace Owner",
      decidedVia: "app",
      stateReason: reason ?? null,
    });
    try {
      if (client) {
        const next = await client.decideApproval(approval.id, decision, approval.payloadHash, reason);
        setApproval(next);
        await store.getState().refreshRoomState();
      }
      setNotice({ text: decision === "approve" ? "Payload approved." : "Request rejected.", failed: false });
      pushToast({
        tone: decision === "approve" ? "success" : "info",
        title: decision === "approve" ? "Approval granted" : "Approval rejected",
        description: approval.summary,
      });
    } catch (err: unknown) {
      setApproval(prev);
      const msg = err instanceof Error ? err.message : "Decision failed";
      setNotice({ text: msg, failed: true });
      pushToast({ tone: "danger", title: "Approval failed", description: msg });
    } finally {
      setSubmitting(false);
    }
  };

  const handleWithdraw = async (reason?: string) => {
    if (!approval) return;
    const prev = approval;
    setSubmitting(true);
    setApproval({ ...approval, state: "withdrawn", stateReason: reason ?? null });
    try {
      if (client) {
        const next = await client.withdrawApproval(approval.id, reason);
        setApproval(next);
        await store.getState().refreshRoomState();
      }
      pushToast({ tone: "info", title: "Withdrawn approval", description: approval.summary });
    } catch (err: unknown) {
      setApproval(prev);
      pushToast({
        tone: "danger",
        title: "Could not withdraw approval",
        description: err instanceof Error ? err.message : "Error",
      });
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <div data-testid={`approval-detail-route-${approvalId}`} className="flex min-h-0 flex-1 flex-col overflow-hidden bg-[var(--eh-bg)]">
      <div className="flex items-center justify-between gap-3 border-b border-[var(--eh-border-subtle)] px-6 py-3">
        <div className="flex items-center gap-2.5">
          <Button
            size="sm"
            variant="ghost"
            iconLeft={<Icon name="arrow-left" className="h-3.5 w-3.5" aria-hidden="true" />}
            onClick={() => store.getState().navigate({ kind: "approvals" })}
          >
            Approvals
          </Button>
          <Badge tone="neutral" className="font-mono">
            #{approvalId}
          </Badge>
        </div>
      </div>

      <div className="min-h-0 flex-1 overflow-y-auto px-6 py-5">
        <div className="mx-auto max-w-column">
          {approval ? (
            <ApprovalDetailPanel
              approval={approval}
              connections={connectionsCache}
              spaces={spaces}
              notice={notice}
              submitting={submitting}
              onDecide={handleDecide}
              onWithdraw={handleWithdraw}
              onOpenTask={(taskId) => openThreadInPane(store, { kind: "task", taskId })}
              onOpenConnection={() => store.getState().navigate({ kind: "connections" })}
            />
          ) : (
            <EmptyState
              title={loading ? "Loading approval…" : error ? "Could not read approval" : `Approval #${approvalId} not found`}
              description={error ?? "The server has no approval request matching this identifier."}
              action={
                error ? (
                  <Button
                    size="sm"
                    variant="secondary"
                    iconLeft={<Icon name="refresh" className="h-3.5 w-3.5" />}
                    onClick={() => setReloadTick((t) => t + 1)}
                  >
                    Retry
                  </Button>
                ) : (
                  <Button size="sm" variant="secondary" onClick={() => store.getState().navigate({ kind: "approvals" })}>
                    Open inbox
                  </Button>
                )
              }
            />
          )}
        </div>
      </div>
    </div>
  );
}
