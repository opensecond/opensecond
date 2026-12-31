import { createMemoryHostStorage, type HostNavigation } from "@opensecond/client-kernel/host";
import { NavigationContainer, createNavigationContainerRef } from "@react-navigation/native";
import { QueryClientProvider } from "@tanstack/react-query";
import { StatusBar } from "expo-status-bar";
import { useCallback, useMemo } from "react";
import { AppState, StyleSheet } from "react-native";
import { GestureHandlerRootView } from "react-native-gesture-handler";
import { KeyboardProvider } from "react-native-keyboard-controller";
import { SafeAreaProvider, useSafeAreaInsets } from "react-native-safe-area-context";
import { useStore } from "zustand";
import { AccountProvider } from "@/account/AccountProvider";
import { LiteTokenSync } from "@/account/LiteTokenSync";
import { AnswerPeekBanner } from "@/features/chat/AnswerPeekBanner";
import { UndoToast } from "@/features/needsYou/UndoToast";
import { groups, type GroupId } from "@/features/settings/entries";
import { inBackground } from "@/log";
import { RootStack, linking } from "@/navigation/RootStack";
import { navigationTheme } from "@/navigation/theme";
import type { RootStackParamList } from "@/navigation/types";
import { attachMobileLifecycleObservers, dispatchMobileLifecycle, initMobileKernel } from "@/plugins";
import {
  actionsStore,
  activeServerId,
  api,
  connectionStore,
  fallbackStore,
  healthStore,
  liveActivities,
  mobileTransport,
  networkMonitor,
  prefsStore,
  pushStore,
  roomSyncStore,
  serverHttp,
  sessionStore,
  stateSnapshot,
  syncEngine,
  themeStore,
} from "@/services";
import { answerPeekStore } from "@/state/answerPeek";
import { followAppFocus } from "@/state/appFocus";
import { usePrefs, useSession } from "@/state/hooks";
import { queryClient } from "@/state/query";
import { createAppResumeHandler } from "@/state/roomSync";
import { ThemeProvider, useTheme } from "@/theme";
import { currentTheme, shownTheme } from "@/state/theme";
import { reduceTransparencyStore } from "@/ui";

const navigationRef = createNavigationContainerRef<RootStackParamList>();
const SETTINGS_GROUPS = new Set<string>(groups);
const hostNavigation: HostNavigation = {
  openRoute(routeId, params) {
    if (!navigationRef.isReady()) return;
    navigationRef.navigate("ExtensionRoute", params ? { routeId, params: { ...params } } : { routeId });
  },
  openSettings(target) {
    if (!navigationRef.isReady()) return;
    const candidate = target.pane ?? target.section;
    if (candidate && SETTINGS_GROUPS.has(candidate)) {
      navigationRef.navigate("SettingsGroup", { group: candidate as GroupId });
      return;
    }
    navigationRef.navigate("Settings");
  },
  goBack() {
    if (navigationRef.isReady() && navigationRef.canGoBack()) {
      navigationRef.goBack();
    }
  },
};

