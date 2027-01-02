import type { ClientPlugin, ClientPluginManifest } from "@opensecond/client-kernel";
import { AGENTS_MOBILE_ROUTE_IDS, createAgentsMobileManifest, type AgentsMobileRouteId } from "@opensecond/ext-agents/manifest";
import { createElement, lazy, Suspense } from "react";
import {
  HOST_MESSAGE_BLOCKS_TOKEN,
  MOBILE_SESSION_TOKEN,
  MOBILE_SYNC_ENGINE_TOKEN,
  type MobilePluginRouteComponent,
  type MobilePluginSlotComponent,
} from "../tokens";

/** Canonical route identifiers owned by the Mobile Agents extension (`@opensecond/ext-agents`). */
export const AGENTS_ROUTE_IDS = AGENTS_MOBILE_ROUTE_IDS;

const LazyAgentsRouteHost = lazy(async () => {
  const mod = await import("./runtime");
  return { default: mod.AgentsRouteHost };
});

const LazyAgentsSettingsSlotView = lazy(async () => {
  const mod = await import("./runtime");
  return { default: mod.AgentsSettingsSlotView };
});

const LazyAgentsDelegationBlockHost = lazy(async () => {
  const mod = await import("./runtime");
  return { default: mod.AgentsDelegationBlockHost };
});

function createRouteLoader(routeId: AgentsMobileRouteId): () => Promise<{ default: MobilePluginRouteComponent }> {
  return async () => {
    const RouteComponent: MobilePluginRouteComponent = ({ params, navigation, route, kernel }) => {
      if (!navigation && !route) return null;
      return createElement(Suspense, { fallback: null }, createElement(LazyAgentsRouteHost, { routeId, params, navigation, kernel }));
    };
    return { default: RouteComponent };
  };
}

/**
 * Canonical Mobile manifest for `@opensecond/ext-agents`.
 * Defaults to `serverManaged: true` and `defaultEnabled: false` so brand-new Minimal Core installs stay
 * completely free of Bots & Teammates chrome until enabled.
 */
export const agentsManifest: ClientPluginManifest = createAgentsMobileManifest({
  dependsOn: ["rooms"],
});

/** Thin lazy Mobile host adapter backed by `@opensecond/ext-agents/mobile` + `@opensecond/ext-agents/api`. */
export const agentsPlugin: ClientPlugin = {
  manifest: agentsManifest,
  hooks: {
    onServerChange(ctx) {
      ctx.getService(MOBILE_SYNC_ENGINE_TOKEN);
    },
    onSignOut(ctx) {
      ctx.getService(MOBILE_SESSION_TOKEN);
    },
  },
  setup(ctx) {
    // 1. Dynamic routes & deep-link aliases (`Agents`, `AgentDetail`, `AgentInfo`, `AgentThinking`, `ImportTeammate`)
    for (const routeId of Object.values(AGENTS_MOBILE_ROUTE_IDS)) {
      ctx.addDisposable(ctx.registerRoute<MobilePluginRouteComponent>(routeId, createRouteLoader(routeId)));
    }

    // 2. Settings UI slot
    ctx.registerSlot<MobilePluginSlotComponent>("agents-settings", async () => {
      const SlotView: MobilePluginSlotComponent = ({ context }) => {
        if (!context || !("navigation" in context) || !context.navigation) return null;
        return createElement(Suspense, { fallback: null }, createElement(LazyAgentsSettingsSlotView, { context }));
      };
      return { default: SlotView };
    });

    // 3. Message block renderer (`delegation_group`)
    const messageBlocks = ctx.getService(HOST_MESSAGE_BLOCKS_TOKEN);
    if (messageBlocks) {
      ctx.addDisposable(
        messageBlocks.register("delegation_group", (block, blockCtx) =>
          createElement(
            Suspense,
            { fallback: null },
            createElement(LazyAgentsDelegationBlockHost, {
              block,
              context: blockCtx as Readonly<Record<string, unknown>> | undefined,
            }),
          ),
        ),
      );
    }
  },
};
