// License: PolyForm-Noncommercial-1.0.0

import { Suspense, lazy, useMemo, useState, useSyncExternalStore, type ComponentType, type ReactNode } from "react";
import {
  CONTRIBUTION_POINT_COMPOSER_MENTION_PROVIDERS,
  CONTRIBUTION_POINT_ROOM_HEADER_EXTENSIONS,
  CONTRIBUTION_POINT_ROOM_INSPECTOR_PANELS,
  HOST_HTTP_TOKEN,
  HOST_MESSAGE_BLOCKS_TOKEN,
  HOST_NAVIGATION_TOKEN,
  type ClientKernel,
  type ClientPlugin,
  type ClientPluginContext,
  type ClientPluginManifest,
  type ComposerMentionItem,
  type ComposerMentionProviderContribution,
  type HostHttpClient,
  type RoomHeaderExtensionContribution,
  type RoomInspectorPanelContribution,
} from "@opensecond/client-kernel";
import type { DelegationGroupBlock, Live, RoomNotificationIcon } from "@opensecond/api-types";
import { createAgentsClient, type AgentsClient } from "@opensecond/ext-agents/api";
import {
  AddTeammateAsk,
  AgentInfoInspector,
  AgentRosterPopover,
  AgentsDesktopProvider,
  BotHatchedCard,
  BotIconMark,
  CastGroupTile,
  CastTile,
  DEFAULT_STARTER_PICKS,
  DelegationGroupCard,
  HatchBotDialog,
  ImportTeammateDialog,
  LivingHairBot,
  MentionAvatar,
  MultiAgentDock,
  STARTER_TEAMMATES,
  SecondOpinionCard,
  TeammateAvatar,
  TeammateWorkspace,
  TeammatesPage,
  W6TeammatesPrivacy,
  castRoleFor,
  chiefOfStaffOf,
  clearTeammateChatContext,
  getTeammateChatContext,
  humanRoleSummary,
  importStarterTeammates,
  newTeammatePrompt,
  openChiefWithDraft,
  openOrCreateAgentDm,
  resolveAgentSpaceId,
  roomRoster,
  rosterName,
  spaceAgents,
  type AgentsDesktopHost,
  type AgentsDesktopUiKit,
  type AgentsIconName,
  type AgentsLockBridge,
  type SecondOpinionBlock,
  type StarterId,
  type W6CastMember,
} from "@opensecond/ext-agents/desktop";
import "@opensecond/ext-agents/desktop/multiAgent.css";
import "@opensecond/ext-agents/desktop/teammates.css";
import { AGENTS_PLUGIN_ID, TEAMMATES_PAGE_ROUTE_ID } from "@opensecond/ext-agents/manifest";
import { createAgentsExtension } from "@opensecond/ext-agents/plugin";
import { createAgentsStore } from "@opensecond/ext-agents/store";
import type { StoreApi } from "zustand/vanilla";
import type { DesktopRoute } from "@/app/routes.ts";
import {
  Badge,
  Button,
  CircularProgressRing,
  Dialog,
  Drawer,
  DropdownMenu,
  EmptyState,
  Icon,
  IconButton,
  Input,
  Markdown,
  Popover,
  ProgressBar,
  SegmentedControl,
  Select,
  Switch,
  Tab,
  TabList,
  TabPanel,
  Tabs,
  Textarea,
  Tooltip,
  useTheme,
  useToast,
  type IconName,
  type MenuEntry,
} from "@/design-system/index.ts";
import { WarmButton, WarmDot, WarmLabel, WarmPage, WarmSelect, WarmSettingRow, WarmSwitch } from "@/design-system/warm/Warm.tsx";
import { openThreadInPane } from "@/features/chat/sidebar/openThread.ts";
import {
  clearRoomSidebarInspectAgent,
  openRoomSidebarGroupInfo,
  openRoomSidebarTab,
  setRoomSidebarOpen,
} from "@/features/chat/sidebar/roomSidebarStore.ts";
import { RoomIconBadge } from "@/features/notifications/RoomIconBadge.tsx";
import { W6_DEMO_CAST, W6_DEMO_DECISIONS } from "@/features/settings/w6/w6Demo.ts";
import { WarmPageHeader } from "@/features/shell/WarmPageHeader.tsx";
import { useLiveWorkInput } from "@/features/shell/liveAgentWork.ts";
import { MAIN_AGENT_ID, listSidebarRooms } from "@/features/shell/sidebarRooms.ts";
import { getDesktopBridge } from "@/platform/bridge.ts";
import { DESKTOP_STORE_TOKEN, getDesktopHostHttpForClient } from "@/plugins/kernel.ts";
import type { PluginRouteComponentProps } from "@/plugins/PluginRouteView.tsx";
import type { PluginSlotComponentProps } from "@/plugins/registry.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { loadQuietHours, saveQuietHours } from "@/state/quietHours.ts";
import type { WorkspaceState } from "@/state/workspaceStore/types.ts";
import { registerAgentsRuntime, type AgentsDesktopRuntime } from "./agentsRouteIds.ts";

const LazyAddExternalPeopleDialog = lazy(() =>
  import("@/features/shell/ChannelDialogs.tsx").then((m) => ({ default: m.AddExternalPeopleDialog })),
);

type DesktopSlotComponent = ComponentType<PluginSlotComponentProps>;
type DesktopRouteComponent = ComponentType<PluginRouteComponentProps>;

