import type { ClientKernel } from "@opensecond/client-kernel";
import type { HostHttpClient, HostNavigation } from "@opensecond/client-kernel/host";
import type { ChatMsg, DecisionCardBlock, OpenSecondState, RoomRow } from "@opensecond/api-types";
import {
  BranchSheet,
  GoalDetailScreen,
  GoalsScreen,
  IssueDetailScreen,
  IssueQuickChips,
  IssuesBoardScreen,
  IssuesBoardView,
  NeedsYouScreen,
  OlderIssuesScreen,
  ProjectDetailScreen,
  ProjectsScreen,
  ProposalCards,
  TASKS_MOBILE_ROUTE_IDS,
  TaskDetailScreen,
  TasksMobileHostProvider,
  TasksScreen,
  ThreadUpdateRow,
  TrackIssueSheet,
  WeeklyReportScreen,
  agentWork,
  issueQuickChips,
  isIssuesChannel,
  renderTasksMobileMessageBlock,
  summarizeRoomAgentWork,
  type TasksMobileHostBridge,
  type TasksMobileRouteId,
  type TasksMobileUiKit,
} from "@opensecond/ext-tasks/mobile";
import type { TasksMessageBlockKind } from "@opensecond/ext-tasks/model";
import { useQueryClient } from "@tanstack/react-query";
import * as Haptics from "expo-haptics";
import { createElement, useCallback, useMemo, useState, type ReactNode } from "react";
import * as RN from "react-native";
import { inBackground } from "@/log";
import { actionsStore, activeServerId, api, chatStore, prefsStore, syncQueueStore, tasksMirror } from "@/services";
import { selectActionGone } from "@/state/actions";
import { useActions, usePrefs } from "@/state/hooks";
import { runOptimisticDecisionResponse } from "@/state/optimisticMutations";
import { useOpenSecondState } from "@/state/queries";
import { queryKeys } from "@/state/query";
import * as UI from "@/ui";
import { SettingsRow } from "@/ui/SettingsCard";
import { createMobileHostUi } from "../hostUi";
import { createMobileHostHttp, mobileKernel } from "../kernel";
import { toMobileHostNavigation, useMobileHostUiKit } from "../mobileHostUiKit";
import { HOST_HTTP_TOKEN, HOST_UI_TOKEN } from "../tokens";

const TASKS_ROUTE_ID_SET = new Set<string>(Object.values(TASKS_MOBILE_ROUTE_IDS));

const ROUTE_TITLES: Readonly<Record<TasksMobileRouteId, string>> = {
  [TASKS_MOBILE_ROUTE_IDS.tasks]: "Tasks",
  [TASKS_MOBILE_ROUTE_IDS.taskDetail]: "Task",
  [TASKS_MOBILE_ROUTE_IDS.issuesBoard]: "Issues",
  [TASKS_MOBILE_ROUTE_IDS.issueDetail]: "Issue",
  [TASKS_MOBILE_ROUTE_IDS.olderIssues]: "Older issues",
  [TASKS_MOBILE_ROUTE_IDS.needsYou]: "Waiting",
  [TASKS_MOBILE_ROUTE_IDS.projects]: "Projects",
  [TASKS_MOBILE_ROUTE_IDS.projectDetail]: "Project",
  [TASKS_MOBILE_ROUTE_IDS.goals]: "Goals",
  [TASKS_MOBILE_ROUTE_IDS.goalDetail]: "Goal",
  [TASKS_MOBILE_ROUTE_IDS.weeklyReport]: "Weekly report",
};

function parsePositiveInt(value: unknown): number | null {
  if (typeof value === "number" && Number.isInteger(value) && value > 0) return value;
  if (typeof value === "string") {
    const n = Number(value.trim());
    if (Number.isInteger(n) && n > 0) return n;
  }
  return null;
}

function createTasksHostNavigation(navigation: unknown): HostNavigation {
  const base = toMobileHostNavigation(navigation as Parameters<typeof toMobileHostNavigation>[0]);
  return {
    openRoute(routeId, params) {
      if (TASKS_ROUTE_ID_SET.has(routeId)) {
        const title = ROUTE_TITLES[routeId as TasksMobileRouteId];
        base.openRoute("ExtensionRoute", {
          routeId,
          ...(title ? { title } : {}),
          ...(params ? { params } : {}),
        });
        return;
      }
      base.openRoute(routeId, params);
    },
    openSettings: base.openSettings,
    goBack: base.goBack,
  };
}

