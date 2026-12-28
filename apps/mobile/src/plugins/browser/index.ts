import type { ClientPlugin, ClientPluginManifest } from "@opensecond/client-kernel";
import { BROWSER_ROUTE_ID, createBrowserExtension } from "@opensecond/ext-browser";
import { createElement, lazy, useCallback, useMemo } from "react";
import type { RootScreenProps } from "@/navigation/types";
import { MOBILE_API_TOKEN, MOBILE_SESSION_TOKEN, type MobilePluginRouteComponent, type MobilePluginSlotComponent } from "../tokens";

const LazyBrowserScreen = lazy(async () => {
  const [
    { useQuery, useQueryClient },
    { BrowserScreen },
    { EMPTY_BROWSER_INFO, isMine },
    { useBrowserDevice },
    { useBrowserInput },
    { inBackground },
    { api },
    { usePrefs },
    { useOpenSecondState },
    { queryKeys },
    { toMobileHostNavigation, useBrowserMobileUiKit },
  ] = await Promise.all([
    import("@tanstack/react-query"),
    import("@opensecond/ext-browser/mobile"),
    import("@opensecond/ext-browser/model"),
    import("@/features/browser/browserDevice"),
    import("@/features/browser/useBrowserInput"),
    import("@/log"),
    import("@/services"),
    import("@/state/hooks"),
    import("@/state/queries"),
    import("@/state/query"),
    import("../mobileHostUiKit"),
  ]);
  function BrowserRouteAdapter({ navigation }: { readonly navigation: RootScreenProps<"Browser">["navigation"] }) {
    const uiKit = useBrowserMobileUiKit();
    const hostNavigation = useMemo(() => toMobileHostNavigation(navigation), [navigation]);
    const room = usePrefs((s) => s.room);
    const state = useOpenSecondState(room);
    const info = state.data?.browser ?? EMPTY_BROWSER_INFO;
    const device = useBrowserDevice();
    const mine = isMine(info, device);
    const client = useQueryClient();

    const session = useQuery({
      queryKey: [...queryKeys.browserSession(device ?? ""), mine],
      queryFn: () => api.browser.session(device!),
      enabled: device !== null,
      retry: 1,
    });
    const { refetch: refetchSession } = session;
    const input = useBrowserInput();
    const { mutate } = input;
    const onInput = useCallback((next: Parameters<typeof mutate>[0]) => mutate(next), [mutate]);
    const onResetInputError = useCallback(() => input.reset(), [input]);
    const onRetrySession = useCallback(() => {
      inBackground(refetchSession(), "BrowserScreen: refetch session");
    }, [refetchSession]);
    const onUploadFile = useCallback(async (uri: string, name: string) => {
      await api.browser.upload(uri, name);
    }, []);
    const onFileUploaded = useCallback(() => {
      inBackground(client.invalidateQueries({ queryKey: queryKeys.allStates }), "BrowserScreen: invalidateQueries");
    }, [client]);
    const onPasteText = useCallback(async () => {
      const Clipboard = await import("expo-clipboard");
      return Clipboard.getStringAsync();
    }, []);

    return createElement(BrowserScreen, {
      uiKit,
      info,
      device,
      session: session.data,
      sessionError: session.isError,
      stateLoaded: state.data !== undefined,
      inputPending: input.isPending,
      inputError: input.error ? input.error.message : null,
      navigation: hostNavigation,
      onInput,
      onResetInputError,
      onRetrySession,
      onUploadFile,
      onFileUploaded,
      onPasteText,
    });
  }
  return { default: BrowserRouteAdapter };
});

function isBrowserScreenProps(
  context: Readonly<Record<string, unknown>> | undefined,
): context is { navigation: RootScreenProps<"Browser">["navigation"]; route: RootScreenProps<"Browser">["route"] } {
  return Boolean(context && "navigation" in context && "route" in context && context.navigation && context.route);
}

const BrowserLiveViewSlot: MobilePluginSlotComponent = ({ context }) => {
  if (!isBrowserScreenProps(context)) return null;
  return createElement(LazyBrowserScreen, { navigation: context.navigation });
};

const BrowserRouteView: MobilePluginRouteComponent = ({ navigation, route }) => {
  if (!navigation || !route) return null;
  return createElement(LazyBrowserScreen, {
    navigation: navigation as RootScreenProps<"Browser">["navigation"],
  });
};

export const browserPlugin: ClientPlugin = createBrowserExtension<MobilePluginSlotComponent, MobilePluginRouteComponent>({
  manifest: {
    description: "Live remote browser viewing and interactive handoff controls.",
    platforms: ["mobile"],
    dependsOn: ["chat"],
    uiSlots: [
      {
        slot: "chat_header_action",
        slotId: "browser-live-view",
        title: "Live browser",
        route: BROWSER_ROUTE_ID,
        priority: 80,
      },
    ],
    routes: [
      {
        routeId: BROWSER_ROUTE_ID,
        title: "OpenSecond's browser",
        presentation: "screen",
      },
    ],
  },
  slots: [
    {
      slotId: "browser-live-view",
      loader: async () => ({ default: BrowserLiveViewSlot }),
    },
  ],
  routeLoader: async () => ({ default: BrowserRouteView }),
  onBackground(ctx) {
    ctx.getService(MOBILE_API_TOKEN);
  },
  onSignOut(ctx) {
    ctx.getService(MOBILE_SESSION_TOKEN);
  },
});

export const browserManifest: ClientPluginManifest = browserPlugin.manifest;
