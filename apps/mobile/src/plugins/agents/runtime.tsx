import type { ClientKernel } from "@opensecond/client-kernel";
import type { HostHttpClient } from "@opensecond/client-kernel/host";
import type { AgentRow, DelegationGroupBlock, MessageBlock, PickerPage, SpaceComputeView } from "@opensecond/api-types";
import { createAgentsClient, type AgentsClient } from "@opensecond/ext-agents/api";
import type { ThinkingPhase } from "@opensecond/ext-agents/icons";
import {
  AGENTS_MOBILE_ROUTE_IDS,
  AgentConfigSheet,
  AgentDetailScreen,
  AgentInfoScreen,
  AgentThinkingScreen,
  AgentsMobileHostProvider,
  AgentsScreen,
  DelegationGroupCard,
  HatchBotSheet,
  ImportTeammateScreen,
  LivingHairBot,
  MentionList,
  parseBotHatchedBlock,
  type AgentsMobileHost,
  type AgentsMobileNavigation,
  type AgentsMobileRouteId,
  type AgentsMobileUiKit,
  type BotHatchedBlockData,
  type MentionCandidate,
} from "@opensecond/ext-agents/mobile";
import { useQueryClient } from "@tanstack/react-query";
import * as Clipboard from "expo-clipboard";
import * as Haptics from "expo-haptics";
import { createElement, useCallback, useMemo, type ComponentType, type ReactNode } from "react";
import * as RN from "react-native";
import { useReducedMotion } from "react-native-reanimated";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import Svg, { Circle, ClipPath, Defs, Ellipse, G, LinearGradient, Path, RadialGradient, Rect, Stop } from "react-native-svg";
import { BrandLogo } from "@/features/apps/logos/AppLogoTile";
import type { BrandId } from "@/features/apps/logos/brandMarks";
import { FloatingPage } from "@/features/settings/FloatingPage";
import { inBackground } from "@/log";
import { api, prefsStore, syncEngine } from "@/services";
import { useOpenSecondState, useProviders } from "@/state/queries";
import { queryKeys } from "@/state/query";
import { spaceKeys, useShareProviderToSpace, useSpaces } from "@/state/spaces";
import { minTap, useTheme, type CastRole } from "@/theme";
import * as UI from "@/ui";
import { IconTile, SettingsCard, SettingsRow, SettingsSwitch } from "@/ui/SettingsCard";
import { createMobileHostHttp, mobileKernel } from "../kernel";
import { HOST_HTTP_TOKEN, HOST_UI_TOKEN } from "../tokens";

function createAgentsHostClient(kernel: ClientKernel = mobileKernel): AgentsClient {
  const hostHttp: HostHttpClient = kernel.getService(HOST_HTTP_TOKEN) ?? createMobileHostHttp(api.http);
  return createAgentsClient(hostHttp);
}

