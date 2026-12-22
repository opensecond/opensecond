import { useCallback, useEffect, useMemo, useState } from "react";
import { apiErrorCode } from "@/api/client.ts";
import type {
  Agent,
  AgentEscalationPolicy,
  AgentPrincipalKind,
  AgentSupervisionAction,
  AgentVisibilityMode,
  Approver,
  Policy,
  SpaceView,
  TrustedRequester,
} from "@/api/types.ts";
import { useToast } from "@/design-system/index.ts";
import { PREVIEW_AGENTS, PREVIEW_AGENT_POLICIES, PREVIEW_APPROVERS, PREVIEW_TRUSTED_REQUESTERS } from "@/features/phase4PreviewData.ts";
import { loadComputePolicies, useCompute } from "@/features/providers/computeStore.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { NewTeammatePanel } from "./NewTeammatePanel.tsx";
import { SpaceTeammateList } from "./SpaceTeammateList.tsx";
import { TeammateProfilePanel } from "./TeammateProfilePanel.tsx";
import {
  PERSONAL_SPACE_ID,
  chiefOfStaffOf,
  groupAgentsBySpace,
  openChiefWithDraft,
  resolveAgentSpaceId,
  spaceNameOf,
  userSpaces,
} from "./spaceTeammates.ts";
import { teammateIdFor } from "./teammatesModel.ts";

export interface TeammateWorkspaceProps {
  initialAgentId?: string;
  initialSpaceId?: number | null;
  /** Compact single-pane navigation inside a dialog (`TeamDrawer`). */
  compact?: boolean;
  /** Optional callback after opening chat or asking the Chief of Staff (closes drawer). */
  onCloseContainer?: () => void;
}

const PREVIEW_SPACES: readonly SpaceView[] = [
  { id: 1, name: "Personal", slug: "personal", kind: "personal", personal: true, createdAt: "2026-12-18T00:00:00Z" },
  { id: 2, name: "Northwind", slug: "northwind", kind: "external", personal: false, createdAt: "2026-12-18T00:00:00Z" },
];