/** Builds a complete `TasksMobileUiKit` by combining `useMobileHostUiKit()` with shared Core `@/ui` primitives. */
export function useTasksMobileUiKit(): TasksMobileUiKit {
  const base = useMobileHostUiKit();
  return useMemo<TasksMobileUiKit>(
    () => ({
      theme: base.theme as unknown as TasksMobileUiKit["theme"],
      View: base.View as unknown as TasksMobileUiKit["View"],
      Text: base.Text as unknown as TasksMobileUiKit["Text"],
      Pressable: base.Pressable as unknown as TasksMobileUiKit["Pressable"],
      ScrollView: base.ScrollView as unknown as TasksMobileUiKit["ScrollView"],
      TextInput: base.TextInput as unknown as TasksMobileUiKit["TextInput"],
      Modal: RN.Modal as unknown as TasksMobileUiKit["Modal"],
      Screen: UI.Screen as unknown as TasksMobileUiKit["Screen"],
      Section: ({ title, count, tone, footer, children }) =>
        createElement(
          UI.Section as unknown as React.ComponentType<{
            title?: string;
            count?: number;
            tone?: string;
            footer?: string;
            children?: ReactNode;
          }>,
          { title, count, tone, footer },
          children ?? null,
        ),
      ListRow: UI.ListRow as unknown as TasksMobileUiKit["ListRow"],
      Card: base.Card as unknown as TasksMobileUiKit["Card"],
      Button: base.Button as unknown as TasksMobileUiKit["Button"],
      Chip: base.Chip as unknown as TasksMobileUiKit["Chip"],
      StageTag: base.StageTag as unknown as TasksMobileUiKit["StageTag"],
      Segmented: base.Segmented as unknown as TasksMobileUiKit["Segmented"],
      Sheet: base.Sheet as unknown as TasksMobileUiKit["Sheet"],
      ActionSheet: base.ActionSheet as unknown as TasksMobileUiKit["ActionSheet"],
      HoldToConfirmButton: base.HoldToConfirmButton as unknown as TasksMobileUiKit["HoldToConfirmButton"],
      MintUndoStrip: base.MintUndoStrip as unknown as TasksMobileUiKit["MintUndoStrip"],
      NeedsYouHeader: base.NeedsYouHeader as unknown as TasksMobileUiKit["NeedsYouHeader"],
      Icon: base.Icon as unknown as TasksMobileUiKit["Icon"],
      Toggle: UI.Toggle as unknown as TasksMobileUiKit["Toggle"],
      Loading: UI.Loading as unknown as TasksMobileUiKit["Loading"],
      ErrorState: UI.ErrorState as unknown as TasksMobileUiKit["ErrorState"],
      EmptyState: UI.EmptyState as unknown as TasksMobileUiKit["EmptyState"],
      TeammateAvatar: UI.TeammateAvatar as unknown as TasksMobileUiKit["TeammateAvatar"],
      Markdown: UI.Markdown as unknown as TasksMobileUiKit["Markdown"],
      usePullRefresh: UI.usePullRefresh as unknown as TasksMobileUiKit["usePullRefresh"],
    }),
    [base],
  );
}