/** Builds a complete `AgentsMobileUiKit` wired to Mobile React Native, SVG, theme, and Core UI primitives. */
export function useAgentsMobileUiKit(): AgentsMobileUiKit {
  const { scheme, colors, warm, spacing, radius, type } = useTheme();
  const useSafeAreaInsetsHook = useSafeAreaInsets;
  const useWindowDimensionsHook = RN.useWindowDimensions;
  const useReducedMotionHook = () => useReducedMotion() === true;

  return useMemo<AgentsMobileUiKit>(
    () => ({
      theme: {
        scheme,
        colors: {
          background: colors.background,
          surface: colors.surface,
          surfaceL1: colors.surfaceL1,
          surfaceL2: colors.surfaceL2,
          surfaceL3: colors.surfaceL3,
          surfaceRaised: colors.surfaceRaised,
          controlFill: colors.controlFill,
          border: colors.border,
          borderDefault: colors.borderDefault,
          borderLight: colors.borderLight,
          borderHeavy: colors.borderHeavy,
          text: colors.text,
          textSecondary: colors.textSecondary,
          textTertiary: colors.textTertiary,
          brand: colors.brand,
          onBrand: colors.onBrand,
          accent: colors.accent,
          accentSoft: colors.accentSoft,
          bubbleMine: colors.bubbleMine,
          working: colors.working,
          done: colors.done,
          warning: colors.warning,
          danger: colors.danger,
          statusSuccess: colors.statusSuccess,
          statusInfo: colors.statusInfo,
          statusWarning: colors.statusWarning,
          statusWarningBg: colors.statusWarningBg,
          statusWarningText: colors.statusWarningText,
          statusError: colors.statusError,
          statusErrorBg: colors.statusErrorBg,
          statusErrorText: colors.statusErrorText,
          agentHue1: colors.agentHue1,
          agentHue2: colors.agentHue2,
          agentHue3: colors.agentHue3,
          agentHue4: colors.agentHue4,
          agentHue5: colors.agentHue5,
          agentHue6: colors.agentHue6,
        },
        warm: {
          paper: warm.paper,
          sun: warm.sun,
          sunPressed: warm.sunPressed,
          sunInk: warm.sunInk,
          sunFill: warm.sunFill,
          sunLine: warm.sunLine,
          waitingInk: warm.waitingInk,
          okDot: warm.okDot,
          work: warm.work,
          glassEdge: warm.glassEdge,
          cast: warm.cast,
        },
        spacing,
        radii: radius,
        radius,
        typography: {
          titleSize: type.title.fontSize,
          headlineSize: type.headline.fontSize,
          bodySize: type.body.fontSize,
          footnoteSize: type.footnote.fontSize,
          captionSize: type.caption.fontSize,
        },
        minTap,
        hairlineWidth: RN.StyleSheet.hairlineWidth,
      },
      View: RN.View as unknown as AgentsMobileUiKit["View"],
      Text: UI.Text as unknown as AgentsMobileUiKit["Text"],
      Pressable: RN.Pressable as unknown as AgentsMobileUiKit["Pressable"],
      TextInput: RN.TextInput as unknown as AgentsMobileUiKit["TextInput"],
      ScrollView: RN.ScrollView as unknown as AgentsMobileUiKit["ScrollView"],
      FlatList: RN.FlatList as unknown as AgentsMobileUiKit["FlatList"],
      Switch: RN.Switch as unknown as AgentsMobileUiKit["Switch"],
      ActivityIndicator: RN.ActivityIndicator as unknown as AgentsMobileUiKit["ActivityIndicator"],
      Modal: RN.Modal as unknown as AgentsMobileUiKit["Modal"],
      Icon: UI.Icon as unknown as AgentsMobileUiKit["Icon"],
      EmptyState: UI.EmptyState as unknown as AgentsMobileUiKit["EmptyState"],
      Card: UI.Card as unknown as AgentsMobileUiKit["Card"],
      Button: UI.Button as unknown as AgentsMobileUiKit["Button"],
      Badge: ({ testID, label, tone, style }) =>
        createElement(
          RN.View,
          { testID, style: style as RN.StyleProp<RN.ViewStyle> },
          createElement(UI.Chip, {
            label,
            tone: (tone === "warning" ? "needsYou" : tone === "success" ? "done" : tone === "danger" ? "danger" : "neutral") as UI.ChipTone,
          }),
        ),
      Sheet: UI.Sheet as unknown as AgentsMobileUiKit["Sheet"],
      ErrorState: UI.ErrorState as unknown as AgentsMobileUiKit["ErrorState"],
      Loading: UI.Loading as unknown as AgentsMobileUiKit["Loading"],
      Section: ({ title, subtitle, count, children }) =>
        createElement(
          UI.Section as ComponentType<{ title?: string; subtitle?: string; count?: number; children?: ReactNode }>,
          { title, subtitle, count },
          children ?? null,
        ),
      ListRow: UI.ListRow as unknown as AgentsMobileUiKit["ListRow"],
      Chip: UI.Chip as unknown as AgentsMobileUiKit["Chip"],
      PickChip: UI.PickChip as unknown as AgentsMobileUiKit["PickChip"],
      TextField: UI.TextField as unknown as AgentsMobileUiKit["TextField"],
      Toggle: UI.Toggle as unknown as AgentsMobileUiKit["Toggle"],
      Segmented: UI.Segmented as unknown as AgentsMobileUiKit["Segmented"],
      ProgressBar: UI.ProgressBar as unknown as AgentsMobileUiKit["ProgressBar"],
      SettingsCard: SettingsCard as unknown as AgentsMobileUiKit["SettingsCard"],
      SettingsRow: SettingsRow as unknown as AgentsMobileUiKit["SettingsRow"],
      SettingsSwitch: SettingsSwitch as unknown as AgentsMobileUiKit["SettingsSwitch"],
      IconTile: IconTile as unknown as AgentsMobileUiKit["IconTile"],
      GlassCircle: UI.GlassCircle as unknown as AgentsMobileUiKit["GlassCircle"],
      GlassPill: UI.GlassPill as unknown as AgentsMobileUiKit["GlassPill"],
      FloatingPage: FloatingPage as unknown as AgentsMobileUiKit["FloatingPage"],
      EditorialHeading: UI.EditorialHeading as unknown as AgentsMobileUiKit["EditorialHeading"],
      WarmGlow: UI.WarmGlow as unknown as AgentsMobileUiKit["WarmGlow"],
      CastLineup: UI.CastLineup as unknown as AgentsMobileUiKit["CastLineup"],
      BrandLogo: ({ brand, size = 20, ink }) => createElement(BrandLogo, { brand: brand as BrandId, size, ink: ink ?? colors.text }),
      Svg: Svg as unknown as AgentsMobileUiKit["Svg"],
      G: G as unknown as AgentsMobileUiKit["G"],
      Path: Path as unknown as AgentsMobileUiKit["Path"],
      Circle: Circle as unknown as AgentsMobileUiKit["Circle"],
      Ellipse: Ellipse as unknown as AgentsMobileUiKit["Ellipse"],
      Defs: Defs as unknown as AgentsMobileUiKit["Defs"],
      LinearGradient: LinearGradient as unknown as AgentsMobileUiKit["LinearGradient"],
      RadialGradient: RadialGradient as unknown as AgentsMobileUiKit["RadialGradient"],
      Stop: Stop as unknown as AgentsMobileUiKit["Stop"],
      ClipPath: ClipPath as unknown as AgentsMobileUiKit["ClipPath"],
      Rect: Rect as unknown as AgentsMobileUiKit["Rect"],
      useSafeAreaInsets: useSafeAreaInsetsHook,
      useWindowDimensions: useWindowDimensionsHook,
      useReducedMotion: useReducedMotionHook,
      usePullRefresh: UI.usePullRefresh as unknown as AgentsMobileUiKit["usePullRefresh"],
    }),
    [scheme, colors, warm, spacing, radius, type, useSafeAreaInsetsHook, useWindowDimensionsHook],
  );
}

