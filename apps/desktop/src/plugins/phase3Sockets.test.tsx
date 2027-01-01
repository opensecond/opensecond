import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  CONTRIBUTION_POINT_AVATAR_DECORATORS,
  CONTRIBUTION_POINT_MESSAGE_DECORATORS,
  CONTRIBUTION_POINT_ROOM_VIEW_OVERRIDES,
  HOST_NAVIGATION_TOKEN,
  type AvatarDecoratorContribution,
  type ClientPlugin,
  type MessageDecoratorContribution,
  type RoomViewOverrideContribution,
} from "@opensecond/client-kernel";
import type { ChatMsg } from "@/api/types.ts";
import { parseDeepLink, PHASE_ROUTE_META, routeKey, routeTitle } from "@/app/routes.ts";
import { HoldToConfirmButton, NeedsYouHeader, ThemeProvider, ToastProvider, UndoStrip, WorkHeader } from "@/design-system/index.ts";
import { ChatRoomView } from "@/features/chat/ChatRoomView.tsx";
import { Composer } from "@/features/chat/Composer.tsx";
import { MessageBubble } from "@/features/chat/MessageBubble.tsx";
import { CollapsedSidebarRail } from "@/features/shell/CollapsedSidebarRail.tsx";
import { UnifiedSidebar } from "@/features/shell/UnifiedSidebar.tsx";
import { WorkspaceHeader } from "@/features/shell/WorkspaceHeader.tsx";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import {
  resetRoomViewOverrideModesForTests,
  type DesktopAvatarDecoratorContext,
  type DesktopMessageDecoratorContext,
  type DesktopRoomViewOverrideContext,
} from "./contributionSockets.tsx";
import { createDesktopKernel, resetDesktopKernelForTests } from "./kernel.ts";
import { setDesktopKernel } from "./kernelRef.ts";
import { PluginRouteView, type PluginRouteComponentProps } from "./PluginRouteView.tsx";

function renderWithStore(ui: ReactNode, store = createWorkspaceStore({ demoMode: "preview" })) {
  return {
    store,
    ...render(
      <ThemeProvider>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>{ui}</WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    ),
  };
}

let errorSpy: ReturnType<typeof vi.spyOn> | null = null;

beforeEach(() => {
  resetRoomViewOverrideModesForTests();
  errorSpy = vi.spyOn(console, "error").mockImplementation(() => {});
});

afterEach(() => {
  cleanup();
  resetRoomViewOverrideModesForTests();
  resetDesktopKernelForTests({ plugins: [] });
  errorSpy?.mockRestore();
  errorSpy = null;
});