/** Builds the live `TasksMobileHostBridge` wired to Mobile core services, React Query, and navigation. */
export function useTasksMobileHostBridge(
  options: {
    readonly navigation?: unknown;
    readonly kernel?: ClientKernel;
    readonly stateOverride?: OpenSecondState | null;
  } = {},
): TasksMobileHostBridge {
  const kernel = options.kernel ?? mobileKernel;
  const ui = useTasksMobileUiKit();
  const room = usePrefs((s) => s.room);
  const homeName = usePrefs((s) => s.homeDeviceName) ?? "Home";
  const goneIds = useActions(selectActionGone);
  const stateQuery = useOpenSecondState(room);
  const state = options.stateOverride !== undefined ? options.stateOverride : stateQuery.data;
  const queryClient = useQueryClient();

  const hostNavigation = useMemo(() => createTasksHostNavigation(options.navigation), [options.navigation]);
  const hostHttp: HostHttpClient = useMemo(() => kernel.getService(HOST_HTTP_TOKEN) ?? createMobileHostHttp(api.http), [kernel]);
  const hostUi = useMemo(() => kernel.getService(HOST_UI_TOKEN) ?? createMobileHostUi(), [kernel]);
  const serverId = activeServerId() ?? undefined;

  const refreshState = useCallback(async () => {
    await Promise.all([
      queryClient.invalidateQueries({ queryKey: queryKeys.allStates }),
      queryClient.invalidateQueries({ queryKey: queryKeys.allThreads }),
    ]);
  }, [queryClient]);

  const onOpenThread = useCallback(
    (roomId: number, opts?: { readonly push?: boolean; readonly draft?: string }) => {
      prefsStore.getState().setRoom(roomId);
      hostNavigation.openRoute("Chat", { room: roomId, ...(opts?.draft ? { draft: opts.draft } : {}) });
    },
    [hostNavigation],
  );

  const onOpenIssue = useCallback(
    (threadId: number, key?: string, title?: string, spaceId?: number | null, hostRoomId?: number) => {
      hostNavigation.openRoute(TASKS_MOBILE_ROUTE_IDS.issueDetail, {
        threadId,
        ...(key ? { key } : {}),
        ...(title ? { title } : {}),
        ...(spaceId != null ? { spaceId } : {}),
        ...(hostRoomId != null ? { hostRoomId } : {}),
      });
    },
    [hostNavigation],
  );

  const onOpenTask = useCallback(
    (taskId: number, threadRoom?: number | null) => {
      if (threadRoom != null) {
        onOpenThread(threadRoom, { push: true });
        return;
      }
      hostNavigation.openRoute(TASKS_MOBILE_ROUTE_IDS.taskDetail, { id: taskId });
    },
    [hostNavigation, onOpenThread],
  );

  const onOpenOlderIssues = useCallback(
    (spaceId?: number | null, hostRoomId?: number) => {
      hostNavigation.openRoute(TASKS_MOBILE_ROUTE_IDS.olderIssues, {
        ...(spaceId != null ? { spaceId } : {}),
        ...(hostRoomId != null ? { hostRoomId } : {}),
      });
    },
    [hostNavigation],
  );

  const onMarkTaskDone = useCallback((taskId: number, done: boolean) => {
    actionsStore.getState().markDone(taskId, done);
  }, []);

  const onSnoozeTask = useCallback((taskId: number) => {
    actionsStore.getState().later(taskId);
  }, []);

  const onArchiveTask = useCallback((taskId: number) => {
    actionsStore.getState().archive(taskId);
  }, []);

  const onCreatePersonalTask = useCallback(
    async (input: {
      readonly title: string;
      readonly projectId?: number | null;
      readonly size?: string | null;
      readonly deadline?: string | null;
    }) => {
      await api.settings.apply({ taskCreate: input.title });
      await refreshState();
    },
    [refreshState],
  );

  const onDecideApproval = useCallback(
    async (approvalId: number, decision: "approve" | "reject", note?: string) => {
      const payloadHash = state?.approvals?.find((a) => a.id === approvalId)?.payloadHash ?? "";
      await api.approvals.decide(approvalId, decision, payloadHash, note);
      await refreshState();
    },
    [refreshState, state?.approvals],
  );

  const onPickDecision = useCallback(
    async (block: DecisionCardBlock, choice: string) => {
      await runOptimisticDecisionResponse({
        api,
        queryClient,
        chat: chatStore,
        roomId: block.threadId ?? room,
        threadRoom: block.threadId ?? null,
        taskId: block.taskId ?? null,
        choice,
      });
      await refreshState();
    },
    [queryClient, refreshState, room],
  );

  const onBranchMessage = useCallback(
    async (messageId: number, request: { readonly title?: string; readonly brief?: string; readonly start?: boolean }) => {
      const reply = await api.chat.branchMessage(messageId, request);
      await refreshState();
      return { room: reply.room };
    },
    [refreshState],
  );

  const onHaptic = useCallback((kind: "select" | "impact" | "success" = "select") => {
    if (kind === "success") {
      inBackground(Haptics.notificationAsync(Haptics.NotificationFeedbackType.Success), "tasks: haptic");
      return;
    }
    if (kind === "impact") {
      inBackground(Haptics.impactAsync(Haptics.ImpactFeedbackStyle.Light), "tasks: haptic");
      return;
    }
    inBackground(Haptics.selectionAsync(), "tasks: haptic");
  }, []);

  const enqueueMutation = useCallback((mutation: { readonly kind: string; readonly text?: string }) => {
    if (mutation.kind === "task_create" && mutation.text?.trim()) {
      syncQueueStore.getState().enqueue("task", mutation.text.trim());
    }
  }, []);

  return useMemo<TasksMobileHostBridge>(
    () => ({
      ui,
      state,
      http: hostHttp,
      mirror: tasksMirror,
      serverId,
      navigation: hostNavigation,
      hostUi,
      goneIds,
      homeName,
      enqueueMutation,
      refreshState,
      onOpenThread,
      onOpenIssue,
      onOpenTask,
      onOpenOlderIssues,
      onMarkTaskDone,
      onSnoozeTask,
      onArchiveTask,
      onCreatePersonalTask,
      onDecideApproval,
      onPickDecision,
      onBranchMessage,
      onHaptic,
    }),
    [
      ui,
      state,
      hostHttp,
      serverId,
      hostNavigation,
      hostUi,
      goneIds,
      homeName,
      enqueueMutation,
      refreshState,
      onOpenThread,
      onOpenIssue,
      onOpenTask,
      onOpenOlderIssues,
      onMarkTaskDone,
      onSnoozeTask,
      onArchiveTask,
      onCreatePersonalTask,
      onDecideApproval,
      onPickDecision,
      onBranchMessage,
      onHaptic,
    ],
  );
}

