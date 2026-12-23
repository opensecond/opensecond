import { useCallback, useEffect, useMemo, useState } from "react";
import { apiErrorCode } from "@/api/client.ts";
import type { Agent, AgentPrincipalKind, Approver, Policy, SpaceView, TrustedRequester } from "@/api/types.ts";
import { useToast } from "@/design-system/index.ts";
import "@/design-system/warm/warm.css";
import { PREVIEW_AGENTS, PREVIEW_AGENT_POLICIES, PREVIEW_APPROVERS, PREVIEW_TRUSTED_REQUESTERS } from "@/features/phase4PreviewData.ts";
import { loadComputePolicies, useCompute } from "@/features/providers/computeStore.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { NewTeammatePanel } from "./NewTeammatePanel.tsx";
import { openOrCreateAgentDm } from "./openAgentDm.ts";
import { SpaceTeammateList } from "./SpaceTeammateList.tsx";
import { TeammateProfilePanel, type TeammateProfileOps } from "./TeammateProfilePanel.tsx";
import {
  EXT_PERSONAL_MSG,
  PERSONAL_SPACE_ID,
  adjustTeammateContext,
  chiefOfStaffOf,
  groupAgentsBySpace,
  openChiefWithDraft,
  resolveAgentSpaceId,
  spaceNameOf,
  userSpaces,
} from "./spaceTeammates.ts";
import type { TeammateChatContext } from "./teammateChatContext.ts";
import { teammateIdFor } from "./teammatesModel.ts";
import "./teammates.css";

export interface TeammateWorkspaceProps {
  initialAgentId?: string;
  initialSpaceId?: number | null;
  layout?: "split" | "embedded";
  showSpacePills?: boolean;
  adding?: boolean;
  onAddingChange?: (adding: boolean) => void;
  onSummaryChange?: (summary: string) => void;
  /** Compact single-pane navigation inside a dialog (`TeamDrawer`). */
  compact?: boolean;
  /** Optional callback after opening chat or asking the Chief of Staff (closes drawer). */
  onCloseContainer?: () => void;
}

const PREVIEW_SPACES: readonly SpaceView[] = [
  { id: 1, name: "Personal", slug: "personal", kind: "personal", personal: true, createdAt: "" },
  { id: 2, name: "Northwind", slug: "northwind", kind: "external", personal: false, createdAt: "" },
];