function resolveKernelHttp(kernel: ClientKernel): HostHttpClient | null {
  const store = kernel.getService(DESKTOP_STORE_TOKEN);
  if (store) {
    const ws = store.getState();
    if (ws.connectionMode === "preview") return null;
    const client = ws.getClient();
    if (client) return getDesktopHostHttpForClient(client);
  }
  return kernel.getService(HOST_HTTP_TOKEN) ?? null;
}

const DESKTOP_AGENTS_UI_KIT: AgentsDesktopUiKit = {
  Badge: ({ tone, variant, className, children }) => (
    <Badge tone={tone} variant={variant} className={className}>
      {children}
    </Badge>
  ),
  Button: ({ variant, size, disabled, loading, iconLeft, onClick, style, className, "data-testid": testId, children }) => (
    <Button
      variant={
        variant === "yes"
          ? "primary"
          : variant === "outline" || variant === "subtle" || variant === "link"
            ? "secondary"
            : variant === "danger-outline"
              ? "danger"
              : variant
      }
      size={size}
      disabled={disabled}
      loading={loading}
      iconLeft={iconLeft}
      onClick={onClick}
      style={style}
      className={className}
      data-testid={testId}
    >
      {children}
    </Button>
  ),
  IconButton: ({ size, variant, icon, "aria-label": ariaLabel, disabled, onClick, className }) => (
    <IconButton
      size={size}
      variant={variant}
      icon={icon}
      aria-label={ariaLabel}
      disabled={disabled}
      onClick={onClick}
      className={className}
    />
  ),
  Icon: ({ name, className, "aria-hidden": ariaHidden }) => (
    <Icon name={name as IconName} className={className} aria-hidden={ariaHidden === "false" ? false : Boolean(ariaHidden)} />
  ),
  Input: Input as AgentsDesktopUiKit["Input"],
  Textarea: ({ label, value, onChange, placeholder, rows, "aria-label": ariaLabel, "data-testid": testId, className }) => (
    <Textarea
      label={label}
      value={value}
      onChange={onChange}
      placeholder={placeholder}
      rows={rows}
      aria-label={ariaLabel}
      data-testid={testId}
      className={className}
    />
  ),
  Select: ({ label, value, onChange, options, disabled, className }) => (
    <Select label={label} value={value} onChange={onChange} options={options} disabled={disabled} className={className} />
  ),
  Switch: ({ checked, onCheckedChange, label, disabled, className, "aria-label": ariaLabel, "data-testid": testId }) => (
    <Switch
      checked={checked}
      onCheckedChange={onCheckedChange}
      label={label}
      disabled={disabled}
      className={className}
      aria-label={ariaLabel}
      data-testid={testId}
    />
  ),
  SegmentedControl: ({ options, value, onChange, size, fullWidth, "aria-label": ariaLabel, className }) => (
    <SegmentedControl
      options={options}
      value={value}
      onChange={onChange}
      size={size}
      fullWidth={fullWidth}
      aria-label={ariaLabel}
      className={className}
    />
  ),
  Tabs: ({ value, onValueChange, children, className }) => (
    <Tabs value={value} onValueChange={onValueChange} className={className}>
      {children}
    </Tabs>
  ),
  TabList: ({ "aria-label": ariaLabel, children, className }) => (
    <TabList aria-label={ariaLabel} className={className}>
      {children}
    </TabList>
  ),
  Tab: ({ value, children, disabled, className }) => (
    <Tab value={value} disabled={disabled} className={className}>
      {children}
    </Tab>
  ),
  TabPanel: ({ value, children, className }) => (
    <TabPanel value={value} className={className}>
      {children}
    </TabPanel>
  ),
  Dialog: ({ open, onOpenChange, size, title, description, footer, "data-testid": testId, children }) => (
    <Dialog
      open={open}
      onOpenChange={onOpenChange}
      size={size}
      title={title}
      description={description}
      footer={footer}
      data-testid={testId}
    >
      {children}
    </Dialog>
  ),
  Drawer: ({ open, onOpenChange, title, subtitle, widthPx, footer, children }) => (
    <Drawer open={open} onOpenChange={onOpenChange} title={title} subtitle={subtitle} widthPx={widthPx} footer={footer}>
      {children}
    </Drawer>
  ),
  Popover: ({ align, side, className, triggerClassName, trigger, children }) => (
    <Popover
      align={align === "end" ? "end" : "start"}
      side={side === "top" ? "top" : "bottom"}
      className={className}
      triggerClassName={triggerClassName}
      trigger={({ toggle, "aria-expanded": ariaExpanded, "aria-controls": ariaControls }) =>
        trigger({ toggle, "aria-expanded": ariaExpanded, "aria-controls": ariaControls })
      }
    >
      {(close) => children(close)}
    </Popover>
  ),
  DropdownMenu: ({ align, "aria-label": ariaLabel, items, trigger }) => {
    const mapped: MenuEntry[] = items.map((item) =>
      item.kind === "label"
        ? { kind: "label", id: item.id, label: item.label }
        : { id: item.id, label: item.label, icon: item.icon, onSelect: item.onSelect },
    );
    return (
      <DropdownMenu
        align={align}
        aria-label={ariaLabel}
        items={mapped}
        trigger={({ toggle, "aria-expanded": ariaExpanded }) => trigger({ toggle, "aria-expanded": ariaExpanded, "aria-controls": "" })}
      />
    );
  },
  EmptyState: ({ icon, title, description, action, className }) => (
    <EmptyState icon={icon} title={title} description={description} action={action} className={className} />
  ),
  Tooltip: ({ content, side, delayMs, children }) => (
    <Tooltip content={content} side={side === "left" ? "top" : side} delayMs={delayMs}>
      {children}
    </Tooltip>
  ),
  ProgressBar: ({ value, className }) => <ProgressBar value={value} className={className} />,
  CircularProgressRing: ({ done, total, state = "running", size }) => (
    <CircularProgressRing done={done} total={total} state={state} size={size} />
  ),
  Markdown: ({ source, className }) => <Markdown source={source} className={className} />,
  WarmPage: ({ testId, look, className, children }) => (
    <WarmPage testId={testId} look={look} className={className}>
      {children}
    </WarmPage>
  ),
  WarmPageHeader: ({ icon, title, subtitle, actions }) => (
    <WarmPageHeader icon={icon as AgentsIconName as IconName | undefined} title={title} subtitle={subtitle} actions={actions} />
  ),
  WarmButton: ({ tone, size, icon, style, onClick, "data-testid": testId, className, children }) => (
    <WarmButton tone={tone} size={size} icon={icon} style={style} onClick={onClick} data-testid={testId} className={className}>
      {children}
    </WarmButton>
  ),
  WarmLabel: ({ className, children }) => <WarmLabel className={className}>{children}</WarmLabel>,
  WarmSettingRow: ({ lead, title, detail, control }) => <WarmSettingRow lead={lead} title={title} detail={detail} control={control} />,
  WarmSelect: ({ label, value, disabled, onChange, options }) => (
    <WarmSelect label={label} value={value} disabled={disabled} onChange={onChange} options={options} />
  ),
  WarmSwitch: ({ checked, disabled, onChange, label, testId }) => (
    <WarmSwitch checked={checked} disabled={disabled} onChange={onChange} label={label} testId={testId} />
  ),
  WarmDot: ({ tone, ring }) => <WarmDot tone={tone === "quiet" ? "faint" : tone} ring={ring} />,
  RoomIconBadge: ({ icon, roomName, roomKey, size }) => (
    <RoomIconBadge icon={icon as RoomNotificationIcon | null | undefined} roomName={roomName} roomKey={roomKey} size={size} />
  ),
};