/** Route screen dispatcher wrapping every `@opensecond/ext-tasks/mobile` screen in `TasksMobileHostProvider`. */
export function TasksRouteHost({
  routeId,
  params,
  navigation,
  kernel,
}: {
  readonly routeId: TasksMobileRouteId;
  readonly params?: Readonly<Record<string, unknown>>;
  readonly navigation?: unknown;
  readonly kernel?: ClientKernel;
}) {
  const host = useTasksMobileHostBridge({ navigation, kernel });
  let screen: ReactNode = null;
  switch (routeId) {
    case TASKS_MOBILE_ROUTE_IDS.tasks: {
      const initialView =
        params?.view === "today" || params?.view === "upcoming" || params?.view === "anytime" || params?.view === "done"
          ? params.view
          : undefined;
      screen = createElement(TasksScreen, { initialView });
      break;
    }
    case TASKS_MOBILE_ROUTE_IDS.taskDetail: {
      const taskId = parsePositiveInt(params?.id ?? params?.taskId) ?? 0;
      const threadRoom = parsePositiveInt(params?.threadRoom);
      screen = createElement(TaskDetailScreen, { taskId, threadRoom });
      break;
    }
    case TASKS_MOBILE_ROUTE_IDS.issuesBoard: {
      const spaceId = parsePositiveInt(params?.spaceId);
      const roomId = parsePositiveInt(params?.roomId) ?? undefined;
      screen = createElement(IssuesBoardScreen, { spaceId, roomId });
      break;
    }
    case TASKS_MOBILE_ROUTE_IDS.issueDetail: {
      const threadId = parsePositiveInt(params?.threadId ?? params?.id) ?? 0;
      const issueKey = typeof params?.key === "string" ? params.key : undefined;
      const spaceId = parsePositiveInt(params?.spaceId);
      const hostRoomId = parsePositiveInt(params?.hostRoomId) ?? undefined;
      screen = createElement(IssueDetailScreen, { threadId, issueKey, spaceId, hostRoomId });
      break;
    }
    case TASKS_MOBILE_ROUTE_IDS.olderIssues: {
      const spaceId = parsePositiveInt(params?.spaceId);
      const hostRoomId = parsePositiveInt(params?.hostRoomId) ?? undefined;
      screen = createElement(OlderIssuesScreen, { spaceId, hostRoomId });
      break;
    }
    case TASKS_MOBILE_ROUTE_IDS.needsYou: {
      const initialProjectId = parsePositiveInt(params?.projectId);
      screen = createElement(NeedsYouScreen, { initialProjectId });
      break;
    }
    case TASKS_MOBILE_ROUTE_IDS.projects:
      screen = createElement(ProjectsScreen);
      break;
    case TASKS_MOBILE_ROUTE_IDS.projectDetail: {
      const projectId = parsePositiveInt(params?.id ?? params?.projectId) ?? 0;
      const areaId = parsePositiveInt(params?.areaId);
      screen = createElement(ProjectDetailScreen, { projectId, areaId });
      break;
    }
    case TASKS_MOBILE_ROUTE_IDS.goals:
      screen = createElement(GoalsScreen);
      break;
    case TASKS_MOBILE_ROUTE_IDS.goalDetail: {
      const goalId = parsePositiveInt(params?.id ?? params?.goalId) ?? 0;
      screen = createElement(GoalDetailScreen, { goalId });
      break;
    }
    case TASKS_MOBILE_ROUTE_IDS.weeklyReport:
      screen = createElement(WeeklyReportScreen);
      break;
  }
  return createElement(TasksMobileHostProvider, { host }, screen);
}