type NavLike = {
  navigate?: (name: string, params?: Record<string, unknown>) => void;
  goBack?: () => void;
  canGoBack?: () => boolean;
};

function createAgentsNavigation(navigation: unknown): AgentsMobileNavigation {
  const nav = (navigation ?? null) as NavLike | null;
  const navigate = (routeId: string, params?: Readonly<Record<string, unknown>>) => {
    if (params === undefined) nav?.navigate?.(routeId);
    else nav?.navigate?.(routeId, { ...params });
  };
  const goBack = () => {
    if (typeof nav?.canGoBack === "function" && !nav.canGoBack()) {
      nav?.navigate?.("Tabs", { screen: "Home" });
      return;
    }
    nav?.goBack?.();
  };
  return {
    navigate,
    goBack,
    openRoom(roomId, options) {
      prefsStore.getState().setRoom(roomId);
      navigate("Chat", {
        room: roomId,
        ...(options?.draft ? { draft: options.draft } : {}),
        ...(options?.teammateContext ? { teammateContext: options.teammateContext } : {}),
        ...(options?.draft || options?.teammateContext ? { autoFocus: true } : {}),
      });
    },
    openAgentDetail(params) {
      navigate(AGENTS_MOBILE_ROUTE_IDS.agentDetail, params);
    },
    openAgentInfo(params) {
      navigate(AGENTS_MOBILE_ROUTE_IDS.agentInfo, params);
    },
    openAgentThinking(params) {
      navigate(AGENTS_MOBILE_ROUTE_IDS.agentThinking, params);
    },
    openImportTeammate(params) {
      navigate(AGENTS_MOBILE_ROUTE_IDS.importTeammate, params);
    },
    openApprovals(params) {
      navigate("Approvals", params);
    },
    openProviders() {
      navigate("Providers");
    },
    openProviderDetail(params) {
      navigate("ProviderDetail", params);
    },
    openAddProvider() {
      navigate("AddProvider");
    },
  };
}

