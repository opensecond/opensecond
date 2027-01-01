import { describe, expect, it } from "vitest";
import {
  CONTRIBUTION_POINT_AVATAR_DECORATORS,
  CONTRIBUTION_POINT_MESSAGE_DECORATORS,
  CONTRIBUTION_POINT_ROOM_VIEW_OVERRIDES,
  createClientKernel,
  matchRouteAliasPattern,
  type AvatarDecoratorContribution,
  type ClientPlugin,
  type MessageDecoratorContribution,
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
});