followAppFocus();
initMobileKernel({
  api,
  http: serverHttp,
  hostStorage: createMemoryHostStorage(),
  hostNavigation,
  syncEngine,
  session: sessionStore,
  connection: connectionStore,
  prefs: prefsStore,
  theme: themeStore,
  push: pushStore,
  health: healthStore,
  liveActivities,
});
attachMobileLifecycleObservers({
  sessionStore,
  fallbackStore,
  connectionStore,
  roomSyncStore,
  getActiveServerId: activeServerId,
  getNetworkKind: () => networkMonitor.getSnapshot()?.kind,
});
inBackground(networkMonitor.start(), "App: network monitor");
inBackground(sessionStore.getState().start(), "App: start");
// Boot plugin lifecycle hooks (including Health's launch listener when Share Health is on).
inBackground(dispatchMobileLifecycle({ type: "boot", serverId: activeServerId() }), "App: kernel boot");
// Live activities' tokens are listened for from launch too: the server's push that starts one wakes the app for its token.
inBackground(liveActivities.start(), "App: live activities");
// The server's health is checked only while the app is in front (src/state/fallback.ts).
fallbackStore.getState().foreground(AppState.currentState === "active");
mobileTransport.foreground(AppState.currentState === "active");
roomSyncStore.getState().setSsePaused(AppState.currentState === "background");
const handleAppResume = createAppResumeHandler({
  initiallyBackgrounded: AppState.currentState === "background",
  onBackground: () => {
    roomSyncStore.getState().setSsePaused(true);
    syncEngine.setForeground(false);
    inBackground(dispatchMobileLifecycle({ type: "background" }), "App: kernel background");
  },
  onResumeFromBackground: () => {
    roomSyncStore.getState().setSsePaused(false);
    roomSyncStore.getState().bumpReconnectAll();
    syncEngine.setForeground(true);
  },
  onActive: () => {
    if (!pushStore.getState().registered) inBackground(pushStore.getState().sync(), "App: sync");
    inBackground(dispatchMobileLifecycle({ type: "foreground" }), "App: kernel foreground");
    inBackground(mobileTransport.onForeground(), "App: foreground liveness");
  },
});
// Leaving the app sends a held action at once instead of after its undo window; backgrounding pauses SSE so iOS never
// leaves a half-open socket pretending to be connected; coming back probes transport liveness, reconnects SSE and refreshes active room state.
AppState.addEventListener("change", (state) => {
  const active = state === "active";
  fallbackStore.getState().foreground(active);
  if (!active) {
    mobileTransport.foreground(false);
    actionsStore.getState().flush();
  }
  handleAppResume(state);
});

function Navigation() {
  const theme = useTheme();
  const navTheme = useMemo(() => navigationTheme(theme), [theme]);
  const insets = useSafeAreaInsets();
  const peekEvent = useStore(answerPeekStore, (s) => s.event);
  const handleOpenPeekRoom = useCallback((roomId: number) => {
    roomSyncStore.getState().bumpRevealNewest(roomId);
    prefsStore.getState().setRoom(roomId);
    if (navigationRef.isReady()) {
      navigationRef.navigate("Chat", { room: roomId });
    }
  }, []);
  const handleDismissPeek = useCallback(() => {
    answerPeekStore.getState().dismiss();
  }, []);
  return (
    <>
      <StatusBar style={theme.scheme === "dark" ? "light" : "dark"} />
      <NavigationContainer ref={navigationRef} theme={navTheme} linking={linking}>
        <RootStack />
      </NavigationContainer>
      <AnswerPeekBanner event={peekEvent} topOffset={insets.top} onOpenRoom={handleOpenPeekRoom} onDismiss={handleDismissPeek} />
      <UndoToast />
    </>
  );
}

export default function App() {
  const themeCache = usePrefs((s) => s.themeCache);
  const theme = usePrefs((s) => s.theme);
  const look = usePrefs((s) => s.look);
  const light = usePrefs((s) => s.light);
  const page = useMemo(() => currentTheme({ themeCache, theme }), [themeCache, theme]);
  const shown = useMemo(() => shownTheme(page, { look, light }), [page, look, light]);
  // What the app opens on is read before its first screen, so that screen is the conversation and not a spinner.
  const restored = useStore(stateSnapshot.ready, (s) => s.ready);
  // Until secure storage is read, nothing knows yet whether to show sign-in or the app; until Reduce Transparency is,
  // whether its bars and message box may be see-through.
  const starting = useSession((s) => s.status === "starting");
  const transparencyKnown = useStore(reduceTransparencyStore, (s) => s.known);
  return (
    <GestureHandlerRootView style={styles.root}>
      <SafeAreaProvider>
        <KeyboardProvider>
          <QueryClientProvider client={queryClient}>
            <AccountProvider>
              <LiteTokenSync />
              <ThemeProvider appearance={shown.appearance} tokens={page.tokens} choice={shown.choice}>
                {starting || !restored || !transparencyKnown ? null : <Navigation />}
              </ThemeProvider>
            </AccountProvider>
          </QueryClientProvider>
        </KeyboardProvider>
      </SafeAreaProvider>
    </GestureHandlerRootView>
  );
}

const styles = StyleSheet.create({
  root: { flex: 1 },
});