/** Builds the live `AgentsMobileHost` bridge backed by `@opensecond/ext-agents/api` + Mobile core services. */
export function useAgentsMobileHost(
  options: {
    readonly navigation?: unknown;
    readonly kernel?: ClientKernel;
  } = {},
): AgentsMobileHost {
  const kernel = options.kernel ?? mobileKernel;
  const ui = useAgentsMobileUiKit();
  const stateQuery = useOpenSecondState();
  const spacesQuery = useSpaces();
  const providersQuery = useProviders();
  const shareProviderMutation = useShareProviderToSpace();
  const queryClient = useQueryClient();

  const hostHttp: HostHttpClient = useMemo(() => kernel.getService(HOST_HTTP_TOKEN) ?? createMobileHostHttp(api.http), [kernel]);
  const client = useMemo(() => createAgentsClient(hostHttp), [hostHttp]);
  const navigation = useMemo(() => createAgentsNavigation(options.navigation), [options.navigation]);
  const hostUi = useMemo(() => kernel.getService(HOST_UI_TOKEN), [kernel]);

  const refreshState = useCallback(async () => {
    await Promise.all([
      queryClient.invalidateQueries({ queryKey: queryKeys.allStates }),
      queryClient.invalidateQueries({ queryKey: queryKeys.agents }),
      queryClient.invalidateQueries({ queryKey: spaceKeys.spaces }),
      queryClient.invalidateQueries({ queryKey: queryKeys.providers }),
    ]);
  }, [queryClient]);

  const fetchAgents = useCallback(async () => {
    const list = await client.list();
    const sid = syncEngine?.getActiveServerId?.();
    if (sid) syncEngine.ingestAgents(sid, list);
    return list;
  }, [client]);

  const fetchAgent = useCallback((id: string) => client.get(id), [client]);

  const fetchAgentInfo = useCallback(
    async (id: string) => {
      const info = await client.getInfo(id);
      const sid = syncEngine?.getActiveServerId?.();
      if (sid) syncEngine.ingestAgentInfo(sid, info);
      return info;
    },
    [client],
  );

  const fetchAgentBrain = useCallback((id: string) => client.getBrainOrNull(id), [client]);

  const fetchPickerInstances = useCallback(async (roomId: number) => {
    const page = await api.http.get<PickerPage>(`/api/rooms/${roomId}/picker`).catch(() => null);
    return page?.instances ?? [];
  }, []);

  const fetchProviders = useCallback(async () => {
    const page = await api.providers.list();
    return page.instances ?? [];
  }, []);

  const fetchSpaceCompute = useCallback(async (spaceId: number): Promise<SpaceComputeView | null> => {
    return api.spaces.compute(spaceId).catch(() => null);
  }, []);

  const updateGroupMemberMode = useCallback(
    async (roomId: number, agentId: string, mode: Parameters<NonNullable<AgentsMobileHost["updateGroupMemberMode"]>>[2]) => {
      await api.scopes.updateMember(roomId, agentId, { mode });
      await refreshState();
    },
    [refreshState],
  );

  const shareProviderToSpace = useCallback(
    async (input: Parameters<NonNullable<AgentsMobileHost["shareProviderToSpace"]>>[0]) => {
      return shareProviderMutation.mutateAsync({
        device: input.device,
        instanceId: input.instanceId,
        targetSpaceId: input.targetSpaceId,
        currentSpaces: input.currentSpaces,
        spaceCompute: input.spaceCompute,
      });
    },
    [shareProviderMutation],
  );

  const confirm = useCallback<NonNullable<AgentsMobileHost["confirm"]>>(
    async (request) => {
      if (hostUi) {
        return hostUi.confirm({
          title: request.title,
          message: request.message,
          confirmLabel: request.confirmLabel,
          cancelLabel: request.cancelLabel,
          destructive: request.destructive,
        });
      }
      return new Promise<boolean>((resolve) => {
        RN.Alert.alert(
          request.title,
          request.message,
          [
            { text: request.cancelLabel ?? "Cancel", style: "cancel", onPress: () => resolve(false) },
            {
              text: request.confirmLabel ?? "Confirm",
              style: request.destructive ? "destructive" : "default",
              onPress: () => resolve(true),
            },
          ],
          { cancelable: true, onDismiss: () => resolve(false) },
        );
      });
    },
    [hostUi],
  );

  const alert = useCallback<NonNullable<AgentsMobileHost["alert"]>>((title, message) => {
    RN.Alert.alert(title, message);
  }, []);

  const haptic = useCallback<NonNullable<AgentsMobileHost["haptic"]>>((kind) => {
    if (RN.Platform.OS !== "ios" && RN.Platform.OS !== "android") return;
    if (kind === "success") {
      inBackground(Haptics.notificationAsync(Haptics.NotificationFeedbackType.Success), "AgentsHost: haptic");
    } else if (kind === "impact") {
      inBackground(Haptics.impactAsync(Haptics.ImpactFeedbackStyle.Light), "AgentsHost: haptic");
    } else {
      inBackground(Haptics.selectionAsync(), "AgentsHost: haptic");
    }
  }, []);

  const readClipboard = useCallback(async () => {
    try {
      const value = await Clipboard.getStringAsync();
      return value || null;
    } catch {
      return null;
    }
  }, []);

  return useMemo<AgentsMobileHost>(
    () => ({
      ui,
      client,
      http: hostHttp,
      state: stateQuery.data ?? null,
      spaces: spacesQuery.data?.spaces ?? [],
      rooms: stateQuery.data?.rooms ?? [],
      providers: providersQuery.data?.instances ?? [],
      refreshState,
      fetchAgents,
      fetchAgent,
      fetchAgentInfo,
      fetchAgentBrain,
      fetchPickerInstances,
      fetchProviders,
      fetchSpaceCompute,
      updateGroupMemberMode,
      shareProviderToSpace,
      navigation,
      confirm,
      alert,
      haptic,
      readClipboard,
    }),
    [
      ui,
      client,
      hostHttp,
      stateQuery.data,
      spacesQuery.data?.spaces,
      providersQuery.data?.instances,
      refreshState,
      fetchAgents,
      fetchAgent,
      fetchAgentInfo,
      fetchAgentBrain,
      fetchPickerInstances,
      fetchProviders,
      fetchSpaceCompute,
      updateGroupMemberMode,
      shareProviderToSpace,
      navigation,
      confirm,
      alert,
      haptic,
      readClipboard,
    ],
  );
}

