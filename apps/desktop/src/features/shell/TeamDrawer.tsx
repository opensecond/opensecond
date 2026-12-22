import { Suspense, lazy, useEffect, useState } from "react";
import type { Agent, AgentRow, AgentSupervisionAction, AgentSupervisionChange } from "@/api/types.ts";
import { Badge, Button, CastTile, Dialog, DialogBody, Icon, cn, useToast } from "@/design-system/index.ts";
import { fireAndForget } from "@/features/phase3Data.ts";
import {
  findOrgNode,
  friendlyBrainSummary,
  friendlyBudgetLine,
  friendlyStatus,
  friendlyWorksWithLine,
} from "@/features/settings/agentFriendly.ts";
import {
  AdvancedAiToggle,
  AdvancedRoutingFields,
  BudgetBar,
  CARD_CLS,
  COL2,
  COL3,
  DIV_TOP,
  FOCUS_CLS,
  TeamLimitsSection,
  TeammateProfileHeader,
  WhatTheyDoSection,
} from "@/features/settings/TeammateSections.tsx";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { buildOrgTree, isBudgetBrake, isBudgetWarn, type OrgTreeNode } from "./agentSupervision.ts";
import { castRoleFor } from "./castRole.ts";

const LazyAgentBrainEditor = lazy(() => import("@/features/settings/AgentBrainEditor.tsx"));

export interface TeamDrawerProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
}

function TeammateListCard({
  node,
  allAgents,
  onSelect,
  onOpenChat,
}: {
  node: OrgTreeNode;
  allAgents: readonly AgentRow[];
  onSelect: (id: string) => void;
  onOpenChat: (roomId: number) => void;
}) {
  const { agent, depth, children } = node;
  const status = friendlyStatus(agent);
  const budget = friendlyBudgetLine(agent);
  return (
    <div data-testid={`org-node-${agent.id}`} className={COL2}>
      <div
        className={cn(CARD_CLS, isBudgetBrake(agent) ? "border-[var(--eh-danger)]" : isBudgetWarn(agent) && "border-[var(--eh-sun)]")}
        style={depth > 0 ? { marginLeft: Math.min(depth, 3) * 20 } : undefined}
      >
        <div className="flex items-center justify-between gap-3">
          <button
            type="button"
            data-testid={`team-card-${agent.id}`}
            onClick={() => onSelect(agent.id)}
            className={cn("flex min-w-0 flex-1 items-center gap-2.5 rounded-md text-left hover:bg-[var(--eh-hover)]", FOCUS_CLS)}
          >
            <CastTile role={agent.id === "main" ? "lead" : castRoleFor(agent)} size={36} radius={10} />
            <div className="min-w-0 flex-1">
              <div className="flex flex-wrap items-center gap-1.5">
                <span className="truncate text-row font-semibold text-[var(--eh-text)]">{agent.name}</span>
                <Badge tone={status.tone}>{status.label}</Badge>
              </div>
              <p className="truncate text-caption text-[var(--eh-text-faint)]">{friendlyWorksWithLine(agent, allAgents)}</p>
            </div>
            <Icon name="chevron-right" className="h-4 w-4 shrink-0 text-[var(--eh-text-faint)]" aria-hidden="true" />
          </button>
          <Button size="sm" variant="secondary" data-testid={`org-chat-${agent.id}`} onClick={() => onOpenChat(agent.room)}>
            Chat
          </Button>
        </div>
        {status.note && (
          <p className="mt-2 rounded-md border border-[var(--eh-sun)] bg-[var(--eh-inset-bg)] px-2.5 py-1.5 text-caption text-[var(--eh-text)]">
            {status.note}
          </p>
        )}
        {budget && (
          <div className="mt-2.5">
            <BudgetBar budget={budget} testId={`org-budget-${agent.id}`} />
          </div>
        )}
      </div>
      {children.map((child) => (
        <TeammateListCard key={child.agent.id} node={child} allAgents={allAgents} onSelect={onSelect} onOpenChat={onOpenChat} />
      ))}
    </div>
  );
}

