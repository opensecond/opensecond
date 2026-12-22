import { useState } from "react";
import type { AgentEscalationPolicy, AgentRow, AgentSupervisionAction, AgentSupervisionChange, AgentVisibilityMode } from "@/api/types.ts";
import { Badge, Button, CastTile, Dialog, DialogBody, Input, cn, useToast } from "@/design-system/index.ts";
import { fireAndForget } from "@/features/phase3Data.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { buildOrgTree, formatBudgetGauge, isBudgetBrake, isBudgetWarn, tuckedAgentsCount, type OrgTreeNode } from "./agentSupervision.ts";
import { castRoleFor } from "./castRole.ts";

export interface TeamDrawerProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
}

const CARD_CLS = "rounded-[var(--eh-radius-card)] border border-[var(--eh-border)] bg-[var(--eh-surface-raised)] p-3";
const SELECT_CLS = "h-8 rounded-md border border-[var(--eh-border)] bg-[var(--eh-surface)] px-2 text-meta text-[var(--eh-text)]";
const FIELD_CLS = "flex flex-col gap-1 text-caption text-[var(--eh-text-muted)]";
const VIS_MODES: readonly [AgentVisibilityMode, string][] = [
  ["auto", "Auto"],
  ["home_direct", "Home"],
  ["team_drawer", "Drawer"],
];
const ESC_POLICIES: readonly [AgentEscalationPolicy, string][] = [
  ["one_hop", "1-hop (Manager first)"],
  ["direct_owner", "Direct to owner"],
  ["manager_only", "Manager only"],
];

function statusOf(a: AgentRow): [string, "neutral" | "warn" | "danger" | "success"] {
  if (!a.enabled) return ["Paused", "neutral"];
  if (isBudgetBrake(a)) return ["Budget brake", "danger"];
  if (a.escalationNote || a.surface === "needs_you" || a.pendingApprovals > 0) return ["Needs you", "warn"];
  if ((a.workSummary?.active ?? 0) > 0) return ["Active", "success"];
  if (isBudgetWarn(a)) return ["Budget ≥80%", "warn"];
  return ["Quiet", "neutral"];
}