function createLockBridgeAdapter(): AgentsLockBridge {
  const lock = getDesktopBridge().lock;
  return {
    getStatus: () => lock.getStatus(),
    updatePrefs: (patch) => lock.updatePrefs(patch),
    onChange: (listener) => lock.onChange(listener),
  };
}

/** Reactive Provider wrapping any `@opensecond/ext-agents/desktop` surface with Desktop's live store & UI kit. */
function DesktopAgentsHostProvider({
  kernel,
  onNavigate,
  children,
}: {
  kernel: ClientKernel;
  onNavigate?: (route: DesktopRoute) => void;
  children: ReactNode;
}) {
  const store = useWorkspaceStoreApi();
  const { scheme, reducedMotion } = useTheme();
  const { pushToast } = useToast();
  const state = useWorkspace((s) => s.state);
  const spaces = useWorkspace((s) => s.spaces);
  const activeSpaceId = useWorkspace((s) => s.activeSpaceId);
  const activeRoom = useWorkspace((s) => s.activeRoom);
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const client = useWorkspace((s) => s.getClient());
  const liveState = useWorkspace((s) => s.liveState);
  const liveTurn = useWorkspace((s) => s.liveTurn);
  const roomNotifs = useWorkspace((s) => s.roomNotificationsByRoom);
  const liveWorkInput = useLiveWorkInput();
  const lockBridge = useMemo(() => createLockBridgeAdapter(), []);

  const preview = connectionMode === "preview" || !client;
  const api = useMemo<AgentsClient | null>(() => {
    if (preview) return null;
    const http = client ? getDesktopHostHttpForClient(client) : resolveKernelHttp(kernel);
    if (!http) return null;
    const base = createAgentsClient(http);
    const hasTransport = Boolean(client && typeof client === "object" && "transport" in client && client.transport);
    if (!client || hasTransport) return base;
    return {
      ...base,
      ...(typeof client.listAgents === "function" ? { list: (query, signal) => client.listAgents(query, signal) } : {}),
      ...(typeof client.getAgent === "function" ? { get: (id, signal) => client.getAgent(id, signal) } : {}),
      ...(typeof client.updateAgentSupervision === "function"
        ? { updateSupervision: (id, change) => client.updateAgentSupervision(id, change) }
        : {}),
      ...(typeof client.agentSupervisionAction === "function"
        ? { supervisionAction: (id, request) => client.agentSupervisionAction(id, request) }
        : {}),
      ...(typeof client.createAgent === "function" ? { create: (request) => client.createAgent(request) } : {}),
      ...(typeof client.updateAgent === "function" ? { update: (id, change) => client.updateAgent(id, change) } : {}),
      ...(typeof client.deleteAgent === "function" ? { delete: (id) => client.deleteAgent(id) } : {}),
      ...(typeof client.openAgentDm === "function" ? { openDm: (id, request) => client.openAgentDm(id, request) } : {}),
      ...(typeof client.getAgentInfo === "function" ? { getInfo: (id, signal) => client.getAgentInfo(id, signal) } : {}),
      ...(typeof client.updateAgentInfo === "function" ? { updateInfo: (id, req) => client.updateAgentInfo(id, req) } : {}),
      ...(typeof client.addAgentToGroup === "function" ? { addToGroup: (id, req) => client.addAgentToGroup(id, req) } : {}),
      ...(typeof client.listThreadDelegations === "function"
        ? { listDelegations: (threadId, signal) => client.listThreadDelegations(threadId, signal) }
        : {}),
      ...(typeof client.cancelThreadDelegation === "function"
        ? { cancelDelegation: (threadId, req) => client.cancelThreadDelegation(threadId, req) }
        : {}),
    };
  }, [client, kernel, preview]);

  const liveAgentsByRoom = useMemo(() => {
    const out: Record<number, Map<string, Live>> = {};
    for (const r of state?.rooms ?? []) {
      if (!r.working || r.working.length === 0) continue;
      const map = new Map<string, Live>();
      for (const agentId of r.working) {
        map.set(agentId, { turn: 0, doing: "Working", text: "" });
      }
      out[r.id] = map;
    }
    for (const [rawRoomId, lanes] of Object.entries(liveState.lanes)) {
      const roomId = Number(rawRoomId);
      if (!Number.isFinite(roomId) || !lanes) continue;
      const map = new Map(out[roomId] ?? []);
      for (const [key, turn] of Object.entries(lanes)) {
        if (turn) map.set(key, turn);
      }
      if (map.size > 0) out[roomId] = map;
    }
    if (liveTurn && state?.room != null) {
      const existing = new Map(out[state.room] ?? []);
      existing.set(liveTurn.agentId ?? MAIN_AGENT_ID, liveTurn);
      out[state.room] = existing;
    }
    return out;
  }, [liveState.lanes, liveTurn, state?.room, state?.rooms]);

  const roomIconsByRoom = useMemo(() => {
    const out: Record<number, RoomNotificationIcon | undefined> = {};
    for (const r of state?.rooms ?? []) {
      const icon = (roomNotifs[r.id] ?? r.notifications)?.icon;
      if (icon) out[r.id] = icon;
    }
    return out;
  }, [roomNotifs, state?.rooms]);

  const host = useMemo<AgentsDesktopHost>(
    () => ({
      api,
      preview,
      scheme,
      reducedMotion,
      state,
      agents: state?.agents,
      rooms: state?.rooms,
      spaces,
      activeSpaceId,
      activeRoomId: activeRoom,
      running: Boolean(liveTurn || state?.busy),
      liveWorkInput,
      liveAgentsByRoom,
      roomIconsByRoom,
      lockBridge,
      loadQuietHours,
      saveQuietHours,
      openRoom: (roomId) => {
        if (onNavigate) onNavigate({ kind: "room", roomId });
        else store.getState().selectRoom(roomId);
      },
      openThread: (target) => {
        if (target.kind === "task") openThreadInPane(store, { kind: "task", taskId: target.taskId, roomId: target.roomId });
        else if (target.kind === "session")
          openThreadInPane(store, { kind: "session", sessionId: target.sessionId, roomId: target.roomId });
        else openThreadInPane(store, { kind: "threadRoom", threadRoomId: target.threadRoomId, hostRoomId: target.hostRoomId });
      },
      openTeammates: () => {
        const nav = kernel.getService(HOST_NAVIGATION_TOKEN);
        if (nav) nav.openRoute(TEAMMATES_PAGE_ROUTE_ID);
        else store.getState().navigate({ kind: "extension", routeId: TEAMMATES_PAGE_ROUTE_ID });
      },
      openSettings: (pane) => {
        const nav = kernel.getService(HOST_NAVIGATION_TOKEN);
        if (nav) nav.openSettings(pane ? { pane } : {});
        else store.getState().navigate({ kind: "settings" });
      },
      openApprovals: (agentId) => store.getState().navigate({ kind: "approvals", ...(agentId ? { agentId } : {}) }),
      openConnections: () => {
        if (onNavigate) onNavigate({ kind: "connections" });
        else store.getState().navigate({ kind: "connections" });
      },
      openTeammateImport: (code) => store.getState().openTeammateImport(code ?? ""),
      openGroupInfo: (roomId) => openRoomSidebarGroupInfo(roomId),
      openRoomSidebarTab: (roomId, tab) => {
        if (tab === "threads" || tab === "context" || tab === "team" || tab === "info") {
          openRoomSidebarTab(roomId, tab);
        }
      },
      closeRoomSidebar: () => setRoomSidebarOpen(false),
      setDraft: (roomId, text) => store.getState().setDraft(roomId, text),
      sendPrompt: async (roomId, text) => {
        await store.getState().sendPrompt(roomId, text);
      },
      refreshRoomState: (roomId) => store.getState().refreshRoomState(roomId),
      refreshSpaces: async () => {
        await store.getState().refreshSpaces();
      },
      getThread: client?.getThread ? (threadId, signal) => client.getThread(threadId, signal) : undefined,
      updateGroupMember: client?.updateGroupMember
        ? (roomId, agentId, patch) => client.updateGroupMember(roomId, agentId, patch)
        : undefined,
      setRoomRoster: async (roomId, roster) => {
        store.setState((s) => ({
          state: s.state
            ? {
                ...s.state,
                rooms: (s.state.rooms ?? []).map((r) =>
                  r.id === roomId
                    ? {
                        ...r,
                        agents: roster.map((entry) => ({
                          agent: entry.agent,
                          mode: entry.mode ?? "active",
                          lanePolicy: entry.lanePolicy ?? "per_channel",
                          role: entry.role ?? "member",
                        })),
                      }
                    : r,
                ),
              }
            : s.state,
        }));
        if (!preview && client?.setRoomRoster) {
          await client.setRoomRoster(roomId, { agents: [...roster] });
        }
      },
      inviteRoomGuest: client?.inviteRoomGuest
        ? async (roomId, guest) => {
            await client.inviteRoomGuest(roomId, guest);
          }
        : undefined,
      removeExternalFromRoom: client?.transport
        ? async (roomId, externalId) => {
            await client.transport?.del(`rooms/${encodeURIComponent(String(roomId))}/externals/${encodeURIComponent(String(externalId))}`);
          }
        : undefined,
      renderInviteOutsideDialog: ({ open, onOpenChange, roomId }) =>
        open ? (
          <Suspense fallback={null}>
            <LazyAddExternalPeopleDialog open={open} onOpenChange={onOpenChange} roomId={roomId} />
          </Suspense>
        ) : null,
      toast: (input) => pushToast(input),
      confirm: (message) => (typeof window !== "undefined" ? window.confirm(message) : true),
    }),
    [
      activeRoom,
      activeSpaceId,
      api,
      client,
      kernel,
      liveAgentsByRoom,
      liveTurn,
      liveWorkInput,
      lockBridge,
      onNavigate,
      preview,
      pushToast,
      reducedMotion,
      roomIconsByRoom,
      scheme,
      spaces,
      state,
      store,
    ],
  );

  return (
    <AgentsDesktopProvider host={host} ui={DESKTOP_AGENTS_UI_KIT}>
      {children}
    </AgentsDesktopProvider>
  );
}