/** Lazy-loaded "Your team" dialog listing teammates cleanly and opening one unified teammate detail view. */
export function TeamDrawer({ open, onOpenChange }: TeamDrawerProps) {
  const store = useWorkspaceStoreApi();
  const { pushToast } = useToast();
  const agents = useWorkspace((s) => s.state?.agents ?? []);
  const spaces = useWorkspace((s) => s.spaces);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [detailAgent, setDetailAgent] = useState<Agent | null>(null);
  const [busyId, setBusyId] = useState<string | null>(null);
  const [advancedOpen, setAdvancedOpen] = useState(false);

  const tree = buildOrgTree(agents);
  const node = selectedId ? findOrgNode(tree, selectedId) : null;

  useEffect(() => {
    setAdvancedOpen(false);
    if (!open || !selectedId) {
      setDetailAgent(null);
      return undefined;
    }
    const client = store.getState().getClient();
    if (!client || typeof client.getAgent !== "function") {
      setDetailAgent(null);
      return undefined;
    }
    const ctrl = new AbortController();
    client
      .getAgent(selectedId, ctrl.signal)
      .then((res) => setDetailAgent(res.agent))
      .catch(() => setDetailAgent(null));
    return () => ctrl.abort();
  }, [open, selectedId, store]);

  const run = async (
    agent: AgentRow,
    okTitle: string,
    failTitle: string,
    fn: (c: NonNullable<ReturnType<ReturnType<typeof store.getState>["getClient"]>>) => Promise<unknown>,
  ) => {
    const client = store.getState().getClient();
    if (!client) return;
    setBusyId(agent.id);
    try {
      await fn(client);
      await store.getState().refreshRoomState();
      pushToast({ tone: "success", title: okTitle });
    } catch (err) {
      pushToast({ tone: "danger", title: failTitle, description: err instanceof Error ? err.message : undefined });
    } finally {
      setBusyId(null);
    }
  };

  const openChat = (roomId: number) => {
    onOpenChange(false);
    store.getState().selectRoom(roomId);
  };
  const patch = (agent: AgentRow, change: AgentSupervisionChange) =>
    fireAndForget(run(agent, `Updated ${agent.name}`, "Could not update teammate", (c) => c.updateAgentSupervision(agent.id, change)));
  const act = (agent: AgentRow, action: AgentSupervisionAction) =>
    fireAndForget(run(agent, `Updated ${agent.name}`, "Could not update teammate", (c) => c.agentSupervisionAction(agent.id, { action })));
  const addButton = (
    <Button
      size="sm"
      variant="secondary"
      data-testid="team-add-teammate"
      iconLeft={<Icon name="plus" className="h-3.5 w-3.5" />}
      onClick={() => {
        onOpenChange(false);
        store.getState().navigate({ kind: "teammates" });
      }}
    >
      Add teammate
    </Button>
  );

  return (
    <Dialog
      open={open}
      onOpenChange={(next) => {
        if (!next) setSelectedId(null);
        onOpenChange(next);
      }}
      size="lg"
      title={node ? node.agent.name : "Your team"}
      description={node ? "Profile, limits, and settings in one place." : "Teammates who work for you. Direct teammates appear on Home."}
      data-testid="team-drawer-dialog"
    >
      <DialogBody className="flex max-h-[68vh] flex-col gap-2.5 overflow-y-auto">
        {node ? (
          (() => {
            const { agent, managerCandidates } = node;
            const busy = busyId === agent.id;
            const spaceId = agent.homeSpace ?? 1;
            const spaceName = spaceId === 1 ? "Personal Space" : (spaces.find((s) => s.id === spaceId)?.name ?? `Space ${spaceId}`);
            return (
              <div data-testid={`team-detail-${agent.id}`} className={COL3}>
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <Button
                    size="sm"
                    variant="ghost"
                    data-testid="team-detail-back"
                    iconLeft={<Icon name="arrow-left" className="h-3.5 w-3.5" />}
                    onClick={() => setSelectedId(null)}
                  >
                    Your team
                  </Button>
                  <div className="flex gap-1.5">
                    <Button
                      size="sm"
                      variant="ghost"
                      onClick={() => {
                        onOpenChange(false);
                        store.getState().navigate({ kind: "settings", pane: "agents", agentId: agent.id });
                      }}
                    >
                      All permissions
                    </Button>
                    <Button size="sm" variant="secondary" data-testid={`org-chat-${agent.id}`} onClick={() => openChat(agent.room)}>
                      Chat
                    </Button>
                  </div>
                </div>

                <div className={CARD_CLS}>
                  <TeammateProfileHeader
                    agent={agent}
                    avatar={<CastTile role={agent.id === "main" ? "lead" : castRoleFor(agent)} size={42} radius={12} />}
                    subtitle={friendlyWorksWithLine(agent, agents)}
                    busy={busy}
                    toggleTestId={`org-toggle-${agent.id}`}
                    onToggleEnabled={() => act(agent, agent.enabled ? "pause" : "resume")}
                  />
                </div>

                <div className={cn(CARD_CLS, COL2)}>
                  <WhatTheyDoSection
                    key={agent.id}
                    isMain={agent.id === "main"}
                    savedValue={detailAgent?.persona ?? ""}
                    saving={busy}
                    inputTestId={`team-persona-input-${agent.id}`}
                    saveTestId={`team-persona-save-${agent.id}`}
                    onSave={(persona) =>
                      run(agent, `Saved changes for ${agent.name}`, "Could not save changes", async (c) => {
                        if (typeof c.updateAgent === "function") setDetailAgent((await c.updateAgent(agent.id, { persona })).agent);
                      })
                    }
                  />
                </div>

                <div className={cn(CARD_CLS, COL3)}>
                  <TeamLimitsSection
                    key={agent.id}
                    agent={agent}
                    managerCandidates={managerCandidates}
                    busy={busy}
                    mode="drawer"
                    onPatch={(c) => patch(agent, c)}
                    onAction={(a) => act(agent, a)}
                  />
                </div>

                <div className={cn(CARD_CLS, COL3)}>
                  <AdvancedAiToggle
                    open={advancedOpen}
                    summary={friendlyBrainSummary(detailAgent?.brain ?? null)}
                    testId={`team-advanced-toggle-${agent.id}`}
                    onToggle={() => setAdvancedOpen((cur) => !cur)}
                  />
                  {advancedOpen && (
                    <div data-testid={`team-advanced-body-${agent.id}`} className={cn(COL3, DIV_TOP)}>
                      {detailAgent && (
                        <Suspense fallback={null}>
                          <LazyAgentBrainEditor
                            agent={detailAgent}
                            spaceName={spaceName}
                            embedded
                            onSaved={(brain) => setDetailAgent({ ...detailAgent, brain })}
                          />
                        </Suspense>
                      )}
                      <AdvancedRoutingFields
                        agent={agent}
                        busy={busy}
                        visPrefix={`org-vis-${agent.id}-`}
                        escTestId={`org-escalation-${agent.id}`}
                        idTestId={`team-agent-id-${agent.id}`}
                        onPatch={(c) => patch(agent, c)}
                      />
                    </div>
                  )}
                </div>
              </div>
            );
          })()
        ) : tree.length === 0 ? (
          <div className="flex flex-col items-center gap-3 py-8 text-center">
            <p className="text-meta text-[var(--eh-text-faint)]">No teammates yet.</p>
            {addButton}
          </div>
        ) : (
          <>
            {tree.map((n) => (
              <TeammateListCard key={n.agent.id} node={n} allAgents={agents} onSelect={setSelectedId} onOpenChat={openChat} />
            ))}
            <div className="pt-1">{addButton}</div>
          </>
        )}
      </DialogBody>
    </Dialog>
  );
}
