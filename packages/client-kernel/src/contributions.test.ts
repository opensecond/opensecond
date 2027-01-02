import { describe, expect, it } from "vitest";
import {
  CONTRIBUTION_POINT_AVATAR_DECORATORS,
  CONTRIBUTION_POINT_COMPOSER_MENTION_PROVIDERS,
  CONTRIBUTION_POINT_MESSAGE_DECORATORS,
  CONTRIBUTION_POINT_ROOM_HEADER_EXTENSIONS,
  CONTRIBUTION_POINT_ROOM_INSPECTOR_PANELS,
  CONTRIBUTION_POINT_ROOM_VIEW_OVERRIDES,
  createClientKernel,
  matchRouteAliasPattern,
  type AvatarDecoratorContribution,
  type ClientPlugin,
  type ComposerMentionItem,
  type ComposerMentionProviderContribution,
  type Disposable,
  type MessageDecoratorContribution,
  type RoomHeaderExtensionContribution,
  type RoomInspectorPanelContribution,
  type RoomViewOverrideContribution,
} from "./index";

describe("client-kernel Phase 3 contribution points & route alias matching", () => {
  it("matches static and parameterized route alias patterns", () => {
    expect(matchRouteAliasPattern("view/:id", "opensecond://view/42")).toEqual({ id: "42" });
    expect(matchRouteAliasPattern("section/overview", "/section/overview?tab=1#top")).toEqual({});
    expect(matchRouteAliasPattern("group/:groupId/item/:itemId", "group/alpha/item/hello%20world")).toEqual({
      groupId: "alpha",
      itemId: "hello world",
    });
    expect(matchRouteAliasPattern("view/:id", "view/42/extra")).toBeNull();
    expect(matchRouteAliasPattern("view/:id", "other/42")).toBeNull();
    expect(matchRouteAliasPattern("", "view/1")).toBeNull();
  });

  it("resolves roomViewOverrides, avatarDecorators, and messageDecorators ordered by priority and enablement", () => {
    const kernel = createClientKernel({ platform: "desktop" });

    const roomOverride: RoomViewOverrideContribution<{ roomId: number }, string> = {
      id: "alt-view",
      defaultMode: "grid",
      modes: [
        { id: "chat", label: "Chat" },
        { id: "grid", label: "Grid" },
      ],
      matches: (ctx) => ctx.roomId === 7,
      renderBody: (ctx, mode) => `room-${ctx.roomId}:${mode}`,
    };

    const avatarDecorator: AvatarDecoratorContribution<{ agentId: string }, string> = {
      id: "status-ring",
      matches: (ctx) => ctx.agentId === "bot-1",
      getBadge: () => ({ count: 3, tone: "accent", active: true }),
      renderRing: (ctx) => `ring:${ctx.agentId}`,
    };

    const messageDecorator: MessageDecoratorContribution<{ messageId: number }, string> = {
      id: "inline-footer",
      matches: (ctx) => ctx.messageId > 0,
      renderFooter: (ctx) => `footer:${ctx.messageId}`,
    };

    const plugin: ClientPlugin = {
      manifest: {
        id: "demo-ext",
        name: "Demo Extension",
        version: "0.1.0",
        description: "Demo extension registering generic Phase 3 contributions.",
        capabilities: ["routes"],
        routes: [
          {
            routeId: "demo.detail",
            title: "Demo Detail",
            aliases: ["demo/:id", "d/:id"],
          },
        ],
      },
      setup(ctx) {
        ctx.registerContribution(CONTRIBUTION_POINT_ROOM_VIEW_OVERRIDES, roomOverride.id, roomOverride, 20);
        ctx.registerContribution(CONTRIBUTION_POINT_AVATAR_DECORATORS, avatarDecorator.id, avatarDecorator, 15);
        ctx.registerContribution(CONTRIBUTION_POINT_MESSAGE_DECORATORS, messageDecorator.id, messageDecorator, 10);
        ctx.registerRoute("demo.detail", () => Promise.resolve({ default: "DetailView" }));
      },
    };

    kernel.registerPlugin(plugin);

    const overrides = kernel.resolveRoomViewOverrides<{ roomId: number }, string>();
    expect(overrides).toHaveLength(1);
    expect(overrides[0]?.value.matches({ roomId: 7 })).toBe(true);
    expect(overrides[0]?.value.renderBody({ roomId: 7 }, "grid")).toBe("room-7:grid");

    const avatars = kernel.resolveAvatarDecorators<{ agentId: string }, string>();
    expect(avatars).toHaveLength(1);
    expect(avatars[0]?.value.getBadge?.({ agentId: "bot-1" })).toEqual({ count: 3, tone: "accent", active: true });

    const msgDecs = kernel.resolveMessageDecorators<{ messageId: number }, string>();
    expect(msgDecs).toHaveLength(1);
    expect(msgDecs[0]?.value.renderFooter?.({ messageId: 9 })).toBe("footer:9");

    const aliasMatch = kernel.resolveRouteByAlias("opensecond://demo/99");
    expect(aliasMatch?.pluginId).toBe("demo-ext");
    expect(aliasMatch?.routeId).toBe("demo.detail");
    expect(aliasMatch?.params).toEqual({ id: "99" });
    expect(aliasMatch?.entry?.declaration.routeId).toBe("demo.detail");

    // Disabling the plugin hides all contributions and route aliases cleanly.
    kernel.disablePlugin("demo-ext");
    expect(kernel.resolveRoomViewOverrides()).toHaveLength(0);
    expect(kernel.resolveAvatarDecorators()).toHaveLength(0);
    expect(kernel.resolveMessageDecorators()).toHaveLength(0);
    expect(kernel.resolveRouteByAlias("opensecond://demo/99")).toBeUndefined();
  });

  it("resolves route aliases declared on lazy unactivated plugins", () => {
    const kernel = createClientKernel({ platform: "mobile" });
    kernel.registerLazyPlugin(
      {
        id: "lazy-ext",
        name: "Lazy Extension",
        version: "0.1.0",
        description: "Lazy extension with deep-link aliases.",
        capabilities: ["routes"],
        routes: [
          {
            routeId: "lazy.item",
            title: "Lazy Item",
            aliases: ["item/:itemId"],
          },
        ],
        activationEvents: ["onRoute:lazy.item"],
      },
      () =>
        Promise.resolve({
          manifest: {
            id: "lazy-ext",
            name: "Lazy Extension",
            version: "0.1.0",
            description: "Lazy extension with deep-link aliases.",
            capabilities: ["routes"],
            routes: [{ routeId: "lazy.item", title: "Lazy Item", aliases: ["item/:itemId"] }],
            activationEvents: ["onRoute:lazy.item"],
          },
        }),
    );

    const match = kernel.resolveRouteByAlias("opensecond://item/abc-123");
    expect(match).toEqual({
      pluginId: "lazy-ext",
      routeId: "lazy.item",
      params: { itemId: "abc-123" },
      declaration: {
        routeId: "lazy.item",
        title: "Lazy Item",
        aliases: ["item/:itemId"],
      },
    });
  });

  it("registers, resolves, disables, and disposes composerMentionProviders, roomHeaderExtensions, and roomInspectorPanels", () => {
    const kernel = createClientKernel({ platform: "desktop" });

    interface RoomCtx {
      readonly roomId: number;
      readonly kind: "direct" | "group";
    }

    const alphaItems: readonly ComposerMentionItem[] = [
      { id: "m-1", label: "Alpha Helper", handle: "alpha", subtitle: "Primary", badge: "active", meta: { rank: 1 } },
      { id: "m-2", label: "Beta Helper", handle: "beta" },
    ];

    const primaryMentionProvider: ComposerMentionProviderContribution<RoomCtx, string> = {
      id: "mention-primary",
      priority: 30,
      matches: (ctx) => ctx.kind === "group",
      getItems: (_ctx, query) => alphaItems.filter((item) => item.handle.includes(query.toLowerCase())),
      renderChip: (item, ctx) => `chip:${ctx.roomId}:@${item.handle}`,
      renderQuickCreate: (ctx, query) => `create:${ctx.roomId}:${query}`,
    };

    const slashMentionProvider: ComposerMentionProviderContribution<RoomCtx, string> = {
      id: "mention-slash",
      trigger: "#",
      priority: 10,
      matches: () => true,
      getItems: (_ctx, query) => [{ id: "ref-1", label: `Ref ${query}`, handle: `ref-${query}` }],
    };

    const headerExtHigh: RoomHeaderExtensionContribution<RoomCtx, string> = {
      id: "header-status",
      priority: 25,
      matches: (ctx) => ctx.roomId === 42,
      render: (ctx) => `header:${ctx.roomId}`,
    };

    const headerExtLow: RoomHeaderExtensionContribution<RoomCtx, string> = {
      id: "header-secondary",
      priority: 5,
      matches: () => true,
      render: (ctx) => `secondary:${ctx.roomId}`,
    };

    const inspectorPanelPrimary: RoomInspectorPanelContribution<RoomCtx, string> = {
      id: "panel-details",
      title: "Details",
      priority: 40,
      matches: (ctx) => ctx.kind === "group",
      render: (ctx) => `panel:details:${ctx.roomId}`,
    };

    const inspectorPanelSecondary: RoomInspectorPanelContribution<RoomCtx, string> = {
      id: "panel-activity",
      title: "Activity",
      priority: 15,
      matches: () => true,
      render: (ctx) => `panel:activity:${ctx.roomId}`,
    };

    let mentionDisposable: Disposable | undefined;
    let headerDisposable: Disposable | undefined;
    let panelDisposable: Disposable | undefined;

    const primaryPlugin: ClientPlugin = {
      manifest: {
        id: "primary-ext",
        name: "Primary Extension",
        version: "0.1.0",
        description: "Registers composer mentions, room header extensions, and room inspector panels.",
        capabilities: [],
      },
      setup(ctx) {
        mentionDisposable = ctx.registerContribution(
          CONTRIBUTION_POINT_COMPOSER_MENTION_PROVIDERS,
          primaryMentionProvider.id,
          primaryMentionProvider,
          primaryMentionProvider.priority,
        );
        headerDisposable = ctx.registerContribution(
          CONTRIBUTION_POINT_ROOM_HEADER_EXTENSIONS,
          headerExtHigh.id,
          headerExtHigh,
          headerExtHigh.priority,
        );
        panelDisposable = ctx.registerContribution(
          CONTRIBUTION_POINT_ROOM_INSPECTOR_PANELS,
          inspectorPanelPrimary.id,
          inspectorPanelPrimary,
          inspectorPanelPrimary.priority,
        );
      },
    };

    const secondaryPlugin: ClientPlugin = {
      manifest: {
        id: "secondary-ext",
        name: "Secondary Extension",
        version: "0.1.0",
        description: "Registers lower-priority sibling contributions.",
        capabilities: [],
      },
      setup(ctx) {
        ctx.registerContribution(
          CONTRIBUTION_POINT_COMPOSER_MENTION_PROVIDERS,
          slashMentionProvider.id,
          slashMentionProvider,
          slashMentionProvider.priority,
        );
        ctx.registerContribution(CONTRIBUTION_POINT_ROOM_HEADER_EXTENSIONS, headerExtLow.id, headerExtLow, headerExtLow.priority);
        ctx.registerContribution(
          CONTRIBUTION_POINT_ROOM_INSPECTOR_PANELS,
          inspectorPanelSecondary.id,
          inspectorPanelSecondary,
          inspectorPanelSecondary.priority,
        );
      },
    };

    kernel.registerPlugin(secondaryPlugin);
    kernel.registerPlugin(primaryPlugin);

    const groupCtx: RoomCtx = { roomId: 42, kind: "group" };
    const directCtx: RoomCtx = { roomId: 7, kind: "direct" };

    // Resolution via both typed helpers and generic resolveContributions respects priority ordering.
    const mentionEntries = kernel.resolveComposerMentionProviders<RoomCtx, string>();
    expect(mentionEntries.map((e) => e.id)).toEqual(["mention-primary", "mention-slash"]);
    expect(kernel.resolveContributions(CONTRIBUTION_POINT_COMPOSER_MENTION_PROVIDERS).map((e) => e.id)).toEqual([
      "mention-primary",
      "mention-slash",
    ]);
    expect(mentionEntries[0]?.value.trigger).toBeUndefined();
    expect(mentionEntries[0]?.value.matches(groupCtx)).toBe(true);
    expect(mentionEntries[0]?.value.matches(directCtx)).toBe(false);
    expect(mentionEntries[0]?.value.getItems(groupCtx, "alp")).toEqual([alphaItems[0]]);
    expect(mentionEntries[0]?.value.renderChip?.(alphaItems[0]!, groupCtx)).toBe("chip:42:@alpha");
    expect(mentionEntries[0]?.value.renderQuickCreate?.(groupCtx, "gamma")).toBe("create:42:gamma");
    expect(mentionEntries[1]?.value.trigger).toBe("#");

    const headerEntries = kernel.resolveRoomHeaderExtensions<RoomCtx, string>();
    expect(headerEntries.map((e) => e.id)).toEqual(["header-status", "header-secondary"]);
    expect(headerEntries[0]?.value.matches(groupCtx)).toBe(true);
    expect(headerEntries[0]?.value.matches(directCtx)).toBe(false);
    expect(headerEntries[0]?.value.render(groupCtx)).toBe("header:42");

    const panelEntries = kernel.resolveRoomInspectorPanels<RoomCtx, string>();
    expect(panelEntries.map((e) => e.id)).toEqual(["panel-details", "panel-activity"]);
    expect(panelEntries[0]?.value.title).toBe("Details");
    expect(panelEntries[0]?.value.matches(groupCtx)).toBe(true);
    expect(panelEntries[0]?.value.render(groupCtx)).toBe("panel:details:42");

    // Disabling a plugin immediately stops its contributions without affecting enabled siblings.
    kernel.disablePlugin("primary-ext");
    expect(kernel.resolveComposerMentionProviders().map((e) => e.id)).toEqual(["mention-slash"]);
    expect(kernel.resolveRoomHeaderExtensions().map((e) => e.id)).toEqual(["header-secondary"]);
    expect(kernel.resolveRoomInspectorPanels().map((e) => e.id)).toEqual(["panel-activity"]);

    // Re-enabling restores them immediately.
    kernel.enablePlugin("primary-ext");
    expect(kernel.resolveComposerMentionProviders().map((e) => e.id)).toEqual(["mention-primary", "mention-slash"]);
    expect(kernel.resolveRoomHeaderExtensions().map((e) => e.id)).toEqual(["header-status", "header-secondary"]);
    expect(kernel.resolveRoomInspectorPanels().map((e) => e.id)).toEqual(["panel-details", "panel-activity"]);

    // Disposing individual contribution handles removes each contribution cleanly.
    mentionDisposable?.dispose();
    expect(kernel.resolveComposerMentionProviders().map((e) => e.id)).toEqual(["mention-slash"]);
    headerDisposable?.dispose();
    expect(kernel.resolveRoomHeaderExtensions().map((e) => e.id)).toEqual(["header-secondary"]);
    panelDisposable?.dispose();
    expect(kernel.resolveRoomInspectorPanels().map((e) => e.id)).toEqual(["panel-activity"]);

    // Unregistering the remaining plugin disposes all of its contributions.
    expect(kernel.unregisterPlugin("secondary-ext")).toBe(true);
    expect(kernel.resolveComposerMentionProviders()).toHaveLength(0);
    expect(kernel.resolveRoomHeaderExtensions()).toHaveLength(0);
    expect(kernel.resolveRoomInspectorPanels()).toHaveLength(0);
  });
});