/** Room header roster popover extension registered via `roomHeaderExtensions`. */
function DesktopRoomRosterHeaderExtension({
  kernel,
  roomId,
  mainRoomId,
  threadOpen,
}: {
  kernel: ClientKernel;
  roomId: number;
  mainRoomId: number;
  threadOpen: boolean;
}) {
  const state = useWorkspace((s) => s.state);
  const agents = useMemo(() => state?.agents ?? [], [state?.agents]);
  const room = state?.rooms?.find((r) => r.id === roomId);
  const isDirectDm = agents.some((a) => a.id !== MAIN_AGENT_ID && (a.dmRoomId ?? a.room) === roomId);

  const teammates = useMemo(() => {
    if (isDirectDm) return [];
    const ids =
      roomId === mainRoomId
        ? agents.filter((a) => a.id !== MAIN_AGENT_ID && a.enabled).map((a) => a.id)
        : (room?.agents ?? []).map((a) => a.agent).filter((id) => id !== MAIN_AGENT_ID);
    return ids.map((id) => {
      const agent = agents.find((a) => a.id === id);
      const named = room?.agents?.find((a) => a.agent === id)?.name;
      const name = agent?.name ?? named ?? id;
      return { id, name, role: castRoleFor({ id, name }) };
    });
  }, [agents, isDirectDm, mainRoomId, room?.agents, roomId]);

  const isChannel = roomId !== mainRoomId && !isDirectDm && (state?.rooms ?? []).some((r) => r.id === roomId);
  const stackFaces = useMemo(
    () => (teammates.length > 0 || !isChannel ? teammates : [{ id: MAIN_AGENT_ID, name: "Lead", role: "lead" as const }]),
    [isChannel, teammates],
  );

  if (threadOpen || stackFaces.length === 0) return null;

  const subtitle = !isDirectDm && teammates.length > 0 ? `${teammates.length} ${teammates.length === 1 ? "teammate" : "teammates"}` : null;

  return (
    <DesktopAgentsHostProvider kernel={kernel}>
      {subtitle && (
        <>
          <span aria-hidden="true" className="text-row text-[var(--eh-text-faint)]">
            ·
          </span>
          <span data-testid="workspace-header-subtitle" className="truncate text-row text-[var(--eh-text-faint)]">
            {subtitle}
          </span>
        </>
      )}
      <AgentRosterPopover
        roomId={roomId}
        onShowRoutines={() => openRoomSidebarTab(roomId, roomId === mainRoomId ? "context" : "team")}
        renderTrigger={({ toggle, aria, working, label }) => (
          <button
            type="button"
            data-testid="room-roster-pill"
            data-working={working ? "true" : undefined}
            aria-label={label}
            title={stackFaces.map((t) => t.name).join(", ")}
            onClick={toggle}
            {...aria}
            className="ml-0.5 flex shrink-0 items-center rounded-[8px] focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--eh-focus-ring)]"
          >
            <span data-testid="header-cast-stack" className="flex">
              {stackFaces.slice(0, 5).map((t) => (
                <span key={t.id} className="-mr-[5px] block rounded-[9px] shadow-[0_0_0_2px_var(--eh-bg)]">
                  <CastTile role={t.role} size={24} radius={7} />
                </span>
              ))}
            </span>
            {working && (
              <span
                aria-hidden="true"
                data-testid="room-roster-pill-working"
                className="eh-working-dot ml-2.5 h-1.5 w-1.5 shrink-0 rounded-full bg-[var(--eh-success)]"
              />
            )}
          </button>
        )}
      />
    </DesktopAgentsHostProvider>
  );
}

