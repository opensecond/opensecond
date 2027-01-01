import {
  CONTRIBUTION_POINT_AVATAR_DECORATORS,
  CONTRIBUTION_POINT_MESSAGE_DECORATORS,
  CONTRIBUTION_POINT_ROOM_VIEW_OVERRIDES,
  type AvatarDecoratorContribution,
  type ClientPlugin,
  type ClientPluginManifest,
  type MessageDecoratorContribution,
  type RoomViewOverrideContribution,
} from "@opensecond/client-kernel";
import { TASKS_PLUGIN_ID, createTasksManifest } from "@opensecond/ext-tasks/manifest";
import type { TasksMobileRouteId } from "@opensecond/ext-tasks/mobile";
import type { TasksMessageBlockKind } from "@opensecond/ext-tasks/model";
import { createElement, lazy, Suspense, type ReactNode } from "react";
import type { MobileAvatarDecoratorContext, MobileMessageDecoratorContext, MobileRoomViewOverrideContext } from "../contributions";
import {
  HOST_MESSAGE_BLOCKS_TOKEN,
  MOBILE_API_TOKEN,
  MOBILE_SESSION_TOKEN,
  MOBILE_SYNC_ENGINE_TOKEN,
  type MobilePluginRouteComponent,
  type MobilePluginSlotComponent,
} from "../tokens";

/** Canonical route identifiers owned by the Mobile Tasks plugin (matches `TASKS_MOBILE_ROUTE_IDS`). */
export const TASKS_ROUTE_IDS = {
  tasks: "tasks.list",
  taskDetail: "tasks.detail",
  issuesBoard: "tasks.issues_board",
  issueDetail: "tasks.issue_detail",
  olderIssues: "tasks.older_issues",
  needsYou: "tasks.needs_you",
  projects: "tasks.projects",
  projectDetail: "tasks.project_detail",
  goals: "tasks.goals",
  goalDetail: "tasks.goal_detail",
  weeklyReport: "tasks.weekly_report",
} as const satisfies Record<string, TasksMobileRouteId>;

const TASKS_BLOCK_KINDS: readonly TasksMessageBlockKind[] = ["issue_card", "issue_list", "issue_duplicate", "how_tasks_work"];

const CREATE_TASK_OUTBOX_KIND = "create_task";

/** Lightweight runtime check for `# issues` channels without importing `@opensecond/ext-tasks/mobile` at boot. */
function isIssuesChannelRoom(
  room: { readonly name?: string; readonly task?: number | null; readonly kind?: string | null } | undefined,
): boolean {
  if (!room || room.task != null || room.kind === "direct") return false;
  return (room.name ?? "").trim().toLowerCase() === "issues";
}

/** Lightweight runtime check for parent-chat thread update rows without importing `@opensecond/ext-tasks/mobile` at boot. */
function isThreadUpdateMessage(message: MobileMessageDecoratorContext["message"]): boolean {
  if (!message) return false;
  if (message.rollup != null) return true;
  if (message.event && message.refs?.some((ref) => ref.kind === "thread")) return true;
  return false;
}

const LazyTasksRouteHost = lazy(async () => {
  const mod = await import("./runtime");
  return { default: mod.TasksRouteHost };
});

const LazyIssuesBoardBody = lazy(async () => {
  const mod = await import("./runtime");
  return { default: mod.TasksIssuesBoardOverrideBody };
});

const LazyIssuesBoardToggle = lazy(async () => {
  const mod = await import("./runtime");
  return { default: mod.TasksIssuesBoardHeaderToggle };
});

const LazyTasksMessageBlockHost = lazy(async () => {
  const mod = await import("./runtime");
  return { default: mod.TasksMessageBlockHost };
});

const LazyThreadUpdateRowHost = lazy(async () => {
  const mod = await import("./runtime");
  return { default: mod.TasksThreadUpdateRowHost };
});

const LazyProposalCardsHost = lazy(async () => {
  const mod = await import("./runtime");
  return { default: mod.TasksProposalCardsHost };
});

const LazyAvatarPopoverHost = lazy(async () => {
  const mod = await import("./runtime");
  return { default: mod.TasksAvatarPopoverHost };
});

const LazyProfileSlotView = lazy(async () => {
  const mod = await import("./runtime");
  return { default: mod.TasksProfileSlotView };
});

const LazyChatHeaderSlotView = lazy(async () => {
  const mod = await import("./runtime");
  return { default: mod.TasksChatHeaderSlotView };
});