describe("Desktop Phase 3: Extension routes, deep-link alias delegation & HostNavigation", () => {
  it("supports extension routes in routeKey, routeTitle, PHASE_ROUTE_META, and parseDeepLink alias delegation", () => {
    const kernel = createDesktopKernel({ plugins: [] });
    setDesktopKernel(kernel);

    kernel.registerPlugin({
      manifest: {
        id: "boards-ext",
        name: "Boards",
        version: "0.1.0",
        description: "Extension contributing dynamic routes and aliases",
        platforms: ["desktop"],
        capabilities: ["routes"],
        routes: [
          {
            routeId: "boards.detail",
            title: "Board Detail",
            aliases: ["board/:boardId", "ext-board/section/:section/item/:itemId"],
          },
        ],
      },
      setup(ctx) {
        ctx.registerRoute<React.ComponentType<PluginRouteComponentProps>>("boards.detail", () =>
          Promise.resolve({
            default: ({ routeId, params }) => (
              <div data-testid="ext-board-route">
                {routeId}:{params?.boardId ?? ""}
              </div>
            ),
          }),
        );
      },
    });

    expect(PHASE_ROUTE_META.extension.kind).toBe("extension");
    expect(routeKey({ kind: "extension", routeId: "boards.detail", params: { b: "2", a: "1" } })).toBe("extension:boards.detail:a=1&b=2");
    expect(routeTitle({ kind: "extension", routeId: "boards.detail" }, null)).toBe("Board Detail");

    // Unmatched deep links delegate to kernel.resolveRouteByAlias() (including >2 path segments).
    expect(parseDeepLink("opensecond://board/42")).toEqual({
      route: { kind: "extension", routeId: "boards.detail", params: { boardId: "42" } },
    });
    expect(parseDeepLink("opensecond://ext-board/section/design/item/99")).toEqual({
      route: { kind: "extension", routeId: "boards.detail", params: { section: "design", itemId: "99" } },
    });

    // Core deep links stay untouched.
    expect(parseDeepLink("opensecond://approvals")).toEqual({ route: { kind: "approvals" } });

    // Disabling the plugin hides the alias cleanly.
    kernel.disablePlugin("boards-ext");
    expect(parseDeepLink("opensecond://board/42")).toBeNull();
  });

  it("lazily activates extension routes in PluginRouteView and renders a calm fallback when disabled or missing", async () => {
    const store = createWorkspaceStore({ demoMode: "preview" });
    const kernel = createDesktopKernel({ plugins: [], services: { store } });
    setDesktopKernel(kernel);

    kernel.registerLazyPlugin(
      {
        id: "lazy-views",
        name: "Lazy Views",
        version: "0.1.0",
        description: "Lazily activated extension route",
        platforms: ["desktop"],
        capabilities: ["routes"],
        routes: [{ routeId: "lazy.panel", title: "Lazy Panel", aliases: ["lazy-panel/:slug"] }],
        activationEvents: ["onRoute:lazy.panel"],
      },
      () =>
        Promise.resolve({
          manifest: {
            id: "lazy-views",
            name: "Lazy Views",
            version: "0.1.0",
            description: "Lazily activated extension route",
            platforms: ["desktop"],
            capabilities: ["routes"],
            routes: [{ routeId: "lazy.panel", title: "Lazy Panel", aliases: ["lazy-panel/:slug"] }],
            activationEvents: ["onRoute:lazy.panel"],
          },
          setup(ctx) {
            ctx.registerRoute<React.ComponentType<PluginRouteComponentProps>>("lazy.panel", () =>
              Promise.resolve({
                default: ({ routeId, params }) => (
                  <div data-testid="lazy-panel-mounted">
                    {routeId}::{params?.slug}
                  </div>
                ),
              }),
            );
          },
        }),
    );

    // HostNavigation.openRoute resolves manifest-declared extension routes.
    const nav = kernel.requireService(HOST_NAVIGATION_TOKEN);
    nav.openRoute("lazy.panel", { slug: "alpha" });
    expect(store.getState().route).toEqual({
      kind: "extension",
      routeId: "lazy.panel",
      params: { slug: "alpha" },
    });

    // HostNavigation still preserves core routes.
    nav.openRoute("approvals");
    expect(store.getState().route).toEqual({ kind: "approvals" });

    renderWithStore(<PluginRouteView routeId="lazy.panel" params={{ slug: "alpha" }} />, store);

    await waitFor(() => {
      expect(screen.getByTestId("lazy-panel-mounted")).toHaveTextContent("lazy.panel::alpha");
    });

    // Disabling the plugin transitions to the graceful fallback card without crashing.
    act(() => {
      kernel.disablePlugin("lazy-views");
    });

    await waitFor(() => {
      expect(screen.getByTestId("plugin-route-unavailable")).toBeInTheDocument();
    });
    expect(screen.getByText("View unavailable")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "Back to chat" }));
    expect(store.getState().route).toEqual({ kind: "room", roomId: 1 });
  });
});