/** Room inspector panel registered via `roomInspectorPanels` rendering `AgentInfoInspector`. */
function DesktopAgentInfoPanel({
  kernel,
  roomId,
  agentId,
  canReturnToGroup,
}: {
  kernel: ClientKernel;
  roomId: number;
  agentId: string;
  canReturnToGroup: boolean;
}) {
  return (
    <DesktopAgentsHostProvider kernel={kernel}>
      <AgentInfoInspector
        roomId={roomId}
        agentId={agentId}
        canReturnToGroup={canReturnToGroup}
        onBackToGroup={() => clearRoomSidebarInspectAgent(roomId)}
      />
    </DesktopAgentsHostProvider>
  );
}

function DesktopTeammatePrivacySection({ kernel, demo }: { kernel: ClientKernel; demo: boolean }) {
  const agents = useWorkspace((s) => s.state?.agents);
  const cast = useMemo<readonly W6CastMember[]>(() => {
    if (demo) return W6_DEMO_CAST;
    return (agents ?? []).map((a) => ({
      id: a.id,
      role: castRoleFor(a),
      name: a.name,
      what: a.id === MAIN_AGENT_ID ? "Lead assistant" : "Teammate",
    }));
  }, [agents, demo]);

  return (
    <DesktopAgentsHostProvider kernel={kernel}>
      <W6TeammatesPrivacy decisions={demo ? W6_DEMO_DECISIONS : null} cast={cast} demo={demo} />
    </DesktopAgentsHostProvider>
  );
}