const LazyComposerActionSlotView = lazy(async () => {
  const mod = await import("./runtime");
  return { default: mod.TasksComposerActionSlotView };
});

const LazyMessageActionSlotView = lazy(async () => {
  const mod = await import("./runtime");
  return { default: mod.TasksMessageActionSlotView };
});

function createRouteLoader(routeId: TasksMobileRouteId): () => Promise<{ default: MobilePluginRouteComponent }> {
  return async () => {
    const RouteComponent: MobilePluginRouteComponent = ({ params, navigation, route, kernel }) => {
      if (!navigation && !route) return null;
      return createElement(Suspense, { fallback: null }, createElement(LazyTasksRouteHost, { routeId, params, navigation, kernel }));
    };
    return { default: RouteComponent };
  };
}

export const tasksManifest: ClientPluginManifest = createTasksManifest({
  id: TASKS_PLUGIN_ID,
  description: "Tasks, issues board, goals compass, projects, weekly report, needs-you triage, and live work overlays.",
  platforms: ["mobile"],
  dependsOn: ["rooms"],
  capabilities: ["ui_slots", "lifecycle", "services", "events", "routes"],
  serverManaged: false,
  defaultEnabled: true,
  activationEvents: [
    "onRoute:tasks.list",
    "onRoute:tasks.detail",
    "onRoute:tasks.issues_board",
    "onRoute:tasks.issue_detail",
    "onRoute:tasks.older_issues",
    "onRoute:tasks.needs_you",
    "onRoute:tasks.projects",
    "onRoute:tasks.project_detail",
    "onRoute:tasks.goals",
    "onRoute:tasks.goal_detail",
    "onRoute:tasks.weekly_report",
    "onSlot:task_badge",
    "onSlot:chat_header_action",
    "onSlot:composer_action",
    "onSlot:chat_message_action",
  ],
  routes: [
    { routeId: TASKS_ROUTE_IDS.tasks, title: "Tasks", presentation: "screen", aliases: ["tasks", "today"] },
    { routeId: TASKS_ROUTE_IDS.taskDetail, title: "Task", presentation: "screen", aliases: ["task/:id"] },
    { routeId: TASKS_ROUTE_IDS.issuesBoard, title: "Issues", presentation: "screen", aliases: ["issues"] },
    { routeId: TASKS_ROUTE_IDS.issueDetail, title: "Issue", presentation: "screen", aliases: ["issue/:threadId"] },
    { routeId: TASKS_ROUTE_IDS.olderIssues, title: "Older issues", presentation: "screen", aliases: ["issues/older"] },
    { routeId: TASKS_ROUTE_IDS.needsYou, title: "Waiting", presentation: "screen", aliases: ["waiting"] },
    { routeId: TASKS_ROUTE_IDS.projects, title: "Projects", presentation: "screen", aliases: ["projects"] },
    { routeId: TASKS_ROUTE_IDS.projectDetail, title: "Project", presentation: "screen", aliases: ["project/:id", "area/:id"] },
    { routeId: TASKS_ROUTE_IDS.goals, title: "Goals", presentation: "screen", aliases: ["goals"] },
    { routeId: TASKS_ROUTE_IDS.goalDetail, title: "Goal", presentation: "screen", aliases: ["goal/:id"] },
    { routeId: TASKS_ROUTE_IDS.weeklyReport, title: "Weekly report", presentation: "screen", aliases: ["report", "weekly-report"] },
  ],
  uiSlots: [
    {
      slot: "task_badge",
      slotId: "tasks-profile-entry",
      title: "Tasks",
      route: TASKS_ROUTE_IDS.tasks,
      priority: 95,
    },
    {
      slot: "chat_header_action",
      slotId: "tasks-chat-header-action",
      title: "Older issues",
      route: TASKS_ROUTE_IDS.olderIssues,
      priority: 70,
    },
    {
      slot: "composer_action",
      slotId: "tasks-composer-action",
      title: "Issue quick chips",
      priority: 70,
    },
    {
      slot: "chat_message_action",
      slotId: "tasks-chat-message-action",
      title: "Track or branch issue",
      priority: 70,
    },
  ],
});