function OrgNodeRow({
  node,
  busyId,
  expandedId,
  onToggleExpand,
  onUpdate,
  onAction,
  onOpenChat,
}: {
  node: OrgTreeNode;
  busyId: string | null;
  expandedId: string | null;
  onToggleExpand: (id: string) => void;
  onUpdate: (agent: AgentRow, change: AgentSupervisionChange) => Promise<void>;
  onAction: (agent: AgentRow, action: AgentSupervisionAction) => Promise<void>;
  onOpenChat: (roomId: number) => void;
}) {
  const { agent, depth, children, managerCandidates } = node;
  const isMain = agent.id === "main";
  const expanded = expandedId === agent.id;
  const busy = busyId === agent.id;
  const [statusLabel, statusTone] = statusOf(agent);
  const gauge = formatBudgetGauge(agent);
  const [budgetDraft, setBudgetDraft] = useState(agent.budgetLimitCents != null ? (agent.budgetLimitCents / 100).toFixed(2) : "");
  const visibility: AgentVisibilityMode = agent.visibilityMode ?? "auto";
  const policy: AgentEscalationPolicy = agent.escalationPolicy ?? "one_hop";
  const role = agent.roleTier === "chief" || isMain ? "Chief" : agent.roleTier === "lead" || !agent.reportsTo ? "Lead" : "Specialist";
  const patch = (change: AgentSupervisionChange) => fireAndForget(onUpdate(agent, change));
  const act = (action: AgentSupervisionAction) => fireAndForget(onAction(agent, action));

  const saveBudget = () => {
    const trimmed = budgetDraft.trim();
    if (!trimmed) return patch({ budgetLimitCents: null });
    const parsed = Number(trimmed);
    if (Number.isFinite(parsed) && parsed >= 0) patch({ budgetLimitCents: Math.round(parsed * 100) });
  };

  return (
    <div data-testid={`org-node-${agent.id}`} className="flex flex-col gap-2">
      <div
        className={cn(CARD_CLS, isBudgetBrake(agent) ? "border-[var(--eh-danger)]" : isBudgetWarn(agent) && "border-[var(--eh-sun)]")}
        style={depth > 0 ? { marginLeft: Math.min(depth, 3) * 20 } : undefined}
      >
        <div className="flex items-start justify-between gap-3">
          <div className="flex min-w-0 items-center gap-2.5">
            <CastTile role={isMain ? "lead" : castRoleFor(agent)} size={34} radius={10} />
            <div className="min-w-0">
              <div className="flex flex-wrap items-center gap-1.5">
                <span className="truncate text-row font-semibold text-[var(--eh-text)]">{agent.name}</span>
                <Badge tone="neutral">{role}</Badge>
                <Badge tone={statusTone}>{statusLabel}</Badge>
              </div>
              <p className="truncate text-caption text-[var(--eh-text-faint)]">
                {agent.reportsTo ? `Reports to ${agent.reportsTo}` : "Reports to Owner (Home)"}
                {agent.workSummary?.descendants ? ` · ${agent.workSummary.descendants} nested` : ""}
                {agent.surface === "team_drawer" ? " · In drawer" : ""}
              </p>
            </div>
          </div>

          <div className="flex shrink-0 items-center gap-1.5">
            <Button size="sm" variant="ghost" data-testid={`org-chat-${agent.id}`} onClick={() => onOpenChat(agent.room)}>
              Chat
            </Button>
            <Button
              size="sm"
              variant="secondary"
              data-testid={`org-manage-${agent.id}`}
              aria-expanded={expanded}
              onClick={() => onToggleExpand(agent.id)}
            >
              {expanded ? "Close" : "Manage"}
            </Button>
          </div>
        </div>

        {agent.escalationNote && (
          <p className="mt-2 rounded-md border border-[var(--eh-sun)] bg-[var(--eh-inset-bg)] px-2.5 py-1.5 text-caption">
            {agent.escalationNote}
          </p>
        )}

        {gauge && (
          <div className="mt-2.5 flex flex-col gap-1" data-testid={`org-budget-${agent.id}`}>
            <div className="flex justify-between text-caption text-[var(--eh-text-muted)]">
              <span>Budget</span>
              <span className="tabular-nums">{gauge.label}</span>
            </div>
            <div className="h-1.5 overflow-hidden rounded-full bg-[var(--eh-pressed)]">
              <div
                className={cn(
                  "h-full rounded-full",
                  gauge.tone === "brake"
                    ? "bg-[var(--eh-danger)]"
                    : gauge.tone === "warn"
                      ? "bg-[var(--eh-sun)]"
                      : "bg-[var(--eh-success)]",
                )}
                style={{ width: `${gauge.pct}%` }}
              />
            </div>
          </div>
        )}

        {expanded && (
          <div className="mt-3 flex flex-col gap-3 border-t border-[var(--eh-border-subtle)] pt-3">
            <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
              <label className={FIELD_CLS}>
                Reports to
                <select
                  data-testid={`org-reports-to-${agent.id}`}
                  disabled={isMain || busy}
                  value={agent.reportsTo ?? ""}
                  onChange={(e) => patch({ reportsTo: e.target.value || null })}
                  className={SELECT_CLS}
                >
                  <option value="">Owner (Home)</option>
                  {managerCandidates.map((c) => (
                    <option key={c.id} value={c.id}>
                      {c.name}
                    </option>
                  ))}
                </select>
              </label>

              <label className={FIELD_CLS}>
                Escalation policy
                <select
                  data-testid={`org-escalation-${agent.id}`}
                  disabled={busy}
                  value={policy}
                  onChange={(e) => patch({ escalationPolicy: e.target.value as AgentEscalationPolicy })}
                  className={SELECT_CLS}
                >
                  {ESC_POLICIES.map(([value, label]) => (
                    <option key={value} value={value}>
                      {label}
                    </option>
                  ))}
                </select>
              </label>
            </div>

            <div className="flex flex-wrap items-end gap-2">
              <div className="min-w-[160px] flex-1">
                <Input
                  label="Budget cap (USD)"
                  data-testid={`org-budget-input-${agent.id}`}
                  value={budgetDraft}
                  onChange={(e) => setBudgetDraft(e.target.value)}
                  placeholder="Uncapped"
                  inputSize="sm"
                  disabled={busy}
                />
              </div>
              <Button size="sm" variant="secondary" disabled={busy} data-testid={`org-budget-save-${agent.id}`} onClick={saveBudget}>
                Save cap
              </Button>
              {agent.budgetLimitCents != null && (
                <Button
                  size="sm"
                  variant="ghost"
                  disabled={busy}
                  onClick={() => {
                    setBudgetDraft("");
                    patch({ budgetLimitCents: null });
                  }}
                >
                  Clear
                </Button>
              )}
            </div>

            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex items-center gap-1" role="group" aria-label={`Visibility for ${agent.name}`}>
                {VIS_MODES.map(([mode, label]) => (
                  <Button
                    key={mode}
                    size="sm"
                    variant={visibility === mode ? "primary" : "ghost"}
                    data-testid={`org-vis-${agent.id}-${mode}`}
                    disabled={busy || (isMain && mode === "team_drawer")}
                    onClick={() => patch({ visibilityMode: mode })}
                  >
                    {label}
                  </Button>
                ))}
              </div>

              <div className="flex flex-wrap items-center gap-1.5">
                {!isMain && (
                  <Button
                    size="sm"
                    variant="secondary"
                    disabled={busy}
                    data-testid={`org-toggle-${agent.id}`}
                    onClick={() => act(agent.enabled ? "pause" : "resume")}
                  >
                    {agent.enabled ? "Pause" : "Resume"}
                  </Button>
                )}
                {agent.reportsTo && (
                  <Button
                    size="sm"
                    variant="secondary"
                    disabled={busy}
                    data-testid={`org-takeover-${agent.id}`}
                    onClick={() => act("takeover")}
                  >
                    Take over
                  </Button>
                )}
                {agent.escalationNote && (
                  <Button size="sm" variant="ghost" disabled={busy} data-testid={`org-resolve-${agent.id}`} onClick={() => act("resolve")}>
                    Resolve
                  </Button>
                )}
              </div>
            </div>
          </div>
        )}
      </div>

      {children.map((child) => (
        <OrgNodeRow
          key={child.agent.id}
          node={child}
          busyId={busyId}
          expandedId={expandedId}
          onToggleExpand={onToggleExpand}
          onUpdate={onUpdate}
          onAction={onAction}
          onOpenChat={onOpenChat}
        />
      ))}
    </div>
  );
}