function buildAgentsRuntime(kernel: ClientKernel): AgentsDesktopRuntime {
  const getStore = (): StoreApi<WorkspaceState> | undefined => kernel.getService(DESKTOP_STORE_TOKEN);

  const chatCtxListeners = new Set<() => void>();
  const notifyChatCtx = () => {
    for (const fn of [...chatCtxListeners]) fn();
  };

  return {
    CastTile: (props) => <CastTile {...props} />,
    CastGroupTile: (props) => <CastGroupTile {...props} />,
    TeammateAvatar: (props) => <TeammateAvatar {...props} />,
    BotIconMark: (props) => <BotIconMark {...props} />,
    LivingHairBot: ({ name = "Assistant", ...rest }) => <LivingHairBot name={name} {...rest} />,
    MentionAvatar: (props) => <MentionAvatar {...props} />,
    MultiAgentDock: ({ roomName }) => (
      <DesktopAgentsHostProvider kernel={kernel}>
        <MultiAgentDock roomName={roomName} />
      </DesktopAgentsHostProvider>
    ),
    ImportTeammateDialog: ({ initialCode, onClose }) => (
      <DesktopAgentsHostProvider kernel={kernel}>
        <ImportTeammateDialog open initialCode={initialCode} onClose={onClose} />
      </DesktopAgentsHostProvider>
    ),
    HatchBotDialog: ({ open, onOpenChange, roomId, onNavigate }) => (
      <DesktopAgentsHostProvider kernel={kernel} onNavigate={onNavigate}>
        <HatchBotDialog open={open} onOpenChange={onOpenChange} roomId={roomId} />
      </DesktopAgentsHostProvider>
    ),
    AddTeammateAsk: (props) => (
      <DesktopAgentsHostProvider kernel={kernel}>
        <AddTeammateAsk {...props} />
      </DesktopAgentsHostProvider>
    ),
    TeammateWorkspace: ({ compact, initialAgentId, initialSpaceId, showSpacePills, onCloseContainer }) => (
      <DesktopAgentsHostProvider kernel={kernel}>
        <TeammateWorkspace
          compact={compact}
          initialAgentId={initialAgentId}
          initialSpaceId={initialSpaceId}
          showSpacePills={showSpacePills}
          onCloseContainer={onCloseContainer}
        />
      </DesktopAgentsHostProvider>
    ),
    W6TeammatesPrivacy: ({ demo }) => <DesktopTeammatePrivacySection kernel={kernel} demo={demo} />,
    renderHostShell: (children) => <DesktopAgentsHostProvider kernel={kernel}>{children}</DesktopAgentsHostProvider>,
    getTeammateChatContext: (roomId) => getTeammateChatContext(roomId),
    clearTeammateChatContext: (roomId) => {
      clearTeammateChatContext(roomId);
      notifyChatCtx();
    },
    subscribeTeammateChatContext: (listener) => {
      chatCtxListeners.add(listener);
      return () => chatCtxListeners.delete(listener);
    },
    openOrCreateAgentDm: async (agent) => {
      const store = getStore();
      if (!store) return null;
      const ws = store.getState();
      const http = resolveKernelHttp(kernel);
      const api = http ? createAgentsClient(http) : null;
      const res = await openOrCreateAgentDm(
        {
          preview: ws.connectionMode === "preview" || !api,
          openDm: api ? (id, request) => api.openDm(id, request) : undefined,
          openRoom: (roomId: number) => ws.selectRoom(roomId),
          refreshRoomState: (roomId?: number) => ws.refreshRoomState(roomId),
        },
        agent,
      );
      return res?.dmRoomId ?? null;
    },
    openChiefWithNewTeammateDraft: (spaceName) => {
      const store = getStore();
      if (!store) return;
      const ws = store.getState();
      const chief = chiefOfStaffOf(ws.state, ws.state?.agents ?? []);
      openChiefWithDraft(
        {
          getState: () => ({
            setDraft: (roomId: number, text: string) => ws.setDraft(roomId, text),
            selectRoom: (roomId: number) => ws.selectRoom(roomId),
          }),
        },
        chief,
        newTeammatePrompt(spaceName),
      );
      notifyChatCtx();
    },
    humanRoleSummary: (agent, spaceName) => humanRoleSummary(agent, spaceName),
    resolveAgentSpaceId: (agent, rooms) => resolveAgentSpaceId(agent, rooms),
    starterTeammates: STARTER_TEAMMATES,
    defaultStarterPicks: DEFAULT_STARTER_PICKS,
    importStarterTeammates: async (picks) => {
      const http = resolveKernelHttp(kernel);
      if (!http) return { failed: [] };
      const api = createAgentsClient(http);
      const res = await importStarterTeammates(
        {
          importTeammate: (slug) => api.importTeammate(slug),
          updateBriefingsConfig: (config) => http.post("/api/plugins/briefings/config", config),
        },
        picks as readonly StarterId[],
      );
      return { failed: res.failed };
    },
  };
}