/** Lazily mounted `# issues` Board view rendered via `roomViewOverrides`. */
export function TasksIssuesBoardOverrideBody({
  roomId,
  spaceId,
  topInset,
  bottomInset,
  navigation,
  kernel,
}: {
  readonly roomId: number;
  readonly spaceId: number | null;
  readonly topInset: number;
  readonly bottomInset: number;
  readonly navigation?: unknown;
  readonly kernel?: ClientKernel;
}) {
  const host = useTasksMobileHostBridge({ navigation, kernel });
  return createElement(TasksMobileHostProvider, { host }, createElement(IssuesBoardView, { roomId, spaceId, topInset, bottomInset }));
}

/** Lazily mounted `# issues` Board/Chat header toggle rendered via `roomViewOverrides`. */
export function TasksIssuesBoardHeaderToggle({
  mode,
  onChangeMode,
}: {
  readonly mode: string;
  readonly onChangeMode: (nextMode: string) => void;
}) {
  return createElement(UI.Segmented, {
    options: [
      { value: "board", label: "Board" },
      { value: "chat", label: "Chat" },
    ],
    value: mode === "chat" ? "chat" : "board",
    onChange: onChangeMode,
    accessibilityLabel: "Issues channel view",
  });
}

/** Lazily mounted message block renderer for `issue_card`, `issue_list`, `issue_duplicate`, `how_tasks_work`. */
export function TasksMessageBlockHost({
  kind,
  block,
  context,
  kernel,
}: {
  readonly kind: TasksMessageBlockKind;
  readonly block: unknown;
  readonly context?: Readonly<Record<string, unknown>>;
  readonly kernel?: ClientKernel;
}) {
  const host = useTasksMobileHostBridge({ kernel });
  const payload = block && typeof block === "object" && "payload" in block ? (block as { payload: unknown }).payload : block;
  const messageId = typeof context?.messageId === "number" ? context.messageId : undefined;
  const onOpenIssue =
    typeof context?.onOpenIssueThread === "function"
      ? (context.onOpenIssueThread as (taskId: number, key: string, threadRoom: number | null) => void)
      : (taskId: number, key: string, threadRoom: number | null) => {
          if (threadRoom != null) host.onOpenThread?.(threadRoom, { push: true });
          else host.onOpenTask?.(taskId, threadRoom);
          void key;
        };
  const onPickIssueOption =
    typeof context?.onPickIssueDecision === "function"
      ? (context.onPickIssueDecision as (taskId: number, threadRoom: number | null, choice: string) => void)
      : undefined;
  const onResolveDuplicate =
    typeof context?.onResolveDuplicate === "function"
      ? (context.onResolveDuplicate as (msgId: number, action: "merge" | "create_new") => void)
      : undefined;

  return createElement(
    TasksMobileHostProvider,
    { host },
    renderTasksMobileMessageBlock(kind, payload, {
      ui: host.ui,
      messageId,
      onOpenIssue,
      onPickIssueOption,
      onResolveDuplicate,
      onOpenTasks: () => host.navigation.openRoute(TASKS_MOBILE_ROUTE_IDS.tasks),
    }),
  );
}