/** Lazy-loaded Team drawer showing the persisted org tree, rolled-up budgets, and quick supervision controls. */
export function TeamDrawer({ open, onOpenChange }: TeamDrawerProps) {
  const store = useWorkspaceStoreApi();
  const { pushToast } = useToast();
  const agents = useWorkspace((s) => s.state?.agents ?? []);
  const [expandedId, setExpandedId] = useState<string | null>(null);
  const [busyId, setBusyId] = useState<string | null>(null);

  const tree = buildOrgTree(agents);
  const tucked = tuckedAgentsCount(agents);

  const run = async (
    agent: AgentRow,
    title: string,
    failTitle: string,
    fn: (c: NonNullable<ReturnType<ReturnType<typeof store.getState>["getClient"]>>) => Promise<unknown>,
  ) => {
    const client = store.getState().getClient();
    if (!client) return;
    setBusyId(agent.id);
    try {
      await fn(client);
      await store.getState().refreshRoomState();
      pushToast({ tone: "success", title });
    } catch (err) {
      pushToast({ tone: "danger", title: failTitle, description: err instanceof Error ? err.message : undefined });
    } finally {
      setBusyId(null);
    }
  };

  const handleUpdate = (agent: AgentRow, change: AgentSupervisionChange) =>
    run(agent, `Updated ${agent.name}`, "Could not update agent", (c) => c.updateAgentSupervision(agent.id, change));

  const handleAction = (agent: AgentRow, action: AgentSupervisionAction) =>
    run(agent, `${agent.name}: ${action}`, `Could not ${action} agent`, (c) => c.agentSupervisionAction(agent.id, { action }));

  return (
    <Dialog
      open={open}
      onOpenChange={onOpenChange}
      size="lg"
      title="Team"
      description={tucked > 0 ? `${tucked} nested in drawer unless escalated.` : "Org hierarchy, budgets, and supervision."}
      data-testid="team-drawer-dialog"
    >
      <DialogBody className="flex max-h-[68vh] flex-col gap-2.5 overflow-y-auto">
        {tree.length === 0 ? (
          <p className="py-6 text-center text-meta text-[var(--eh-text-faint)]">No configured teammates yet.</p>
        ) : (
          tree.map((node) => (
            <OrgNodeRow
              key={node.agent.id}
              node={node}
              busyId={busyId}
              expandedId={expandedId}
              onToggleExpand={(id) => setExpandedId((cur) => (cur === id ? null : id))}
              onUpdate={handleUpdate}
              onAction={handleAction}
              onOpenChat={(roomId) => {
                onOpenChange(false);
                store.getState().selectRoom(roomId);
              }}
            />
          ))
        )}
      </DialogBody>
    </Dialog>
  );
}