/** Dynamic route host mounted by `PluginRouteScreen` for all 5 Agents Mobile routes. */
export function AgentsRouteHost({
  routeId,
  params,
  navigation,
  kernel,
}: {
  readonly routeId: AgentsMobileRouteId;
  readonly params?: Readonly<Record<string, unknown>>;
  readonly navigation?: unknown;
  readonly kernel?: ClientKernel;
}) {
  const host = useAgentsMobileHost({ navigation, kernel });
  const id = typeof params?.id === "string" ? params.id : "";
  const name = typeof params?.name === "string" ? params.name : undefined;
  const room = typeof params?.room === "number" ? params.room : undefined;
  const slug = typeof params?.slug === "string" ? params.slug : undefined;

  let screen: ReactNode = null;
  switch (routeId) {
    case AGENTS_MOBILE_ROUTE_IDS.agents:
      screen = createElement(AgentsScreen, { host });
      break;
    case AGENTS_MOBILE_ROUTE_IDS.agentDetail:
      screen = createElement(AgentDetailScreen, { id, name, host });
      break;
    case AGENTS_MOBILE_ROUTE_IDS.agentInfo:
      screen = createElement(AgentInfoScreen, { id, name, room, host });
      break;
    case AGENTS_MOBILE_ROUTE_IDS.agentThinking:
      screen = createElement(AgentThinkingScreen, { id, name, room, host });
      break;
    case AGENTS_MOBILE_ROUTE_IDS.importTeammate:
      screen = createElement(ImportTeammateScreen, { slug, host });
      break;
  }
  return <AgentsMobileHostProvider host={host}>{screen}</AgentsMobileHostProvider>;
}