/** Shared Space-native teammates master/detail workspace powering TeammatesPage, TeamDrawer, and SettingsAgentsPane. */
export function TeammateWorkspace({ initialAgentId, initialSpaceId = null, compact = false, onCloseContainer }: TeammateWorkspaceProps) {
  const store = useWorkspaceStoreApi();
  const { pushToast } = useToast();
  const state = useWorkspace((s) => s.state);
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const rawSpaces = useWorkspace((s) => s.spaces);
  const spacesLoaded = useWorkspace((s) => s.spacesLoaded);
  const activeSpaceId = useWorkspace((s) => s.activeSpaceId);
  const client = useWorkspace((s) => s.getClient());
  const isPreview = connectionMode === "preview";
  const src = useMemo(() => ({ client, preview: isPreview }), [client, isPreview]);
  const compute = useCompute(src);

  const spaces = useMemo(() => {
    const visible = userSpaces(rawSpaces);
    if (visible.length > 0) return visible;
    return isPreview ? PREVIEW_SPACES : [{ id: 1, name: "Personal", slug: "personal", kind: "personal", personal: true, createdAt: "" }];
  }, [isPreview, rawSpaces]);

  const rooms = useMemo(() => state?.rooms ?? [], [state?.rooms]);
  const [agents, setAgents] = useState<Agent[]>(() =>
    isPreview ? PREVIEW_AGENTS.map((a) => ({ ...a })) : (state?.agents ?? []).map((a) => ({ ...a })),
  );
  const [policiesByAgent, setPoliciesByAgent] = useState<Record<string, Policy[]>>(() => (isPreview ? { ...PREVIEW_AGENT_POLICIES } : {}));
  const [approvers, setApprovers] = useState<Approver[]>(() => (isPreview ? [...PREVIEW_APPROVERS] : []));
  const [requesters, setRequesters] = useState<TrustedRequester[]>(() => (isPreview ? [...PREVIEW_TRUSTED_REQUESTERS] : []));
  const [selectedSpaceId, setSelectedSpaceId] = useState<number | null>(initialSpaceId);
  const [selectedId, setSelectedId] = useState<string | null>(initialAgentId ?? (compact ? null : (agents[0]?.id ?? "main")));
  const [adding, setAdding] = useState(false);
  const [busy, setBusy] = useState(false);
  const [createError, setCreateError] = useState<string | null>(null);

  useEffect(() => {
    if (!isPreview && client && !spacesLoaded) {
      store
        .getState()
        .refreshSpaces()
        .catch(() => undefined);
    }
    loadComputePolicies(src);
  }, [client, isPreview, spacesLoaded, src, store]);

  const loadAll = useCallback(async () => {
    const c = store.getState().getClient();
    if (!c || connectionMode === "preview") return;
    const [aList, appList, trRes] = await Promise.all([
      c.listAgents(),
      c.listApprovers?.() ?? Promise.resolve([]),
      c.getTrustedRequesters?.() ?? Promise.resolve({ requesters: [] }),
    ]);
    setAgents(aList);
    setApprovers(appList);
    setRequesters(trRes.requesters);
    if (!compact && aList[0]) {
      setSelectedId((cur) => (cur && aList.some((a) => a.id === cur) ? cur : aList[0]!.id));
    }
  }, [compact, connectionMode, store]);

  useEffect(() => {
    loadAll().catch(() => undefined);
  }, [loadAll]);

  useEffect(() => {
    const c = store.getState().getClient();
    if (!c || connectionMode === "preview" || !selectedId || !c.getAgent) return undefined;
    const ctrl = new AbortController();
    c.getAgent(selectedId, ctrl.signal)
      .then((res) => setPoliciesByAgent((prev) => ({ ...prev, [selectedId]: res.policies })))
      .catch(() => undefined);
    return () => ctrl.abort();
  }, [connectionMode, selectedId, store]);

  const chief = useMemo(() => chiefOfStaffOf(state, agents), [agents, state]);
  const groups = useMemo(() => groupAgentsBySpace(agents, spaces, rooms, selectedSpaceId), [agents, rooms, selectedSpaceId, spaces]);
  const selected = useMemo(() => {
    if (!selectedId) return null;
    return agents.find((a) => a.id === selectedId) ?? null;
  }, [agents, selectedId]);

  const patchAgentLocal = (id: string, fn: (a: Agent) => Agent) => {
    setAgents((prev) => prev.map((a) => (a.id === id ? fn(a) : a)));
  };

  const runAgentPatch = async (agent: Agent, title: string, fn: (c: NonNullable<typeof client>) => Promise<Agent>) => {
    const c = store.getState().getClient();
    if (!c || isPreview) {
      pushToast({ title, tone: "success" });
      return;
    }
    setBusy(true);
    try {
      const updated = await fn(c);
      patchAgentLocal(agent.id, () => updated);
      await store.getState().refreshRoomState();
      pushToast({ title, tone: "success" });
    } catch (err) {
      pushToast({ title: "Could not update teammate", description: err instanceof Error ? err.message : undefined, tone: "danger" });
    } finally {
      setBusy(false);
    }
  };

  const openChatRoom = (roomId: number) => {
    store.getState().selectRoom(roomId);
    onCloseContainer?.();
  };

  const handleAskChief = (prompt: string) => openChiefWithDraft(store, chief, prompt, onCloseContainer);

  const handleCreateManual = async (input: {
    name: string;
    homeSpace: number;
    principalKind: AgentPrincipalKind;
    policyId?: string;
    persona: string | null;
  }) => {
    setCreateError(null);
    const id = teammateIdFor(input.name);
    if (!id) return;
    const c = store.getState().getClient();
    if (!c || isPreview) {
      const created: Agent = {
        id,
        name: input.name,
        principal: `agent:${id}`,
        room: 1,
        homeSpace: input.homeSpace,
        principalKind: input.principalKind,
        persona: input.persona,
        enabled: true,
        pendingApprovals: 0,
      };
      setAgents((prev) => [...prev, created]);
      setSelectedId(id);
      setAdding(false);
      return;
    }
    setBusy(true);
    try {
      const res = await c.createAgent({
        id,
        name: input.name,
        principal: `agent:${id}`,
        homeSpace: input.homeSpace,
        principalKind: input.principalKind,
        ...(input.policyId ? { brain: { policyId: input.policyId } } : {}),
        persona: input.persona,
        enabled: true,
      });
      setAgents((prev) => [...prev, res.agent]);
      setSelectedId(res.agent.id);
      setAdding(false);
      await store.getState().refreshRoomState();
      pushToast({ title: `${res.agent.name} is on your team`, tone: "success" });
    } catch (err) {
      const code = apiErrorCode(err);
      setCreateError(
        code === "external_principal_personal_space_forbidden"
          ? "External-principal agents cannot belong to the Personal Space. Select a Shared or External Space."
          : code === "space_compute_denied"
            ? "The selected compute policy is not granted to that Space."
            : err instanceof Error
              ? err.message
              : "Could not create teammate",
      );
    } finally {
      setBusy(false);
    }
  };

  const handleSavePolicy = async (agent: Agent, kind: string, approver: string) => {
    const cur = policiesByAgent[agent.id] ?? [];
    const next: Policy[] = [...cur.filter((p) => p.kind !== kind), { kind, approver, approvers: [approver] }];
    setPoliciesByAgent((prev) => ({ ...prev, [agent.id]: next }));
    const c = store.getState().getClient();
    if (!c || isPreview) return;
    try {
      const res = await c.replaceAgentPolicies(agent.id, { policies: next });
      setPoliciesByAgent((prev) => ({ ...prev, [agent.id]: res.policies }));
    } catch (err) {
      setPoliciesByAgent((prev) => ({ ...prev, [agent.id]: cur }));
      pushToast({ title: "Could not save rule", description: err instanceof Error ? err.message : undefined, tone: "danger" });
    }
  };

  const handleDelete = async (agent: Agent) => {
    const prev = agents;
    const remaining = agents.filter((a) => a.id !== agent.id);
    setAgents(remaining);
    setSelectedId(compact ? null : (remaining[0]?.id ?? null));
    const c = store.getState().getClient();
    if (!c || isPreview) {
      pushToast({ title: `Removed ${agent.name}`, tone: "info" });
      return;
    }
    try {
      const res = await c.deleteAgent(agent.id);
      setAgents(res.agents);
      await store.getState().refreshRoomState();
      pushToast({ title: `Removed ${agent.name}`, tone: "info" });
    } catch (err) {
      setAgents(prev);
      setSelectedId(agent.id);
      pushToast({ title: "Could not delete teammate", description: err instanceof Error ? err.message : undefined, tone: "danger" });
    }
  };

  const listNode = (
    <SpaceTeammateList
      groups={groups}
      spaces={spaces}
      rooms={rooms}
      selectedSpaceId={selectedSpaceId}
      selectedAgentId={adding ? null : (selected?.id ?? null)}
      chief={chief}
      onSelectSpace={setSelectedSpaceId}
      onSelectAgent={(id) => {
        setAdding(false);
        setSelectedId(id);
      }}
      onOpenChat={openChatRoom}
      onNewTeammate={() => {
        setCreateError(null);
        setAdding(true);
      }}
    />
  );

  const detailNode = adding ? (
    <NewTeammatePanel
      chief={chief}
      spaces={spaces}
      defaultSpaceId={selectedSpaceId ?? activeSpaceId ?? PERSONAL_SPACE_ID}
      policies={compute.policies}
      busy={busy}
      error={createError}
      onAskChief={handleAskChief}
      onCreateManual={(input) => {
        handleCreateManual(input).catch(() => undefined);
      }}
      onImport={() => {
        onCloseContainer?.();
        store.getState().openTeammateImport();
      }}
      onClose={compact ? () => setAdding(false) : () => setAdding(false)}
    />
  ) : selected ? (
    <TeammateProfilePanel
      key={selected.id}
      agent={selected}
      allAgents={agents}
      spaceName={spaceNameOf(resolveAgentSpaceId(selected, rooms), spaces)}
      chief={chief}
      policies={policiesByAgent[selected.id] ?? []}
      approvers={approvers}
      requesters={requesters}
      spaces={spaces}
      busy={busy}
      onToggleEnabled={(enabled) => {
        patchAgentLocal(selected.id, (a) => ({ ...a, enabled }));
        runAgentPatch(selected, enabled ? `${selected.name} is active` : `${selected.name} paused`, (c) =>
          c.updateAgent(selected.id, { enabled }).then((r) => r.agent),
        ).catch(() => undefined);
      }}
      onMessage={() => openChatRoom(selected.room)}
      onAskChiefAdjust={handleAskChief}
      onOpenApprovalHistory={() => {
        onCloseContainer?.();
        store.getState().navigate({ kind: "approvals", agentId: selected.id });
      }}
      onSaveLimit={(budgetLimitCents) => {
        runAgentPatch(selected, `Updated limit for ${selected.name}`, (c) =>
          c.updateAgentSupervision(selected.id, { budgetLimitCents }).then((r) => r.agent),
        ).catch(() => undefined);
      }}
      onSavePolicy={(kind, approver) => {
        handleSavePolicy(selected, kind, approver).catch(() => undefined);
      }}
      onSavePersona={(persona) => {
        runAgentPatch(selected, `Updated ${selected.name}`, (c) => c.updateAgent(selected.id, { persona }).then((r) => r.agent)).catch(
          () => undefined,
        );
      }}
      onChangePrincipalKind={(principalKind) => {
        if ((selected.homeSpace ?? 1) === 1 && principalKind === "external_principal") {
          pushToast({ title: "Blocked in Personal Space", description: "Select a Shared or External Space.", tone: "danger" });
          return;
        }
        runAgentPatch(selected, `Updated ${selected.name}`, (c) =>
          c.updateAgent(selected.id, { principalKind }).then((r) => r.agent),
        ).catch(() => undefined);
      }}
      onSaveSupervision={(change: {
        reportsTo?: string | null;
        visibilityMode?: AgentVisibilityMode;
        escalationPolicy?: AgentEscalationPolicy;
      }) => {
        runAgentPatch(selected, `Updated ${selected.name}`, (c) =>
          c.updateAgentSupervision(selected.id, change).then((r) => r.agent),
        ).catch(() => undefined);
      }}
      onSupervisionAction={(action: AgentSupervisionAction) => {
        runAgentPatch(selected, `${selected.name}: ${action}`, (c) =>
          c.agentSupervisionAction(selected.id, { action }).then((r) => r.agent.agent),
        ).catch(() => undefined);
      }}
      onAddApprover={(name, webhookUrl) => {
        const id = teammateIdFor(name);
        if (!id) return;
        const payload: Approver = { id, name, webhookUrl: webhookUrl || null, link: true };
        const c = store.getState().getClient();
        if (!c || isPreview) setApprovers((prev) => [...prev, payload]);
        else {
          c.createApprover(payload)
            .then((created) => setApprovers((prev) => [...prev, created]))
            .catch(() => undefined);
        }
      }}
      onRemoveApprover={(id) => {
        const c = store.getState().getClient();
        if (!c || isPreview) setApprovers((prev) => prev.filter((a) => a.id !== id));
        else {
          c.deleteApprover(id)
            .then((next) => setApprovers(next))
            .catch(() => undefined);
        }
      }}
      onAddRequester={(label) => {
        const next: TrustedRequester[] = [...requesters, { requester: label, agent: selected.id, channel_kind: "app" }];
        setRequesters(next);
        const c = store.getState().getClient();
        if (c && !isPreview) {
          c.replaceTrustedRequesters({ requesters: next })
            .then((res) => setRequesters(res.requesters))
            .catch(() => undefined);
        }
      }}
      onRemoveRequester={(idx) => {
        const next = requesters.filter((_, i) => i !== idx);
        setRequesters(next);
        const c = store.getState().getClient();
        if (c && !isPreview) {
          c.replaceTrustedRequesters({ requesters: next }).catch(() => undefined);
        }
      }}
      onBrainSaved={(brain) => patchAgentLocal(selected.id, (a) => ({ ...a, brain }))}
      onDelete={() => {
        handleDelete(selected).catch(() => undefined);
      }}
    />
  ) : null;

  if (compact) {
    if (adding || selected) {
      return (
        <div className="flex flex-col gap-3">
          {!adding && selected && (
            <button
              type="button"
              className="self-start text-caption font-medium text-[var(--eh-text-muted)] hover:text-[var(--eh-text)]"
              onClick={() => setSelectedId(null)}
            >
              ← All teammates
            </button>
          )}
          {detailNode}
        </div>
      );
    }
    return listNode;
  }

  return (
    <div className="tm-grid">
      <div className="min-w-0">{listNode}</div>
      <div className="min-w-0">{detailNode}</div>
    </div>
  );
}