describe("Desktop Phase 3: Contribution sockets & PluginSlot anchors", () => {
  it("wires roomViewOverrides in ChatRoomView and WorkspaceHeader with zero chrome when absent", () => {
    const store = createWorkspaceStore({ demoMode: "preview" });
    const kernel = createDesktopKernel({ plugins: [], services: { store } });
    setDesktopKernel(kernel);

    // With zero overrides registered, WorkspaceHeader & ChatRoomView render no override chrome.
    const { unmount } = renderWithStore(
      <>
        <WorkspaceHeader isMac={false} />
        <ChatRoomView roomId={1} isMac={false} onOpenExternal={vi.fn()} />
      </>,
      store,
    );
    expect(screen.queryByTestId(/room-override-/)).not.toBeInTheDocument();
    unmount();

    const override: RoomViewOverrideContribution<DesktopRoomViewOverrideContext, ReactNode> = {
      id: "demo-board",
      defaultMode: "board",
      modes: [
        { id: "board", label: "Board" },
        { id: "chat", label: "Chat" },
      ],
      matches: (ctx) => ctx.roomId === 1,
      renderBody: (ctx, mode) => (mode === "board" ? <div data-testid="custom-room-board">Board for room {ctx.roomId}</div> : null),
    };

    const plugin: ClientPlugin = {
      manifest: {
        id: "board-override-ext",
        name: "Board Override",
        version: "0.1.0",
        description: "Supplies an alternate room body and mode toggle",
        platforms: ["desktop"],
        capabilities: ["services"],
      },
      setup(ctx) {
        ctx.registerContribution(CONTRIBUTION_POINT_ROOM_VIEW_OVERRIDES, override.id, override, 50);
      },
    };
    kernel.registerPlugin(plugin);

    renderWithStore(
      <>
        <WorkspaceHeader isMac={false} />
        <ChatRoomView roomId={1} isMac={false} onOpenExternal={vi.fn()} />
      </>,
      store,
    );

    expect(screen.getByTestId("custom-room-board")).toHaveTextContent("Board for room 1");
    expect(screen.getAllByTestId("room-override-mode-chat").length).toBeGreaterThanOrEqual(1);

    // Switching mode to "chat" falls back cleanly to the core chat body.
    fireEvent.click(screen.getAllByTestId("room-override-mode-chat")[0]!);
    expect(screen.queryByTestId("custom-room-board")).not.toBeInTheDocument();
    expect(screen.getByTestId("composer-shell")).toBeInTheDocument();
  });

  it("wires avatarDecorators in UnifiedSidebar and CollapsedSidebarRail with zero chrome when absent", () => {
    const store = createWorkspaceStore({ demoMode: "preview" });
    const kernel = createDesktopKernel({ plugins: [], services: { store } });
    setDesktopKernel(kernel);

    const { unmount } = renderWithStore(<UnifiedSidebar isMac={false} />, store);
    expect(screen.queryByTestId("avatar-decorator-badge-1")).not.toBeInTheDocument();
    expect(screen.queryByTestId("plugin-slot-sidebar_section")).not.toBeInTheDocument();
    unmount();

    const decorator: AvatarDecoratorContribution<DesktopAvatarDecoratorContext, ReactNode> = {
      id: "active-work-badge",
      matches: (ctx) => ctx.roomId === 1,
      getBadge: () => ({ count: 4, label: "4 active items", tone: "accent", active: true }),
      renderPopover: (ctx) => <div data-testid="decorator-popover-body">Popover for {ctx.label}</div>,
    };

    kernel.registerPlugin({
      manifest: {
        id: "avatar-ext",
        name: "Avatar Ext",
        version: "0.1.0",
        description: "Decorates room 1 avatar",
        platforms: ["desktop"],
        capabilities: ["services"],
      },
      setup(ctx) {
        ctx.registerContribution(CONTRIBUTION_POINT_AVATAR_DECORATORS, decorator.id, decorator, 20);
      },
    });

    const sidebarRender = renderWithStore(<UnifiedSidebar isMac={false} />, store);
    const badge = screen.getByTestId("avatar-decorator-badge-1");
    expect(badge).toHaveTextContent("4");
    fireEvent.click(badge);
    expect(screen.getByTestId("decorator-popover-body")).toBeInTheDocument();
    sidebarRender.unmount();

    // CollapsedSidebarRail peek also renders matching avatar decorators.
    renderWithStore(<CollapsedSidebarRail isMac={false} />, store);
    fireEvent.click(screen.getByTestId("rail-peek-trigger"));
    expect(screen.getByTestId("peek-avatar-decorator-badge-1")).toHaveTextContent("4");
  });

  it("wires messageDecorators and chat_message_action slot in MessageBubble with fault isolation", () => {
    const store = createWorkspaceStore({ demoMode: "preview" });
    const kernel = createDesktopKernel({ plugins: [], services: { store } });
    setDesktopKernel(kernel);

    const msg: ChatMsg = {
      id: 77,
      mine: false,
      text: "Hello from core chat",
      time: "10:00",
      at: "2026-12-06T10:00:00Z",
    };
    const eventMsg: ChatMsg = {
      id: 78,
      mine: false,
      text: "Custom compact event",
      time: "10:01",
      at: "2026-12-06T10:01:00Z",
    };

    const baseProps = {
      authorLabel: "OpenSecond",
      isPinned: false,
      isHighlighted: false,
      roomId: 1,
      onReply: vi.fn(),
      onJumpToMessage: vi.fn(),
      onPinToggle: vi.fn().mockResolvedValue(undefined),
      onOpenReport: vi.fn(),
      onOpenTrace: vi.fn(),
      onNavigate: vi.fn(),
      onOpenExternal: vi.fn(),
    };

    // With zero decorators, zero extra DOM is rendered.
    const { unmount } = renderWithStore(<MessageBubble {...baseProps} message={msg} />, store);
    expect(screen.queryByTestId("message-decorator-footer-77")).not.toBeInTheDocument();
    expect(screen.queryByTestId("plugin-slot-chat_message_action")).not.toBeInTheDocument();
    unmount();

    const footerDecorator: MessageDecoratorContribution<DesktopMessageDecoratorContext, ReactNode> = {
      id: "footer-chip",
      matches: (ctx) => ctx.message.id === 77,
      renderFooter: (ctx) => <span data-testid="custom-msg-footer">Decorated #{ctx.message.id}</span>,
    };
    const rowDecorator: MessageDecoratorContribution<DesktopMessageDecoratorContext, ReactNode> = {
      id: "compact-row",
      matches: (ctx) => ctx.message.id === 78,
      renderRow: (ctx) => <span data-testid="custom-msg-row">Event: {ctx.message.text}</span>,
    };
    const throwingDecorator: MessageDecoratorContribution<DesktopMessageDecoratorContext, ReactNode> = {
      id: "faulty-dec",
      matches: () => {
        throw new Error("bad predicate");
      },
      renderFooter: () => <span>never</span>,
    };

    kernel.registerPlugin({
      manifest: {
        id: "msg-ext",
        name: "Message Ext",
        version: "0.1.0",
        description: "Decorates messages",
        platforms: ["desktop"],
        capabilities: ["services"],
      },
      setup(ctx) {
        ctx.registerContribution(CONTRIBUTION_POINT_MESSAGE_DECORATORS, footerDecorator.id, footerDecorator, 20);
        ctx.registerContribution(CONTRIBUTION_POINT_MESSAGE_DECORATORS, rowDecorator.id, rowDecorator, 30);
        ctx.registerContribution(CONTRIBUTION_POINT_MESSAGE_DECORATORS, throwingDecorator.id, throwingDecorator, 40);
      },
    });

    renderWithStore(
      <>
        <MessageBubble {...baseProps} message={msg} />
        <MessageBubble {...baseProps} message={eventMsg} />
      </>,
      store,
    );

    expect(screen.getByTestId("message-decorator-footer-77")).toBeInTheDocument();
    expect(screen.getByTestId("custom-msg-footer")).toHaveTextContent("Decorated #77");
    expect(screen.getByTestId("message-decorator-row-78")).toBeInTheDocument();
    expect(screen.getByTestId("custom-msg-row")).toHaveTextContent("Event: Custom compact event");
  });

  it("renders Composer with composer_action slot cleanly and emits zero DOM when unregistered", async () => {
    const store = createWorkspaceStore({ demoMode: "preview" });
    const kernel = createDesktopKernel({ plugins: [], services: { store } });
    setDesktopKernel(kernel);

    const { rerender } = renderWithStore(<Composer roomId={1} roomName="Main" isWorking={false} voiceSupported={false} />, store);
    expect(screen.queryByTestId("plugin-slot-composer_action")).not.toBeInTheDocument();

    kernel.registerPlugin({
      manifest: {
        id: "composer-ext",
        name: "Composer Ext",
        version: "0.1.0",
        description: "Adds a composer toolbar button",
        platforms: ["desktop"],
        serverManaged: false,
        capabilities: ["ui_slots"],
        uiSlots: [{ slot: "composer_action", slotId: "quick-insert", title: "Quick Insert", priority: 10 }],
      },
      setup(ctx) {
        ctx.registerSlot("quick-insert", () =>
          Promise.resolve({
            default: () => (
              <button type="button" data-testid="ext-composer-btn">
                Insert
              </button>
            ),
          }),
        );
      },
    });

    rerender(
      <ThemeProvider>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>
            <Composer roomId={1} roomName="Main" isWorking={false} voiceSupported={false} />
          </WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );

    await waitFor(() => {
      expect(screen.getByTestId("ext-composer-btn")).toBeInTheDocument();
    });
  });

  it("exports lifted generic UI primitives from design-system/index.ts", () => {
    const onTabChange = vi.fn();
    render(
      <ThemeProvider>
        <div>
          <WorkHeader
            title="Workspace"
            tabs={[
              { id: "one", label: "One" },
              { id: "two", label: "Two" },
            ]}
            active="one"
            onTabChange={onTabChange}
          />
          <NeedsYouHeader agentName="Lead" context="Review deployment" />
          <UndoStrip label="Approved" remainingSec={4} onUndo={vi.fn()} />
          <HoldToConfirmButton label="Hold to confirm" onConfirm={vi.fn()} />
        </div>
      </ThemeProvider>,
    );

    expect(screen.getByTestId("work-header")).toBeInTheDocument();
    fireEvent.click(screen.getByTestId("work-tab-two"));
    expect(onTabChange).toHaveBeenCalledWith("two");
    expect(screen.getByTestId("needs-you-card-header")).toBeInTheDocument();
    expect(screen.getByTestId("needs-you-undo-strip")).toBeInTheDocument();
    expect(screen.getByTestId("tier3-hold-btn")).toBeInTheDocument();
  });
});