/** Settings panel slot view rendered when the `agents` extension is enabled. */
export function AgentsSettingsSlotView({ context }: { readonly context?: Readonly<Record<string, unknown>> }) {
  const nav = context?.navigation as NavLike | undefined;
  return createElement(SettingsRow, {
    icon: "people-outline",
    title: "Teammates & Approvals",
    subtitle: "Manage AI teammates, roles, budgets, and approval policies",
    onPress: () => nav?.navigate?.(AGENTS_MOBILE_ROUTE_IDS.agents),
  });
}

/** Lazy host wrapper for `@opensecond/ext-agents/mobile`'s `AgentConfigSheet`. */
export function AgentsConfigSheetHost({
  visible,
  agentId,
  agentName,
  room,
  onClose,
  onOpenDetails,
  navigation,
}: {
  readonly visible: boolean;
  readonly agentId: string;
  readonly agentName: string;
  readonly room: number;
  readonly onClose: () => void;
  readonly onOpenDetails?: (agent: { id: string; name: string }) => void;
  readonly navigation?: unknown;
}) {
  const host = useAgentsMobileHost({ navigation });
  return (
    <AgentsMobileHostProvider host={host}>
      <AgentConfigSheet
        visible={visible}
        agentId={agentId}
        agentName={agentName}
        room={room}
        onClose={onClose}
        onOpenDetails={onOpenDetails}
        host={host}
      />
    </AgentsMobileHostProvider>
  );
}

/** Lazy host wrapper for `@opensecond/ext-agents/mobile`'s `HatchBotSheet`. */
export function AgentsHatchBotSheetHost({
  visible,
  onClose,
  spaceId,
  roomId,
  onConnect,
  onOpenChat,
  onLater,
  navigation,
}: {
  readonly visible: boolean;
  readonly onClose: () => void;
  readonly spaceId?: number;
  readonly roomId?: number;
  readonly onConnect?: (bot: BotHatchedBlockData) => void;
  readonly onOpenChat?: (bot: BotHatchedBlockData) => void;
  readonly onLater?: (bot: BotHatchedBlockData) => void;
  readonly navigation?: unknown;
}) {
  const host = useAgentsMobileHost({ navigation });
  return (
    <AgentsMobileHostProvider host={host}>
      <HatchBotSheet
        visible={visible}
        onClose={onClose}
        spaceId={spaceId}
        roomId={roomId}
        onConnect={onConnect}
        onOpenChat={onOpenChat}
        onLater={onLater}
        host={host}
      />
    </AgentsMobileHostProvider>
  );
}

/** Lazy host wrapper for `@opensecond/ext-agents/mobile`'s `MentionList`. */
export function AgentsMentionListHost({
  items,
  onPick,
  onInviteOutside,
  onNewBot,
}: {
  readonly items: readonly MentionCandidate[];
  readonly onPick: (candidate: MentionCandidate) => void;
  readonly onInviteOutside?: () => void;
  readonly onNewBot?: () => void;
}) {
  const ui = useAgentsMobileUiKit();
  return createElement(MentionList, { items, onPick, onInviteOutside, onNewBot, ui });
}