/** Shared Space-native teammates master/detail workspace powering TeammatesPage, TeamDrawer, and SettingsAgentsPane. */
export function TeammateWorkspace({
  initialAgentId,
  initialSpaceId = null,
  layout = "embedded",
  showSpacePills = layout !== "split",
  adding: controlledAdding,
  onAddingChange,
  onSummaryChange,
  compact = false,
  onCloseContainer,
}: TeammateWorkspaceProps) {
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
  const live = useCallback(() => (isPreview ? null : store.getState().getClient()), [isPreview, store]);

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
  const [innerAdding, setInnerAdding] = useState(false);
  const adding = controlledAdding ?? innerAdding;
  const setAdding = onAddingChange ?? setInnerAdding;
  const [busy, setBusy] = useState(false);
  const [createError, setCreateError] = useState<string | null>(null);

  useEffect(() => {
    if (!isPreview && client && !spacesLoaded)
      store
        .getState()
        .refreshSpaces()
        .catch(() => undefined);
    loadComputePolicies(src);
  }, [client, isPreview, spacesLoaded, src, store]);

  useEffect(() => {
    const c = live();
    if (!c) return;
    Promise.all([c.listAgents(), c.listApprovers?.() ?? [], c.getTrustedRequesters?.() ?? { requesters: [] }])
      .then(([aList, appList, trRes]) => {
        setAgents(aList);
        setApprovers(appList);
        setRequesters(trRes.requesters);
        if (!compact && aList[0]) setSelectedId((cur) => (cur && aList.some((a) => a.id === cur) ? cur : aList[0]!.id));
      })
      .catch(() => undefined);
  }, [compact, live]);

  useEffect(() => {
    const c = live();
    if (!c || !selectedId || !c.getAgent) return undefined;
    const ctrl = new AbortController();
    c.getAgent(selectedId, ctrl.signal)
      .then((res) => setPoliciesByAgent((prev) => ({ ...prev, [selectedId]: res.policies ?? [] })))
      .catch(() => undefined);
    return () => ctrl.abort();
  }, [live, selectedId]);

  const chief = useMemo(() => chiefOfStaffOf(state, agents), [agents, state]);
  const groups = useMemo(() => groupAgentsBySpace(agents, spaces, rooms, selectedSpaceId), [agents, rooms, selectedSpaceId, spaces]);
  const allGroups = useMemo(() => groupAgentsBySpace(agents, spaces, rooms, null), [agents, rooms, spaces]);
  const summaryLabel = `${agents.length} across ${allGroups.length} ${allGroups.length === 1 ? "space" : "spaces"}`;
  useEffect(() => {
    onSummaryChange?.(summaryLabel);
  }, [onSummaryChange, summaryLabel]);

  const selected = selectedId ? (agents.find((a) => a.id === selectedId) ?? null) : null;
  const selectedRoom = selected ? rooms.find((r) => r.id === selected.room) : undefined;
  const selectedSpaceIdOfAgent = selected ? resolveAgentSpaceId(selected, rooms) : PERSONAL_SPACE_ID;
  const selectedSpaceName = spaceNameOf(selectedSpaceIdOfAgent, spaces);
  const selectedIsPersonal =
    selectedSpaceIdOfAgent === PERSONAL_SPACE_ID || spaces.find((s) => s.id === selectedSpaceIdOfAgent)?.personal === true;

  const patchLocal = (id: string, fn: (a: Agent) => Agent) => setAgents((prev) => prev.map((a) => (a.id === id ? fn(a) : a)));
  const runPatch = async (agent: Agent, title: string, fn: (c: NonNullable<typeof client>) => Promise<Agent>) => {
    const c = live();
    if (!c) {
      pushToast({ title, tone: "success" });
      return;
    }
    setBusy(true);
    try {
      const updated = await fn(c);
      patchLocal(agent.id, () => updated);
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
  const openAgentChat = (agent: Agent) => {
    openOrCreateAgentDm(store, agent)
      .then((res) => {
        const dmId = res?.dmRoomId ?? null;
        if (dmId != null) {
          patchLocal(agent.id, (a) => ({ ...a, dmRoomId: dmId, room: dmId }));
        }
        onCloseContainer?.();
      })
      .catch((err) => {
        pushToast({
          title: `Could not open chat with ${agent.name}`,
          description: err instanceof Error ? err.message : undefined,
          tone: "danger",
        });
      });
  };
  const askChief = (prompt: string, context?: TeammateChatContext) => openChiefWithDraft(store, chief, prompt, onCloseContainer, context);

  const createManual = async (input: {
    name: string;
    homeSpace: number;
    principalKind: AgentPrincipalKind;
    policyId?: string;
    persona: string | null;
  }) => {
    setCreateError(null);
    const id = teammateIdFor(input.name);
    if (!id) return;
    const c = live();
    if (!c) {
      const created: Agent = { ...input, id, principal: `agent:${id}`, room: 1, enabled: true, pendingApprovals: 0 };
      setAgents((prev) => [...prev, created]);
      setSelectedId(id);
      return setAdding(false);
    }
    setBusy(true);
    try {
      const { policyId, ...rest } = input;
      const res = await c.createAgent({
        ...rest,
        id,
        principal: `agent:${id}`,
        ...(policyId ? { brain: { policyId } } : {}),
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
          ? EXT_PERSONAL_MSG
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

  const split = layout === "split";
  const ops: TeammateProfileOps | null = selected
    ? {
        toggle: (enabled) => {
          patchLocal(selected.id, (a) => ({ ...a, enabled }));
          runPatch(selected, enabled ? `${selected.name} is active` : `${selected.name} paused`, (c) =>
            c.updateAgent(selected.id, { enabled }).then((r) => r.agent),
          ).catch(() => undefined);
        },
        msg: () => {
          openAgentChat(selected);
        },
        adjust: (prompt) => askChief(prompt, adjustTeammateContext(selected, selectedSpaceName)),
        history: () => {
          onCloseContainer?.();
          store.getState().navigate({ kind: "approvals", agentId: selected.id });
        },
        limit: (budgetLimitCents) => {
          runPatch(selected, `Updated limit for ${selected.name}`, (c) =>
            c.updateAgentSupervision(selected.id, { budgetLimitCents }).then((r) => r.agent),
          ).catch(() => undefined);
        },
        policy: (kind, approver) => {
          const cur = policiesByAgent[selected.id] ?? [];
          const next: Policy[] = [...cur.filter((p) => p.kind !== kind), { kind, approver, approvers: [approver] }];
          setPoliciesByAgent((prev) => ({ ...prev, [selected.id]: next }));
          const c = live();
          if (!c) return;
          c.replaceAgentPolicies(selected.id, { policies: next })
            .then((r) => setPoliciesByAgent((prev) => ({ ...prev, [selected.id]: r.policies ?? [] })))
            .catch((err) => {
              setPoliciesByAgent((prev) => ({ ...prev, [selected.id]: cur }));
              pushToast({ title: "Could not save rule", description: err instanceof Error ? err.message : undefined, tone: "danger" });
            });
        },
        persona: (persona) => {
          runPatch(selected, `Updated ${selected.name}`, (c) => c.updateAgent(selected.id, { persona }).then((r) => r.agent)).catch(
            () => undefined,
          );
        },
        kind: (principalKind) => {
          if ((selected.homeSpace ?? 1) === 1 && principalKind === "external_principal") {
            pushToast({ title: "Blocked in Personal Space", description: EXT_PERSONAL_MSG, tone: "danger" });
            return;
          }
          runPatch(selected, `Updated ${selected.name}`, (c) => c.updateAgent(selected.id, { principalKind }).then((r) => r.agent)).catch(
            () => undefined,
          );
        },
        sup: (change) => {
          runPatch(selected, `Updated ${selected.name}`, (c) => c.updateAgentSupervision(selected.id, change).then((r) => r.agent)).catch(
            () => undefined,
          );
        },
        supAct: (action) => {
          runPatch(selected, `${selected.name}: ${action}`, (c) =>
            c.agentSupervisionAction(selected.id, { action }).then((r) => r.agent.agent),
          ).catch(() => undefined);
        },
        addApp: (name, webhookUrl) => {
          const id = teammateIdFor(name);
          if (!id) return;
          const p: Approver = { id, name, webhookUrl: webhookUrl || null, link: true };
          const c = live();
          if (!c) setApprovers((x) => [...x, p]);
          else
            c.createApprover(p).then(
              (r) => setApprovers((x) => [...x, r]),
              () => undefined,
            );
        },
        rmApp: (id) => {
          const c = live();
          if (!c) setApprovers((x) => x.filter((a) => a.id !== id));
          else c.deleteApprover(id).then(setApprovers, () => undefined);
        },
        addReq: (label) => {
          const next: TrustedRequester[] = [...requesters, { requester: label, agent: selected.id, channel_kind: "app" }];
          setRequesters(next);
          live()
            ?.replaceTrustedRequesters({ requesters: next })
            .then(
              (r) => setRequesters(r.requesters),
              () => undefined,
            );
        },
        rmReq: (idx) => {
          const next = requesters.filter((_, i) => i !== idx);
          setRequesters(next);
          live()
            ?.replaceTrustedRequesters({ requesters: next })
            .catch(() => undefined);
        },
        brain: (brain) => patchLocal(selected.id, (a) => ({ ...a, brain })),
        del: () => {
          const prev = agents;
          const rest = agents.filter((a) => a.id !== selected.id);
          setAgents(rest);
          setSelectedId(compact ? null : (rest[0]?.id ?? null));
          const c = live();
          if (!c) {
            pushToast({ title: `Removed ${selected.name}`, tone: "info" });
            return;
          }
          c.deleteAgent(selected.id)
            .then(async (res) => {
              setAgents(res.agents);
              await store.getState().refreshRoomState();
              pushToast({ title: `Removed ${selected.name}`, tone: "info" });
            })
            .catch((err) => {
              setAgents(prev);
              setSelectedId(selected.id);
              pushToast({
                title: "Could not delete teammate",
                description: err instanceof Error ? err.message : undefined,
                tone: "danger",
              });
            });
        },
      }
    : null;

  const listNode = (
    <SpaceTeammateList
      groups={groups}
      spaces={spaces}
      rooms={rooms}
      selectedSpaceId={selectedSpaceId}
      selectedAgentId={adding ? null : (selected?.id ?? null)}
      chief={chief}
      layout={layout}
      showSpacePills={showSpacePills}
      onSelectSpace={setSelectedSpaceId}
      onSelectAgent={(id) => {
        setAdding(false);
        setSelectedId(id);
      }}
      onOpenChat={openChatRoom}
      onOpenAgentChat={openAgentChat}
      onNewTeammate={() => {
        setCreateError(null);
        setAdding(true);
      }}
      onAskChiefNew={split ? askChief : undefined}
    />
  );

  const detailNode = adding ? (
    <div className={split ? "w-full max-w-[480px]" : undefined}>
      <NewTeammatePanel
        chief={chief}
        spaces={spaces}
        defaultSpaceId={selectedSpaceId ?? activeSpaceId ?? PERSONAL_SPACE_ID}
        policies={compute.policies}
        busy={busy}
        error={createError}
        onAskChief={(prompt) =>
          askChief(prompt, { kind: "create", spaceName: spaceNameOf(selectedSpaceId ?? activeSpaceId ?? PERSONAL_SPACE_ID, spaces) })
        }
        onCreateManual={(input) => {
          createManual(input).catch(() => undefined);
        }}
        onImport={() => {
          onCloseContainer?.();
          store.getState().openTeammateImport();
        }}
        onClose={() => setAdding(false)}
      />
    </div>
  ) : selected && ops ? (
    <TeammateProfilePanel
      key={selected.id}
      agent={selected}
      allAgents={agents}
      room={selectedRoom}
      spaceName={selectedSpaceName}
      isPersonalSpace={selectedIsPersonal}
      bare={split}
      chief={chief}
      policies={policiesByAgent[selected.id] ?? []}
      approvers={approvers}
      requesters={requesters}
      spaces={spaces}
      busy={busy}
      ops={ops}
    />
  ) : null;

  if (compact) {
    if (adding || selected) {
      return (
        <div className="tm-w flex flex-col gap-3">
          {!adding && selected && (
            <button
              type="button"
              className="wk-xs wk-mt self-start font-medium hover:text-[var(--eh-text)]"
              onClick={() => setSelectedId(null)}
            >
              ← All teammates
            </button>
          )}
          {detailNode}
        </div>
      );
    }
    return <div className="tm-w">{listNode}</div>;
  }

  if (split) {
    return (
      <div className="tm-w tm-split">
        {listNode}
        <div className="tm-right">{detailNode}</div>
      </div>
    );
  }

  return (
    <div className="tm-w tm-grid">
      <div className="min-w-0">{listNode}</div>
      <div className="min-w-0">{detailNode}</div>
    </div>
  );
}