/** Lazily mounted parent-chat `ThreadUpdateRow` rendered via `messageDecorators.renderRow`. */
export function TasksThreadUpdateRowHost({
  message,
  onLink,
  onOpenThread,
  kernel,
}: {
  readonly message: ChatMsg;
  readonly onLink?: (url: string) => void;
  readonly onOpenThread?: (room: number) => void;
  readonly kernel?: ClientKernel;
}) {
  const host = useTasksMobileHostBridge({ kernel });
  return createElement(TasksMobileHostProvider, { host }, createElement(ThreadUpdateRow, { message, onLink, onOpenThread }));
}

/** Lazily mounted `ProposalCards` footer rendered via `messageDecorators.renderFooter`. */
export function TasksProposalCardsHost({
  room,
  message,
  onOpenThread,
  kernel,
}: {
  readonly room: number;
  readonly message: ChatMsg;
  readonly onOpenThread?: (room: number) => void;
  readonly kernel?: ClientKernel;
}) {
  const host = useTasksMobileHostBridge({ kernel });
  const proposals = message.proposals;
  if (!proposals || proposals.length === 0) return null;
  return createElement(TasksMobileHostProvider, { host }, createElement(ProposalCards, { room, proposals, onOpenThread }));
}

/** Lazily mounted active-work popover sheet rendered via `avatarDecorators.renderPopover`. */
export function TasksAvatarPopoverHost({
  roomId,
  onClose,
  kernel,
}: {
  readonly roomId: number;
  readonly onClose: () => void;
  readonly kernel?: ClientKernel;
}) {
  const host = useTasksMobileHostBridge({ kernel });
  const items = useMemo(
    () => agentWork(host.state).filter((item) => item.room === roomId || item.threadRoom === roomId),
    [host.state, roomId],
  );
  const SheetComponent = UI.Sheet as React.ComponentType<Omit<UI.SheetProps, "children"> & { children?: ReactNode }>;
  return createElement(
    TasksMobileHostProvider,
    { host },
    createElement(
      SheetComponent,
      { visible: true, title: "Active work", onClose },
      createElement(
        RN.View,
        { style: { gap: 4, paddingHorizontal: 16, paddingBottom: 16 } },
        items.length === 0
          ? createElement(UI.Text, { tone: "secondary" }, "No active work in this room.")
          : items.map((item) =>
              createElement(UI.ListRow, {
                key: item.id,
                icon:
                  item.state === "waiting"
                    ? "alert-circle-outline"
                    : item.state === "finished"
                      ? "checkmark-circle"
                      : "play-circle-outline",
                title: item.title,
                subtitle: item.step ?? item.statusSummary ?? item.state,
                onPress: () => {
                  onClose();
                  if (item.threadRoom != null) host.onOpenThread?.(item.threadRoom, { push: true });
                  else if (item.task != null) host.onOpenTask?.(item.task, item.threadRoom);
                },
              }),
            ),
      ),
    ),
  );
}

/** Lazily mounted avatar ring chip rendered via `avatarDecorators.renderRing`. */
export function TasksAvatarRingHost({
  roomId,
  onPress,
  kernel,
}: {
  readonly roomId: number;
  readonly onPress?: () => void;
  readonly kernel?: ClientKernel;
}) {
  const host = useTasksMobileHostBridge({ kernel });
  const summary = useMemo(() => summarizeRoomAgentWork(agentWork(host.state), roomId), [host.state, roomId]);
  if (!summary.label) return null;
  const chipTone: UI.ChipTone =
    summary.tone === "warn" ? "needsYou" : summary.tone === "success" ? "done" : summary.tone === "accent" ? "running" : "muted";
  const chip = createElement(UI.Chip, { label: summary.label, tone: chipTone });
  return onPress ? createElement(RN.Pressable, { onPress, accessibilityRole: "button" }, chip) : chip;
}

