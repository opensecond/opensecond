import { useEffect, useMemo, useState } from "react";
import type { Approval, ApprovalDecision } from "@/api/types.ts";
import { Badge, Chip, EmptyState, Input, Section, SplitPane, Tab, TabList, Tabs, cn, useToast, Icon } from "@/design-system/index.ts";
import { PREVIEW_APPROVALS, formatCurrency, formatRelativeTime, usePhase3Client } from "@/features/phase3Data.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { openThreadInPane } from "@/features/chat/sidebar/openThread.ts";
import { ApprovalDetailPanel, actionKindTone, approvalStateTone } from "./ApprovalDetailPanel.tsx";
import { isFixedCoreAction, matchConnectionForApproval } from "./capabilityGate.ts";

const EMPTY_APPROVALS: readonly Approval[] = [];

type StateTab = "pending" | "approved" | "rejected" | "all";
type GateFilter = "all" | "fixed_core" | "external";

/** Approvals inbox grouped by requesting agent with split-pane verbatim payload inspection and optimistic decisions; `agentId` keeps it to one agent's. */
export function ApprovalsPage({ agentId }: { agentId?: string }) {
  const store = useWorkspaceStoreApi();
  const client = usePhase3Client();
  const { pushToast } = useToast();

  const connectionMode = useWorkspace((s) => s.connectionMode);
  const storeApprovals = useWorkspace((s) => s.state?.approvals ?? EMPTY_APPROVALS);
  const connectionsCache = useWorkspace((s) => s.connectionsCache);
  const spaces = useWorkspace((s) => s.spaces);

  const isPreview = connectionMode === "preview";

  const [fetchedApprovals, setFetchedApprovals] = useState<Approval[] | null>(null);
  const [localOverrides, setLocalOverrides] = useState<Record<number, Approval>>({});
  const [tab, setTab] = useState<StateTab>("pending");
  const [agentFilter, setAgentFilter] = useState<string>("all");
  const [gateFilter, setGateFilter] = useState<GateFilter>("all");
  const [search, setSearch] = useState("");
  const [selectedId, setSelectedId] = useState<number | null>(null);
  const [listWidthPx, setListWidthPx] = useState(370);
  const [submittingId, setSubmittingId] = useState<number | null>(null);
  const [noticesById, setNoticesById] = useState<Record<number, { text: string; failed: boolean }>>({});

  useEffect(() => {
    if (!client) return undefined;
    const ctrl = new AbortController();
    client
      .listApprovals({}, ctrl.signal)
      .then((list) => {
        if (!ctrl.signal.aborted) setFetchedApprovals(list);
      })
      .catch(() => undefined);
    if (!isPreview && connectionsCache.length === 0) {
      store
        .getState()
        .refreshConnections()
        .catch(() => undefined);
    }
    return () => ctrl.abort();
  }, [client, connectionsCache.length, isPreview, store]);

  const allApprovals = useMemo(() => {
    const base = fetchedApprovals ?? (storeApprovals.length > 0 ? storeApprovals : isPreview ? PREVIEW_APPROVALS : []);
    return base.filter((item) => !agentId || item.agent === agentId).map((item) => localOverrides[item.id] ?? item);
  }, [agentId, fetchedApprovals, isPreview, localOverrides, storeApprovals]);

  const counts = useMemo(() => {
    let pending = 0;
    let approved = 0;
    let rejected = 0;
    for (const a of allApprovals) {
      if (a.state === "pending") pending += 1;
      else if (a.state === "approved" || a.state === "used") approved += 1;
      else if (a.state === "rejected") rejected += 1;
    }
    return { pending, approved, rejected, all: allApprovals.length };
  }, [allApprovals]);

  const agents = useMemo(() => {
    const map = new Map<string, string>();
    for (const a of allApprovals) {
      map.set(a.agent, a.agentName ?? a.agent);
    }
    return Array.from(map.entries()).map(([id, name]) => ({ id, name }));
  }, [allApprovals]);

  const hasMultipleGates = useMemo(() => {
    const hasFixed = allApprovals.some((a) => isFixedCoreAction(a.kind));
    const hasExternal = allApprovals.some((a) => !isFixedCoreAction(a.kind));
    return hasFixed && hasExternal;
  }, [allApprovals]);

  const filtered = useMemo(() => {
    const q = search.trim().toLowerCase();
    return allApprovals.filter((a) => {
      if (tab === "pending" && a.state !== "pending") return false;
      if (tab === "approved" && a.state !== "approved" && a.state !== "used") return false;
      if (tab === "rejected" && a.state !== "rejected") return false;
      if (agentFilter !== "all" && a.agent !== agentFilter) return false;
      if (gateFilter === "fixed_core" && !isFixedCoreAction(a.kind)) return false;
      if (gateFilter === "external" && isFixedCoreAction(a.kind)) return false;
      if (!q) return true;
      const hay = `${a.summary} ${a.target} ${a.agentName ?? a.agent} ${a.text ?? ""} ${a.kind}`.toLowerCase();
      return hay.includes(q);
    });
  }, [agentFilter, allApprovals, gateFilter, search, tab]);

  const groupedByAgent = useMemo(() => {
    const map = new Map<string, { agent: string; label: string; items: Approval[] }>();
    for (const a of filtered) {
      const existing = map.get(a.agent);
      if (existing) existing.items.push(a);
      else map.set(a.agent, { agent: a.agent, label: a.agentName ?? a.agent, items: [a] });
    }
    return Array.from(map.values());
  }, [filtered]);

  useEffect(() => {
    if (filtered.length === 0) {
      setSelectedId(null);
    } else if (selectedId === null || !filtered.some((a) => a.id === selectedId)) {
      setSelectedId(filtered[0]!.id);
    }
  }, [filtered, selectedId]);

  const selectedApproval = filtered.find((a) => a.id === selectedId) ?? filtered[0] ?? null;

  const handleDecide = async (approval: Approval, decision: ApprovalDecision, reason?: string) => {
    const previous = approval;
    const optimistic: Approval = {
      ...approval,
      state: decision === "approve" ? "approved" : "rejected",
      decidedAt: new Date().toISOString(),
      decidedBy: approval.approverName ?? "Workspace Owner",
      decidedVia: "app",
      stateReason: reason ?? null,
    };

    setSubmittingId(approval.id);
    setLocalOverrides((prev) => ({ ...prev, [approval.id]: optimistic }));

    try {
      if (client) {
        const updated = await client.decideApproval(approval.id, decision, approval.payloadHash, reason);
        setLocalOverrides((prev) => ({ ...prev, [approval.id]: updated }));
        await store.getState().refreshRoomState();
      }
      setNoticesById((prev) => ({
        ...prev,
        [approval.id]: {
          text: decision === "approve" ? "Payload approved." : "Request rejected.",
          failed: false,
        },
      }));
      pushToast({
        tone: decision === "approve" ? "success" : "info",
        title: decision === "approve" ? "Approval granted" : "Approval rejected",
        description: approval.summary,
      });
    } catch (err: unknown) {
      setLocalOverrides((prev) => ({ ...prev, [approval.id]: previous }));
      const msg = err instanceof Error ? err.message : "Could not record approval decision.";
      setNoticesById((prev) => ({
        ...prev,
        [approval.id]: { text: msg, failed: true },
      }));
      pushToast({ tone: "danger", title: "Approval failed", description: msg });
      if (client) {
        client
          .getApproval(approval.id)
          .then((fresh) => setLocalOverrides((prev) => ({ ...prev, [approval.id]: fresh })))
          .catch(() => undefined);
      }
    } finally {
      setSubmittingId(null);
    }
  };

  const handleWithdraw = async (approval: Approval, reason?: string) => {
    const previous = approval;
    setSubmittingId(approval.id);
    setLocalOverrides((prev) => ({
      ...prev,
      [approval.id]: { ...approval, state: "withdrawn", stateReason: reason ?? null },
    }));
    try {
      if (client) {
        const updated = await client.withdrawApproval(approval.id, reason);
        setLocalOverrides((prev) => ({ ...prev, [approval.id]: updated }));
        await store.getState().refreshRoomState();
      }
      pushToast({ tone: "info", title: "Approval withdrawn", description: approval.summary });
    } catch (err: unknown) {
      setLocalOverrides((prev) => ({ ...prev, [approval.id]: previous }));
      pushToast({
        tone: "danger",
        title: "Could not withdraw",
        description: err instanceof Error ? err.message : "Server error.",
      });
    } finally {
      setSubmittingId(null);
    }
  };

  return (
    <div data-testid="approvals-page" className="flex min-h-0 flex-1 flex-col overflow-hidden bg-[var(--eh-bg)]">
      {/* Header Toolbar */}
      <div className="flex flex-wrap items-center justify-between gap-3 border-b border-[var(--eh-border-subtle)] bg-[var(--eh-bg)] px-6 py-3">
        <div className="flex items-center gap-2.5">
          <h1 className="text-chat font-bold tracking-[-0.02em] text-[var(--eh-text)]">Approvals</h1>
          <Badge tone={counts.pending > 0 ? "danger" : "neutral"} dot={counts.pending > 0}>
            {counts.pending} pending
          </Badge>
        </div>

        <div className="flex flex-wrap items-center gap-3">
          <Tabs value={tab} onValueChange={(v) => setTab(v as StateTab)} variant="pill">
            <TabList aria-label="Approval state filter">
              <Tab value="pending" badge={<span className="tabular-nums text-micro opacity-75">{counts.pending}</span>}>
                Pending
              </Tab>
              <Tab value="approved" badge={<span className="tabular-nums text-micro opacity-75">{counts.approved}</span>}>
                Approved
              </Tab>
              <Tab value="rejected" badge={<span className="tabular-nums text-micro opacity-75">{counts.rejected}</span>}>
                Rejected
              </Tab>
              <Tab value="all" badge={<span className="tabular-nums text-micro opacity-75">{counts.all}</span>}>
                All
              </Tab>
            </TabList>
          </Tabs>
        </div>
      </div>

      {/* Master-Detail SplitPane */}
      <SplitPane
        side="left"
        widthPx={listWidthPx}
        onWidthChange={setListWidthPx}
        minPx={290}
        maxPx={480}
        defaultPx={370}
        minOtherPx={420}
        paneLabel="Resize approvals list"
        className="min-h-0 flex-1"
        paneClassName="border-r border-[var(--eh-border)] bg-[var(--eh-bg)]"
        pane={
          <div className="flex h-full flex-col overflow-hidden">
            <div className="flex flex-col gap-2 border-b border-[var(--eh-border-subtle)] p-3">
              <Input
                inputSize="sm"
                aria-label="Search approvals"
                placeholder="Search target, payload, or agent…"
                value={search}
                onChange={(e) => setSearch(e.target.value)}
                onClear={() => setSearch("")}
                leading={<Icon name="search" className="h-3.5 w-3.5" aria-hidden="true" />}
              />
              {agents.length > 1 && (
                <div className="flex flex-wrap gap-1">
                  <Chip label="All agents" selected={agentFilter === "all"} onClick={() => setAgentFilter("all")} />
                  {agents.map((ag) => (
                    <Chip key={ag.id} label={ag.name} selected={agentFilter === ag.id} onClick={() => setAgentFilter(ag.id)} />
                  ))}
                </div>
              )}
              {hasMultipleGates && (
                <div data-testid="approvals-gate-filter" className="flex flex-wrap gap-1">
                  <Chip label="All gates" selected={gateFilter === "all"} onClick={() => setGateFilter("all")} />
                  <Chip label="Fixed-core" selected={gateFilter === "fixed_core"} onClick={() => setGateFilter("fixed_core")} />
                  <Chip label="External actions" selected={gateFilter === "external"} onClick={() => setGateFilter("external")} />
                </div>
              )}
            </div>

            <div className="min-h-0 flex-1 overflow-y-auto p-3">
              {groupedByAgent.length === 0 ? (
                <EmptyState
                  icon={<Icon name="shield-check" className="h-5 w-5" />}
                  title="Inbox clear"
                  description="No approval requests match the selected state or agent filter."
                />
              ) : (
                <div className="flex flex-col gap-4">
                  {groupedByAgent.map((group) => (
                    <Section key={group.agent} title={group.label} count={group.items.length} collapsible defaultExpanded>
                      <div className="flex flex-col gap-1.5 pt-1">
                        {group.items.map((item) => {
                          const selected = selectedApproval?.id === item.id;
                          const amount = formatCurrency(item.amountCents, item.amountCurrency);
                          return (
                            <button
                              key={item.id}
                              type="button"
                              data-testid={`approval-row-${item.id}`}
                              onClick={() => setSelectedId(item.id)}
                              aria-current={selected ? "true" : undefined}
                              className={cn(
                                "relative flex flex-col gap-1.5 rounded-[10px] border p-3 text-left transition-colors",
                                "focus-visible:outline-2 focus-visible:outline-[var(--eh-focus-ring)]",
                                selected ? "eh-selected" : "border-[var(--eh-border-subtle)] bg-[var(--eh-bg)] hover:bg-[var(--eh-hover)]",
                              )}
                            >
                              <div className="flex items-center justify-between gap-2">
                                <div className="flex flex-wrap items-center gap-1.5">
                                  <Badge tone={actionKindTone(item.kind)}>{item.kind}</Badge>
                                  {isFixedCoreAction(item.kind) && <Badge tone="danger">Fixed-core</Badge>}
                                  <Badge tone={approvalStateTone(item.state)}>{item.state}</Badge>
                                  {item.state === "pending" && item.waitsOnOwner !== false && <Badge tone="danger">Only you</Badge>}
                                </div>
                                <span className="text-micro text-[var(--eh-text-faint)]">{formatRelativeTime(item.createdAt)}</span>
                              </div>
                              <div className="line-clamp-2 text-list font-semibold leading-snug text-[var(--eh-text)]">{item.summary}</div>
                              <div className="flex items-center justify-between gap-2 text-caption text-[var(--eh-text-muted)]">
                                <span className="truncate font-mono">
                                  {matchConnectionForApproval(item, connectionsCache)?.label ?? item.target}
                                </span>
                                {amount && <span className="shrink-0 font-semibold text-[var(--eh-text)]">{amount}</span>}
                              </div>
                            </button>
                          );
                        })}
                      </div>
                    </Section>
                  ))}
                </div>
              )}
            </div>
          </div>
        }
      >
        <div className="min-h-0 flex-1 overflow-y-auto px-6 py-5">
          <div className="mx-auto max-w-column">
            {selectedApproval ? (
              <ApprovalDetailPanel
                approval={selectedApproval}
                connections={connectionsCache}
                spaces={spaces}
                notice={noticesById[selectedApproval.id]}
                submitting={submittingId === selectedApproval.id}
                onDecide={(decision, reason) => handleDecide(selectedApproval, decision, reason)}
                onWithdraw={(reason) => handleWithdraw(selectedApproval, reason)}
                onOpenTask={(taskId) => openThreadInPane(store, { kind: "task", taskId })}
                onOpenConnection={() => store.getState().navigate({ kind: "connections" })}
              />
            ) : (
              <EmptyState
                icon={<Icon name="shield-check" className="h-5 w-5" />}
                title="Select an approval to inspect"
                description="Choose any request on the left to review what it asks to do and approve or reject it."
              />
            )}
          </div>
        </div>
      </SplitPane>
    </div>
  );
}