/** Thin lazy Mobile host adapter backed by `@opensecond/ext-tasks/mobile`. */
export const tasksPlugin: ClientPlugin = {
  manifest: tasksManifest,
  hooks: {
    onBoot(ctx) {
      const syncEngine = ctx.getService(MOBILE_SYNC_ENGINE_TOKEN);
      const api = ctx.getService(MOBILE_API_TOKEN);
      if (syncEngine && typeof syncEngine.registerOutboxHandler === "function" && api?.settings) {
        const dispose = syncEngine.registerOutboxHandler(CREATE_TASK_OUTBOX_KIND, async (_serverId, item) => {
          const payload = JSON.parse(item.payloadJson) as { title?: unknown };
          const title = typeof payload?.title === "string" ? payload.title.trim() : "";
          if (!title) return;
          await api.settings.apply({ taskCreate: title });
        });
        ctx.addDisposable(dispose);
      }
    },
    onForeground(ctx) {
      ctx.getService(MOBILE_API_TOKEN);
    },
    onSignOut(ctx) {
      ctx.getService(MOBILE_SESSION_TOKEN);
    },
  },
  setup(ctx) {
    // 1. Dynamic routes & deep-link aliases
    for (const routeId of Object.values(TASKS_ROUTE_IDS)) {
      ctx.addDisposable(ctx.registerRoute<MobilePluginRouteComponent>(routeId, createRouteLoader(routeId)));
    }

    // 2. UI slots (guarded so Node/headless tests with absent context never import React Native runtime)
    ctx.registerSlot<MobilePluginSlotComponent>("tasks-profile-entry", async () => {
      const SlotView: MobilePluginSlotComponent = ({ context }) => {
        if (!context || !("navigation" in context) || !context.navigation) return null;
        return createElement(Suspense, { fallback: null }, createElement(LazyProfileSlotView, { context }));
      };
      return { default: SlotView };
    });
    ctx.registerSlot<MobilePluginSlotComponent>("tasks-chat-header-action", async () => {
      const SlotView: MobilePluginSlotComponent = ({ context, kernel }) => {
        const room = context?.room as { readonly name?: string; readonly task?: number | null; readonly kind?: string | null } | undefined;
        if (!isIssuesChannelRoom(room)) return null;
        return createElement(Suspense, { fallback: null }, createElement(LazyChatHeaderSlotView, { context, kernel }));
      };
      return { default: SlotView };
    });
    ctx.registerSlot<MobilePluginSlotComponent>("tasks-composer-action", async () => {
      const SlotView: MobilePluginSlotComponent = ({ context, kernel }) => {
        const room = context?.room as { readonly name?: string; readonly task?: number | null; readonly kind?: string | null } | undefined;
        if (context?.isThread === true || context?.isNewThread === true || !isIssuesChannelRoom(room)) return null;
        return createElement(Suspense, { fallback: null }, createElement(LazyComposerActionSlotView, { context, kernel }));
      };
      return { default: SlotView };
    });
    ctx.registerSlot<MobilePluginSlotComponent>("tasks-chat-message-action", async () => {
      const SlotView: MobilePluginSlotComponent = ({ context, kernel }) => {
        if (!context || !("message" in context) || !context.message || typeof context.roomId !== "number") return null;
        return createElement(Suspense, { fallback: null }, createElement(LazyMessageActionSlotView, { context, kernel }));
      };
      return { default: SlotView };
    });

    // 3. Message block renderers (`HOST_MESSAGE_BLOCKS_TOKEN`)
    const messageBlocks = ctx.getService(HOST_MESSAGE_BLOCKS_TOKEN);
    if (messageBlocks) {
      for (const kind of TASKS_BLOCK_KINDS) {
        ctx.addDisposable(
          messageBlocks.register(kind, (block, blockCtx) =>
            createElement(
              Suspense,
              { fallback: null },
              createElement(LazyTasksMessageBlockHost, {
                kind,
                block,
                context: blockCtx as Readonly<Record<string, unknown>> | undefined,
              }),
            ),
          ),
        );
      }
    }

    // 4. `roomViewOverrides`: `# issues` channel Chat / Board toggle & finish-line board
    const issuesBoardOverride: RoomViewOverrideContribution<MobileRoomViewOverrideContext, ReactNode> = {
      id: "tasks.issues_channel_board",
      defaultMode: "board",
      modes: [
        { id: "board", label: "Board", icon: "grid-outline" },
        { id: "chat", label: "Chat", icon: "chatbubbles-outline" },
      ],
      matches(context) {
        if (context.isThread || context.isNewThread || context.emberLiteActive) return false;
        return isIssuesChannelRoom(context.room);
      },
      renderBody(context, mode) {
        if (mode !== "board") return null;
        return createElement(
          Suspense,
          { fallback: null },
          createElement(LazyIssuesBoardBody, {
            roomId: context.roomId,
            spaceId: context.spaceId,
            topInset: context.topInset,
            bottomInset: context.bottomInset,
            navigation: context.navigation,
          }),
        );
      },
      renderHeaderToggle(_context, mode, onChangeMode) {
        return createElement(Suspense, { fallback: null }, createElement(LazyIssuesBoardToggle, { mode, onChangeMode }));
      },
    };
    ctx.addDisposable(ctx.registerContribution(CONTRIBUTION_POINT_ROOM_VIEW_OVERRIDES, issuesBoardOverride.id, issuesBoardOverride, 90));

    // 5. `avatarDecorators`: live-work badge, ring indicator, and active-work popover sheet on Home rows
    const liveWorkAvatarDecorator: AvatarDecoratorContribution<MobileAvatarDecoratorContext, ReactNode> = {
      id: "tasks.live_work_avatar",
      matches(context) {
        return context.row.waiting > 0 || context.row.state === "working";
      },
      getBadge(context) {
        if (context.row.waiting > 0) {
          return {
            count: context.row.waiting,
            label: `${context.row.waiting} needs you`,
            tone: "warn",
            active: false,
          };
        }
        if (context.row.state === "working") {
          return {
            label: "working",
            tone: "accent",
            active: true,
          };
        }
        return null;
      },
      renderPopover(context) {
        if (!context.isOpen) return null;
        return createElement(
          Suspense,
          { fallback: null },
          createElement(LazyAvatarPopoverHost, {
            roomId: context.roomId,
            onClose: context.onClose ?? (() => undefined),
          }),
        );
      },
    };
    ctx.addDisposable(
      ctx.registerContribution(CONTRIBUTION_POINT_AVATAR_DECORATORS, liveWorkAvatarDecorator.id, liveWorkAvatarDecorator, 80),
    );

    // 6. `messageDecorators`: parent-chat `ThreadUpdateRow` and `ProposalCards` footers
    const threadUpdateDecorator: MessageDecoratorContribution<MobileMessageDecoratorContext, ReactNode> = {
      id: "tasks.thread_update_row",
      matches(context) {
        return isThreadUpdateMessage(context.message);
      },
      renderRow(context) {
        if (!context.message) return null;
        return createElement(
          Suspense,
          { fallback: null },
          createElement(LazyThreadUpdateRowHost, {
            message: context.message,
            onLink: context.onLink,
            onOpenThread: context.onOpenThread,
          }),
        );
      },
    };
    const proposalCardsDecorator: MessageDecoratorContribution<MobileMessageDecoratorContext, ReactNode> = {
      id: "tasks.proposal_cards_footer",
      matches(context) {
        return Boolean(context.roomId != null && context.message?.proposals && context.message.proposals.length > 0);
      },
      renderFooter(context) {
        if (context.roomId == null || !context.message?.proposals?.length) return null;
        return createElement(
          Suspense,
          { fallback: null },
          createElement(LazyProposalCardsHost, {
            room: context.roomId,
            message: context.message,
            onOpenThread: context.onOpenThread,
          }),
        );
      },
    };
    ctx.addDisposable(ctx.registerContribution(CONTRIBUTION_POINT_MESSAGE_DECORATORS, threadUpdateDecorator.id, threadUpdateDecorator, 90));
    ctx.addDisposable(
      ctx.registerContribution(CONTRIBUTION_POINT_MESSAGE_DECORATORS, proposalCardsDecorator.id, proposalCardsDecorator, 80),
    );

    // 7. `"create_task"` OutboxHandler (if syncEngine is already bound at setup time)
    const syncEngine = ctx.getService(MOBILE_SYNC_ENGINE_TOKEN);
    const api = ctx.getService(MOBILE_API_TOKEN);
    if (syncEngine && typeof syncEngine.registerOutboxHandler === "function" && api?.settings) {
      const dispose = syncEngine.registerOutboxHandler(CREATE_TASK_OUTBOX_KIND, async (_serverId, item) => {
        const payload = JSON.parse(item.payloadJson) as { title?: unknown };
        const title = typeof payload?.title === "string" ? payload.title.trim() : "";
        if (!title) return;
        await api.settings.apply({ taskCreate: title });
      });
      ctx.addDisposable(dispose);
    }
  },
};