/** Profile / More screen rows contributed via the `task_badge` slot. */
export function TasksProfileSlotView({ context }: { readonly context?: Readonly<Record<string, unknown>> }) {
  const navigation = context?.navigation as { navigate?: (name: string, params?: Record<string, unknown>) => void } | undefined;
  const openTasksRoute = useCallback(
    (routeId: TasksMobileRouteId, title: string, params?: Record<string, unknown>) => {
      navigation?.navigate?.("ExtensionRoute", { routeId, title, ...(params ? { params } : {}) });
    },
    [navigation],
  );
  return createElement(
    RN.View,
    null,
    createElement(SettingsRow, {
      key: "waiting",
      variant: "plain",
      icon: "hand-left-outline",
      title: "Waiting",
      onPress: () => openTasksRoute(TASKS_MOBILE_ROUTE_IDS.needsYou, "Waiting"),
    }),
    createElement(SettingsRow, {
      key: "tasks",
      variant: "plain",
      icon: "checkbox-outline",
      title: "Tasks",
      onPress: () => openTasksRoute(TASKS_MOBILE_ROUTE_IDS.tasks, "Tasks"),
    }),
    createElement(SettingsRow, {
      key: "issues",
      variant: "plain",
      icon: "layers-outline",
      title: "Issues",
      onPress: () => openTasksRoute(TASKS_MOBILE_ROUTE_IDS.issuesBoard, "Issues"),
    }),
    createElement(SettingsRow, {
      key: "projects",
      variant: "plain",
      icon: "folder-outline",
      title: "Projects",
      onPress: () => openTasksRoute(TASKS_MOBILE_ROUTE_IDS.projects, "Projects"),
    }),
    createElement(SettingsRow, {
      key: "goals",
      variant: "plain",
      icon: "flame-outline",
      title: "Goals",
      onPress: () => openTasksRoute(TASKS_MOBILE_ROUTE_IDS.goals, "Goals"),
    }),
  );
}

/** Chat header quick action contributed via `chat_header_action`. */
export function TasksChatHeaderSlotView({
  context,
  kernel,
}: {
  readonly context?: Readonly<Record<string, unknown>>;
  readonly kernel?: ClientKernel;
}) {
  const host = useTasksMobileHostBridge({ kernel });
  const room = context?.room as RoomRow | undefined;
  if (!room || !isIssuesChannel(room)) return null;
  return createElement(UI.GlassCircle, {
    testID: "tasks-header-older-issues",
    icon: "archive-outline",
    label: "Older issues",
    onPress: () => host.onOpenOlderIssues?.(room.space ?? null, room.id),
  });
}

/** Composer quick chips contributed via `composer_action` on `# issues` rooms. */
export function TasksComposerActionSlotView({
  context,
  kernel,
}: {
  readonly context?: Readonly<Record<string, unknown>>;
  readonly kernel?: ClientKernel;
}) {
  const host = useTasksMobileHostBridge({ kernel });
  const room = context?.room as Parameters<typeof isIssuesChannel>[0];
  const isThread = context?.isThread === true;
  const isNewThread = context?.isNewThread === true;
  const chips = useMemo(
    () => (room && !isThread && !isNewThread && isIssuesChannel(room) ? issueQuickChips(host.state?.agents) : []),
    [room, isThread, isNewThread, host.state?.agents],
  );
  const onPick = useCallback(
    (chip: string) => {
      if (typeof context?.onPickChip === "function") {
        (context.onPickChip as (text: string) => void)(chip);
      }
    },
    [context],
  );
  if (chips.length === 0) return null;
  return createElement(TasksMobileHostProvider, { host }, createElement(IssueQuickChips, { chips, onPick }));
}

/** Message action trigger contributed via `chat_message_action` opening `TrackIssueSheet` or `BranchSheet`. */
export function TasksMessageActionSlotView({
  context,
  kernel,
}: {
  readonly context?: Readonly<Record<string, unknown>>;
  readonly kernel?: ClientKernel;
}) {
  const host = useTasksMobileHostBridge({ kernel });
  const message = context?.message as ChatMsg | undefined;
  const roomId = typeof context?.roomId === "number" ? context.roomId : undefined;
  const [sheet, setSheet] = useState<"track" | "branch" | null>(null);
  if (!message || message.event || roomId == null || !message.text?.trim()) return null;

  return createElement(
    TasksMobileHostProvider,
    { host },
    createElement(
      RN.View,
      null,
      sheet === "track"
        ? createElement(TrackIssueSheet, {
            message,
            spaceId: null,
            roomId,
            onClose: () => setSheet(null),
          })
        : null,
      sheet === "branch"
        ? createElement(BranchSheet, {
            message,
            onClose: () => setSheet(null),
            onBranched: (nextRoom) => {
              setSheet(null);
              host.onOpenThread?.(nextRoom, { push: true });
            },
          })
        : null,
    ),
  );
}

export { isIssuesChannel };