/** Lazy host wrapper for `@opensecond/ext-agents/mobile`'s `LivingHairBot`. */
export function AgentsLivingHairBotHost({
  role,
  name,
  size,
  orbSize,
  index,
  phase,
  paused,
  still,
  showAura,
  testID,
}: {
  readonly role: CastRole;
  readonly name: string;
  readonly size?: number;
  readonly orbSize?: number;
  readonly index?: number;
  readonly phase?: ThinkingPhase;
  readonly paused?: boolean;
  readonly still?: boolean;
  readonly showAura?: boolean;
  readonly testID?: string;
}) {
  const ui = useAgentsMobileUiKit();
  return createElement(LivingHairBot, { role, name, size, orbSize, index, phase, paused, still, showAura, testID, ui });
}

/** Lazy host wrapper for `@opensecond/ext-agents/mobile`'s `DelegationGroupCard` via `HOST_MESSAGE_BLOCKS_TOKEN`. */
export function AgentsDelegationBlockHost({
  block,
  context,
}: {
  readonly block: unknown;
  readonly context?: Readonly<Record<string, unknown>>;
}) {
  const ui = useAgentsMobileUiKit();
  const payload =
    block && typeof block === "object" && "payload" in block
      ? ((block as MessageBlock).payload as DelegationGroupBlock)
      : (block as DelegationGroupBlock);
  if (!payload || typeof payload !== "object") return null;
  const agents = Array.isArray(context?.agents) ? (context.agents as readonly AgentRow[]) : undefined;
  const onOpenThread = typeof context?.onOpenThread === "function" ? (context.onOpenThread as (room: number) => void) : undefined;
  const onCancelGroup =
    typeof context?.onCancelDelegation === "function"
      ? (context.onCancelDelegation as (parentThreadId: number) => void | Promise<void>)
      : undefined;
  return createElement(DelegationGroupCard, { block: payload, agents, onOpenThread, onCancelGroup, ui });
}

/** Lazy host wrapper for `bot_hatched` message blocks when the `agents` extension is enabled. */
export function AgentsBotHatchedBlockHost({
  block,
  context,
}: {
  readonly block: unknown;
  readonly context?: Readonly<Record<string, unknown>>;
}) {
  const parsed = parseBotHatchedBlock(block);
  const { colors, radius, spacing } = useTheme();
  if (!parsed) return null;
  const onOpenChat =
    typeof context?.onOpenHatchedBotChat === "function" ? (context.onOpenHatchedBotChat as (b: BotHatchedBlockData) => void) : undefined;
  const onConnect =
    typeof context?.onConnectHatchedBot === "function" ? (context.onConnectHatchedBot as (b: BotHatchedBlockData) => void) : undefined;
  return createElement(
    RN.View,
    {
      testID: `mobile-bot-hatched-block-${parsed.agentId}`,
      style: {
        backgroundColor: colors.surface,
        borderColor: colors.borderDefault ?? colors.border,
        borderWidth: 1,
        borderRadius: radius.md,
        padding: spacing.md,
        gap: spacing.xs,
      },
    },
    createElement(UI.Text, { variant: "callout", weight: "600" }, parsed.name),
    parsed.purpose ? createElement(UI.Text, { variant: "footnote", tone: "secondary" }, parsed.purpose) : null,
    createElement(
      RN.View,
      { style: { flexDirection: "row", gap: spacing.sm, marginTop: spacing.xs } },
      onOpenChat ? createElement(UI.Button, { label: "Open chat", onPress: () => onOpenChat(parsed) }) : null,
      onConnect && parsed.suggestedConnector
        ? createElement(UI.Button, {
            label: `Connect ${parsed.suggestedConnector}`,
            variant: "secondary",
            onPress: () => onConnect(parsed),
          })
        : null,
    ),
  );
}

/** Helper to open an agent's DM room using `@opensecond/ext-agents/api` when the `agents` extension is active. */
export async function openAgentDmViaPlugin(agentId: string, request?: Parameters<AgentsClient["openDm"]>[1]) {
  return createAgentsHostClient().openDm(agentId, request);
}

/** Helper to fetch configured agents via `@opensecond/ext-agents/api`. */
export async function listAgentsViaPlugin(signal?: AbortSignal) {
  return createAgentsHostClient().list(undefined, signal);
}
