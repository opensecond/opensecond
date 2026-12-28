import type { ClientPlugin, ClientPluginManifest } from "@opensecond/client-kernel";
import { LIVE_SCREEN_ROUTE_ID, createCloudVmExtension } from "@opensecond/ext-cloud-vm";
import { createElement, lazy, useMemo } from "react";
import type { RootScreenProps } from "@/navigation/types";
import { MOBILE_API_TOKEN, MOBILE_SESSION_TOKEN, type MobilePluginRouteComponent, type MobilePluginSlotComponent } from "../tokens";

const LazyLiveScreenScreen = lazy(async () => {
  const [{ LiveScreenScreen }, { logError }, { api }, { useCloudVmMobileUiKit }] = await Promise.all([
    import("@opensecond/ext-cloud-vm/mobile"),
    import("@/log"),
    import("@/services"),
    import("../mobileHostUiKit"),
  ]);
  function LiveScreenRouteAdapter({
    navigation,
    route,
  }: {
    readonly navigation: RootScreenProps<"LiveScreen">["navigation"];
    readonly route: RootScreenProps<"LiveScreen">["route"];
  }) {
    const ui = useCloudVmMobileUiKit();
    const { vmId, hostname } = route.params;
    const hostNavigation = useMemo(() => ({ goBack: () => navigation.goBack() }), [navigation]);
    return createElement(LiveScreenScreen, {
      vmId,
      hostname,
      ui,
      navigation: hostNavigation,
      createScreenSession: (request) => api.liveScreen.create(request),
      sendScreenSignal: (sessionId, request) => api.liveScreen.signal(sessionId, request),
      takeoverScreenSession: (sessionId, request) => api.liveScreen.takeover(sessionId, request),
      handbackScreenSession: (sessionId, request) => api.liveScreen.handback(sessionId, request),
      closeScreenSession: (sessionId) => api.liveScreen.close(sessionId),
      onError: (context, error) => logError(context, error),
    });
  }
  return { default: LiveScreenRouteAdapter };
});

function hasVmIdParams(value: unknown): value is RootScreenProps<"LiveScreen">["route"]["params"] {
  return Boolean(value && typeof value === "object" && "vmId" in value && typeof (value as { vmId?: unknown }).vmId === "string");
}

function isLiveScreenRouteObject(route: unknown): route is RootScreenProps<"LiveScreen">["route"] {
  return Boolean(route && typeof route === "object" && "params" in route && hasVmIdParams((route as { params?: unknown }).params));
}

function isLiveScreenProps(
  context: Readonly<Record<string, unknown>> | undefined,
): context is { navigation: RootScreenProps<"LiveScreen">["navigation"]; route: RootScreenProps<"LiveScreen">["route"] } {
  return Boolean(context && "navigation" in context && "route" in context && context.navigation && isLiveScreenRouteObject(context.route));
}

const CloudVmLiveScreenSlot: MobilePluginSlotComponent = ({ context }) => {
  if (!isLiveScreenProps(context)) return null;
  return createElement(LazyLiveScreenScreen, { navigation: context.navigation, route: context.route });
};

const LiveScreenRouteView: MobilePluginRouteComponent = ({ navigation, route, params }) => {
  if (!navigation || !route || typeof route !== "object") return null;
  const resolvedRoute = isLiveScreenRouteObject(route) ? route : hasVmIdParams(params) ? { ...route, params } : null;
  if (!resolvedRoute) return null;
  return createElement(LazyLiveScreenScreen, {
    navigation: navigation as RootScreenProps<"LiveScreen">["navigation"],
    route: resolvedRoute as RootScreenProps<"LiveScreen">["route"],
  });
};

export const cloudVmPlugin: ClientPlugin = createCloudVmExtension<MobilePluginSlotComponent, MobilePluginRouteComponent>({
  manifest: {
    description: "Cloud VM controls and interactive live screen viewing.",
    platforms: ["mobile"],
    dependsOn: ["settings"],
    uiSlots: [
      {
        slot: "right_rail",
        slotId: "cloud-vm-live-screen",
        title: "Live Screen",
        route: LIVE_SCREEN_ROUTE_ID,
        priority: 70,
      },
    ],
    routes: [
      {
        routeId: LIVE_SCREEN_ROUTE_ID,
        title: "Live screen",
        presentation: "screen",
      },
    ],
  },
  slots: [
    {
      slotId: "cloud-vm-live-screen",
      loader: async () => ({ default: CloudVmLiveScreenSlot }),
    },
  ],
  routeLoader: async () => ({ default: LiveScreenRouteView }),
  onBackground(ctx) {
    ctx.getService(MOBILE_API_TOKEN);
  },
  onSignOut(ctx) {
    ctx.getService(MOBILE_SESSION_TOKEN);
  },
});

export const cloudVmManifest: ClientPluginManifest = cloudVmPlugin.manifest;