/**
 * Instantiates the full Desktop `ClientPlugin` for `@opensecond/ext-agents` once lazily activated.
 * Registers Teammates page route, sidebar & settings slots, composer mention provider,
 * room header roster extension, room inspector AgentInfo panel, message blocks (`delegation_group`,
 * `second_opinion`, `bot_hatched`), and the rich avatar/dialog runtime.
 */
export function createAgentsDesktopPlugin(kernel: ClientKernel, manifest: ClientPluginManifest): ClientPlugin {
  const agentsStore = createAgentsStore(() => resolveKernelHttp(kernel) ?? undefined);

  const TeammatesRoute: DesktopRouteComponent = () => (
    <DesktopAgentsHostProvider kernel={kernel}>
      <TeammatesPage />
    </DesktopAgentsHostProvider>
  );

  const SidebarSlot: DesktopSlotComponent = () => {
    const store = useWorkspaceStoreApi();
    const route = useWorkspace((s) => s.route);
    const active = route.kind === "extension" && route.routeId === TEAMMATES_PAGE_ROUTE_ID;
    const count = useWorkspace((s) => s.state?.agents?.length ?? 0);
    return (
      <div data-testid="agents-sidebar-slot" className="flex flex-col gap-0.5">
        <button
          type="button"
          data-testid="agents-sidebar-open-teammates"
          aria-current={active ? "page" : undefined}
          onClick={() => store.getState().navigate({ kind: "extension", routeId: TEAMMATES_PAGE_ROUTE_ID })}
          className="flex h-8 w-full items-center gap-2 rounded-[10px] px-2.5 text-meta font-medium text-[var(--eh-text-muted)] transition-colors hover:bg-[var(--eh-nav-hover)] hover:text-[var(--eh-text)]"
        >
          <Icon name="users" className="h-4 w-4 shrink-0" aria-hidden="true" />
          <span className="min-w-0 flex-1 truncate text-left">Teammates</span>
          {count > 0 && <span className="text-caption tabular-nums text-[var(--eh-text-faint)]">{count}</span>}
        </button>
      </div>
    );
  };

  const SettingsPanelSlot: DesktopSlotComponent = () => {
    const store = useWorkspaceStoreApi();
    const count = useWorkspace((s) => s.state?.agents?.length ?? 0);
    const [openWorkspace, setOpenWorkspace] = useState(false);
    return (
      <div data-testid="agents-settings-panel" className="flex flex-col gap-3">
        <div className="flex flex-wrap items-center justify-between gap-3 rounded-[var(--eh-radius-lg)] border border-[var(--eh-border)] bg-[var(--eh-card-bg)] px-4 py-3.5">
          <div className="min-w-0 flex-1">
            <div className="text-list font-semibold text-[var(--eh-text)]">Bots &amp; Teammates</div>
            <p className="mt-0.5 text-caption text-[var(--eh-text-muted)]">
              {count} configured {count === 1 ? "teammate" : "teammates"} · @mentions, roster, policies, and approvals
            </p>
          </div>
          <div className="flex flex-wrap items-center gap-2">
            <Button
              size="sm"
              variant="secondary"
              data-testid="agents-settings-open-teammates"
              onClick={() => store.getState().navigate({ kind: "extension", routeId: TEAMMATES_PAGE_ROUTE_ID })}
            >
              Open Teammates
            </Button>
            <Button
              size="sm"
              variant="secondary"
              data-testid="agents-settings-import"
              onClick={() => store.getState().openTeammateImport()}
            >
              Import
            </Button>
            <Button size="sm" variant="ghost" onClick={() => setOpenWorkspace((v) => !v)}>
              {openWorkspace ? "Hide roster" : "Manage inline"}
            </Button>
          </div>
        </div>
        {openWorkspace && (
          <DesktopAgentsHostProvider kernel={kernel}>
            <TeammateWorkspace showSpacePills />
          </DesktopAgentsHostProvider>
        )}
      </div>
    );
  };

  interface ComposerMentionContext {
    readonly roomId: number | null;
  }

  const mentionProvider: ComposerMentionProviderContribution<ComposerMentionContext, ReactNode> = {
    id: "agents-mentions",
    trigger: "@",
    priority: 80,
    matches: (ctx) => ctx.roomId !== null,
    getItems: (ctx, query) => {
      const store = kernel.getService(DESKTOP_STORE_TOKEN);
      const state = store?.getState().state;
      if (!state || ctx.roomId === null) return [];
      const mainRoomId = listSidebarRooms(state.rooms ?? [], state.agents).mainRoom?.id ?? 1;
      const room = state.rooms?.find((r) => r.id === ctx.roomId);
      const agents = spaceAgents(state, mainRoomId);
      const roster = roomRoster(room);
      const q = query.trim().toLowerCase();
      const match = (s: string) => !q || s.toLowerCase().includes(q);
      const out: ComposerMentionItem[] = [];
      const seen = new Set<string>();
      for (const r of roster) {
        const label = rosterName(r, agents);
        if (seen.has(r.agent) || (!match(label) && !match(r.agent))) continue;
        seen.add(r.agent);
        out.push({ id: r.agent, label, handle: r.agent, subtitle: "In room", meta: { outside: false } });
      }
      for (const a of agents) {
        if (seen.has(a.id) || (!match(a.name) && !match(a.id))) continue;
        seen.add(a.id);
        out.push({ id: a.id, label: a.name, handle: a.id, subtitle: "Add to room", meta: { outside: true } });
      }
      return out;
    },
  };

  interface RoomHeaderExtContext {
    readonly roomId: number;
    readonly mainRoomId: number;
    readonly threadOpen: boolean;
  }

  const roomHeaderExt: RoomHeaderExtensionContribution<RoomHeaderExtContext, ReactNode> = {
    id: "agents-roster",
    priority: 80,
    matches: (ctx) => !ctx.threadOpen,
    render: (ctx) => (
      <DesktopRoomRosterHeaderExtension kernel={kernel} roomId={ctx.roomId} mainRoomId={ctx.mainRoomId} threadOpen={ctx.threadOpen} />
    ),
  };

  interface RoomInspectorPanelContext {
    readonly roomId: number;
    readonly agentId: string | null;
    readonly isDirectDm: boolean;
    readonly canReturnToGroup: boolean;
  }

  const roomInspectorPanel: RoomInspectorPanelContribution<RoomInspectorPanelContext, ReactNode> = {
    id: "agents-info",
    title: "Agent info",
    priority: 80,
    matches: (ctx) => Boolean(ctx.agentId),
    render: (ctx) =>
      ctx.agentId ? (
        <DesktopAgentInfoPanel kernel={kernel} roomId={ctx.roomId} agentId={ctx.agentId} canReturnToGroup={ctx.canReturnToGroup} />
      ) : null,
  };

  const base = createAgentsExtension<DesktopSlotComponent, DesktopRouteComponent>(
    {
      ...manifest,
    },
    {
      store: agentsStore,
      getHttp: () => resolveKernelHttp(kernel) ?? undefined,
      routeLoaders: {
        [TEAMMATES_PAGE_ROUTE_ID]: () => Promise.resolve({ default: TeammatesRoute }),
      },
      slots: [
        { slotId: "agents-sidebar", loader: () => Promise.resolve({ default: SidebarSlot }) },
        { slotId: "agents-settings", loader: () => Promise.resolve({ default: SettingsPanelSlot }) },
      ],
    },
  );

  const runtime = buildAgentsRuntime(kernel);

  return {
    manifest,
    hooks: base.hooks,
    setup(ctx: ClientPluginContext) {
      base.setup?.(ctx);

      ctx.addDisposable(registerAgentsRuntime(runtime));
      ctx.addDisposable(
        ctx.registerContribution(
          CONTRIBUTION_POINT_COMPOSER_MENTION_PROVIDERS,
          mentionProvider.id,
          mentionProvider,
          mentionProvider.priority,
        ),
      );
      ctx.addDisposable(
        ctx.registerContribution(CONTRIBUTION_POINT_ROOM_HEADER_EXTENSIONS, roomHeaderExt.id, roomHeaderExt, roomHeaderExt.priority),
      );
      ctx.addDisposable(
        ctx.registerContribution(
          CONTRIBUTION_POINT_ROOM_INSPECTOR_PANELS,
          roomInspectorPanel.id,
          roomInspectorPanel,
          roomInspectorPanel.priority,
        ),
      );

      const messageBlocks = ctx.getService(HOST_MESSAGE_BLOCKS_TOKEN);
      if (messageBlocks) {
        ctx.addDisposable(
          messageBlocks.register(
            "delegation_group",
            (rawBlock, renderCtx) => {
              if (!kernel.isPluginEnabled(AGENTS_PLUGIN_ID)) return null;
              const block = rawBlock as { payload: unknown };
              const rc = renderCtx as { roomId?: number; index?: number } | undefined;
              return (
                <DesktopAgentsHostProvider key={`delegation_group-${rc?.index ?? 0}`} kernel={kernel}>
                  <DelegationGroupCard block={block.payload as DelegationGroupBlock} roomId={rc?.roomId ?? 1} />
                </DesktopAgentsHostProvider>
              );
            },
            AGENTS_PLUGIN_ID,
          ),
        );
        ctx.addDisposable(
          messageBlocks.register(
            "second_opinion",
            (rawBlock, renderCtx) => {
              if (!kernel.isPluginEnabled(AGENTS_PLUGIN_ID)) return null;
              const block = rawBlock as { payload: unknown };
              const rc = renderCtx as { roomId?: number; index?: number } | undefined;
              return (
                <DesktopAgentsHostProvider key={`second_opinion-${rc?.index ?? 0}`} kernel={kernel}>
                  <SecondOpinionCard block={block.payload as SecondOpinionBlock} roomId={rc?.roomId ?? 1} />
                </DesktopAgentsHostProvider>
              );
            },
            AGENTS_PLUGIN_ID,
          ),
        );
        ctx.addDisposable(
          messageBlocks.register(
            "bot_hatched",
            (rawBlock, renderCtx) => {
              if (!kernel.isPluginEnabled(AGENTS_PLUGIN_ID)) return null;
              const block = rawBlock as { payload: unknown };
              const rc = renderCtx as
                { index?: number; onNavigate?: (route: { kind: "room"; roomId: number } | { kind: "connections" }) => void } | undefined;
              return (
                <DesktopAgentsHostProvider key={`bot_hatched-${rc?.index ?? 0}`} kernel={kernel}>
                  <BotHatchedCard
                    payload={block.payload}
                    onOpenRoom={(roomId) => rc?.onNavigate?.({ kind: "room", roomId })}
                    onOpenConnections={() => rc?.onNavigate?.({ kind: "connections" })}
                  />
                </DesktopAgentsHostProvider>
              );
            },
            AGENTS_PLUGIN_ID,
          ),
        );
      }
    },
  };
}

/** Reactive helper re-exported for tests validating `useSyncExternalStore` integration. */
export function useAgentsStoreSnapshot(store: ReturnType<typeof createAgentsStore>) {
  return useSyncExternalStore(
    (listener) => store.subscribe(listener),
    () => store.getSnapshot(),
    () => store.getSnapshot(),
  );
}
