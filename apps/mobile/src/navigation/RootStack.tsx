import type { ClientKernel } from "@opensecond/client-kernel";
import type { LinkingOptions, getStateFromPath as DefaultGetStateFromPathFn } from "@react-navigation/native";
import { createNativeStackNavigator, type NativeStackHeaderProps, type NativeStackNavigationOptions } from "@react-navigation/native-stack";
import { Platform } from "react-native";
import { linkSchemes } from "@/config";
import { accountConfig } from "@/config/account";
import { AboutYouScreen } from "@/features/aboutYou/AboutYouScreen";
import { AgentDetailScreen } from "@/features/agents/AgentDetailScreen";
import { AgentInfoScreen } from "@/features/agents/AgentInfoScreen";
import { AgentThinkingScreen } from "@/features/agents/AgentThinkingScreen";
import { AgentsScreen } from "@/features/agents/AgentsScreen";
import { TeamDrawerScreen } from "@/features/agents/TeamDrawerScreen";
import { ApprovalScreen } from "@/features/approvals/ApprovalScreen";
import { ApprovalsScreen } from "@/features/approvals/ApprovalsScreen";
import { AppsScreen } from "@/features/apps/AppsScreen";
import { ImportTeammateScreen } from "@/features/team/ImportTeammateScreen";
import { NeedsYouScreen } from "@/features/needsYou/NeedsYouScreen";
import { FactScreen } from "@/features/aboutYou/FactScreen";
import { aboutYouTitle } from "@/features/aboutYou/facts";
import { AddServerScreen, SignInScreen } from "@/features/auth/SignInScreen";
import { ChatScreen } from "@/features/chat/ChatScreen";
import { GroupInfoScreen } from "@/features/chat/GroupInfoScreen";
import { RoomsScreen } from "@/features/chat/RoomsScreen";
import { ThreadsScreen } from "@/features/chat/ThreadsScreen";
import { IssueDetailScreen } from "@/features/issues/IssueDetailScreen";
import { OlderIssuesScreen } from "@/features/issues/OlderIssuesScreen";
import { CredentialsScreen } from "@/features/ember/CredentialsScreen";
import { EmberModelScreen } from "@/features/ember/EmberModelScreen";
import { AddProviderScreen } from "@/features/providers/AddProviderScreen";
import { EditProviderScreen } from "@/features/providers/EditProviderScreen";
import { FailoverHistoryScreen } from "@/features/providers/FailoverHistoryScreen";
import { PoolEditorScreen } from "@/features/providers/PoolEditorScreen";
import { ProviderDetailScreen } from "@/features/providers/ProviderDetailScreen";
import { ProvidersScreen } from "@/features/providers/ProvidersScreen";
import { FileScreen } from "@/features/files/FileScreen";
import { MachinesScreen } from "@/features/machines/MachinesScreen";
import { MoreScreen } from "@/features/more/MoreScreen";
import { NotificationsSettingsScreen } from "@/features/notifications/NotificationsSettingsScreen";
import { RoomNotificationsScreen } from "@/features/notifications/RoomNotificationsScreen";
import { RunOnDeviceScreen } from "@/features/tasks/RunOnDeviceScreen";
import { groupName } from "@/features/settings/entries";
import { SettingsGroupScreen } from "@/features/settings/SettingsGroupScreen";
import { SettingsScreen } from "@/features/settings/SettingsScreen";
import { AreaScreen } from "@/features/tasks/AreaScreen";
import { ProjectScreen } from "@/features/tasks/ProjectScreen";
import { RenameTaskScreen } from "@/features/tasks/RenameTaskScreen";
import { TasksScreen } from "@/features/tasks/TasksScreen";
import { TodayScreen } from "@/features/tasks/TodayScreen";
import { shouldShowSignIn } from "@/features/account/onboardingGate";
import { PluginRouteScreen, mobileKernel } from "@/plugins";
import { createNotificationLinking } from "@/push/native";
import { forceRefreshRoom } from "@/services";
import { useLite, useSession } from "@/state/hooks";
import { handleNotificationOpen } from "@/state/roomSync";
import { useTheme } from "@/theme";
import { SessionRedirectScreen, TaskRedirectScreen } from "./LegacyThreadRedirect";
import { resolveExtensionAliasRoute } from "./opensecondLink";
import { Tabs } from "./Tabs";
import { TEAMMATE_IMPORT_PATH } from "./teammateLink";
import { TopBar } from "./TopBar";
import type { RootScreenProps, RootStackParamList } from "./types";

const Stack = createNativeStackNavigator<RootStackParamList>();

function FocusRouteScreen({ navigation, route }: RootScreenProps<"Focus">) {
  return <PluginRouteScreen routeId="Focus" fallbackTitle="Focus is unavailable" navigation={navigation} route={route} />;
}

function BrowserRouteScreen({ navigation, route }: RootScreenProps<"Browser">) {
  return (
    <PluginRouteScreen
      routeId="Browser"
      fallbackTitle="Browser is unavailable"
      navigation={navigation}
      route={route}
      params={route.params}
    />
  );
}

function LiveScreenRouteScreen({ navigation, route }: RootScreenProps<"LiveScreen">) {
  return (
    <PluginRouteScreen
      routeId="LiveScreen"
      fallbackTitle="Live screen is unavailable"
      navigation={navigation}
      route={route}
      params={route.params}
    />
  );
}

function DiaryRouteScreen({ navigation, route }: RootScreenProps<"Diary">) {
  return (
    <PluginRouteScreen routeId="Diary" fallbackTitle="Diary is unavailable" navigation={navigation} route={route} params={route.params} />
  );
}

function QuickNoteRouteScreen({ navigation, route }: RootScreenProps<"QuickNote">) {
  return (
    <PluginRouteScreen
      routeId="QuickNote"
      fallbackTitle="Quick note is unavailable"
      navigation={navigation}
      route={route}
      params={route.params}
    />
  );
}

function ExtensionRouteScreen({ navigation, route }: RootScreenProps<"ExtensionRoute">) {
  return (
    <PluginRouteScreen
      routeId={route.params.routeId}
      params={route.params.params}
      fallbackTitle={route.params.title}
      navigation={navigation}
      route={route}
    />
  );
}

/**
 * Chat is a pushed stack screen (never a sibling tab) so iOS left-edge swipe-back returns interactively to Home or the
 * parent room. `fullScreenGestureEnabled: false` restricts the native pop gesture to the left edge so mid-screen
 * rightward drags still trigger message swipe-to-reply on iOS 26 as well as earlier iOS versions. The chat list is
 * inverted, so `scrollEdgeEffects` turns off iOS 26's scroll-edge fade over it.
 */
export const CHAT_SCREEN_OPTIONS: NativeStackNavigationOptions = {
  headerShown: false,
  gestureEnabled: true,
  fullScreenGestureEnabled: false,
  scrollEdgeEffects: { top: "hidden", bottom: "hidden" },
};

/**
 * Tab-style transition when opening the main agent from the floating bottom bar: a crisp cross-fade (no horizontal
 * slide-from-right push or slide-to-right pop) while keeping left-edge swipe-back and Chat chrome intact.
 */
export const CHAT_TAB_SCREEN_OPTIONS: NativeStackNavigationOptions = {
  ...CHAT_SCREEN_OPTIONS,
  animation: "fade",
  animationDuration: 150,
};

export function chatScreenOptions({ route }: { route: { params?: RootStackParamList["Chat"] } }): NativeStackNavigationOptions {
  return route.params?.fromTab ? CHAT_TAB_SCREEN_OPTIONS : CHAT_SCREEN_OPTIONS;
}

export const MORE_SCREEN_OPTIONS: NativeStackNavigationOptions = {
  title: "Profile",
  headerShown: false,
  gestureEnabled: true,
};

export const THREADS_SCREEN_OPTIONS: NativeStackNavigationOptions = {
  title: "Threads",
  headerShown: false,
  gestureEnabled: true,
};

/** Waiting contains horizontal Choose carousels and hold-to-confirm controls; restrict pop to the left edge. */
export const WAITING_SCREEN_OPTIONS: NativeStackNavigationOptions = {
  title: "Waiting",
  headerShown: false,
  gestureEnabled: true,
  fullScreenGestureEnabled: false,
};

/** Live browser streams an interactive remote Chrome WebView; restrict pop to the left edge. */
export const BROWSER_SCREEN_OPTIONS: NativeStackNavigationOptions = {
  title: "OpenSecond's browser",
  headerShown: false,
  gestureEnabled: true,
  fullScreenGestureEnabled: false,
};

/** Cloud VM Live Screen is an interactive viewer; restrict pop to the left edge. */
export const LIVE_SCREEN_OPTIONS: NativeStackNavigationOptions = {
  title: "Live screen",
  gestureEnabled: true,
  fullScreenGestureEnabled: false,
};

/** File viewer hosts pinch/pan images and sandboxed HTML reports; restrict pop to the left edge. */
export const FILE_SCREEN_OPTIONS: NativeStackNavigationOptions = {
  gestureEnabled: true,
  fullScreenGestureEnabled: false,
};

/**
 * The account's screen, in builds with the account on; null in the others. Chosen on the literal env var, as
 * AccountProvider is, so that in builds without the account Clerk (which the screen uses) isn't bundled at all.
 */
const AccountScreen = process.env.EXPO_PUBLIC_OPENSECOND_CLERK_PUBLISHABLE_KEY
  ? // eslint-disable-next-line @typescript-eslint/no-require-imports -- a require the bundler can drop, unlike an import
    (require("../features/account/AccountScreen") as typeof import("../features/account/AccountScreen")).AccountScreen
  : null;

function loadDefaultGetStateFromPath(): typeof DefaultGetStateFromPathFn {
  // eslint-disable-next-line @typescript-eslint/no-require-imports -- lazy require keeps Node RootStack tests free of native navigation globals
  return (require("@react-navigation/native") as { getStateFromPath: typeof DefaultGetStateFromPathFn }).getStateFromPath;
}

/**
 * Resolves an incoming deep-link path against the built-in linking config first, then delegates
 * unmatched paths to registered extension route aliases via `ExtensionRoute` with `Tabs` beneath it.
 */
export function resolveLinkingStateFromPath(
  path: string,
  options?: Parameters<typeof DefaultGetStateFromPathFn>[1],
  kernel: Pick<ClientKernel, "resolveRouteByAlias"> = mobileKernel,
  getStateFromPathFn: typeof DefaultGetStateFromPathFn = loadDefaultGetStateFromPath(),
): ReturnType<typeof DefaultGetStateFromPathFn> {
  const resolved = getStateFromPathFn(path, options);
  if (resolved) return resolved;
  const aliasRoute = resolveExtensionAliasRoute(path, kernel);
  if (aliasRoute) {
    return {
      routes: [{ name: "Tabs" }, { name: "ExtensionRoute", params: aliasRoute }],
    };
  }
  return undefined;
}

/**
 * opensecond://chat?room=4 is what a push opens; tasks, sessions, and approvals
 * (opensecond://approvals, opensecond://approval/7) have links of their own, as do the diary (opensecond://diary), a quick
 * note (opensecond://note), what waits on you (opensecond://waiting), your apps (opensecond://apps) and a shared teammate
 * (opensecond://import/teammate/<slug>).
 */
export const linking: LinkingOptions<RootStackParamList> = {
  prefixes: [...linkSchemes],
  ...createNotificationLinking((event) => {
    handleNotificationOpen(event, {
      refreshRoom: (room, options) => forceRefreshRoom(room, options),
    });
  }),
  getStateFromPath: (path, options) => resolveLinkingStateFromPath(path, options),
  config: {
    initialRouteName: "Tabs",
    screens: {
      Tabs: { screens: { Home: "home", You: "you" } },
      Chat: { path: "chat", parse: { room: Number } },
      More: "more",
      Task: { path: "task/:id", parse: { id: Number } },
      Project: { path: "project/:id", parse: { id: Number } },
      Session: "session/:id",
      Browser: "browser",
      Machines: "machines",
      Approvals: "approvals",
      Approval: { path: "approval/:id", parse: { id: Number } },
      Diary: "diary",
      QuickNote: "note",
      Waiting: "waiting",
      Apps: "apps",
      ImportTeammate: TEAMMATE_IMPORT_PATH,
    },
  },
};

export function RootStack() {
  const { colors } = useTheme();
  const status = useSession((s) => s.status);
  const required = useSession((s) => s.required);
  const later = useSession((s) => s.later);
  const mobileFirstLite = useLite((s) => s.mobileFirstMode);
  const signIn = shouldShowSignIn({ status, required, later }, mobileFirstLite);
  // The account's screen, in builds that have one: from More, and from sign-in to find a machine to pair with.
  // Registered only when the account is on too: a key of white space alone requires the screen but mounts no Clerk.
  const account =
    AccountScreen && accountConfig ? <Stack.Screen name="Account" component={AccountScreen} options={{ title: "Account" }} /> : null;
  return (
    <Stack.Navigator
      screenOptions={{
        headerStyle: { backgroundColor: colors.surface },
        headerTintColor: colors.text,
        gestureEnabled: true,
        // Android: the same 48px tonal top bar as the tabs, with a back button (TopBar.tsx).
        ...(Platform.OS === "android" ? { header: (props: NativeStackHeaderProps) => <TopBar {...props} /> } : {}),
        contentStyle: { backgroundColor: colors.background },
        // iOS would title the back button after the screen below ("Tabs" from a task): the arrow alone says it.
        headerBackButtonDisplayMode: "minimal",
      }}
    >
      {signIn ? (
        <>
          <Stack.Screen name="SignIn" component={SignInScreen} options={{ headerShown: false }} />
          {account}
        </>
      ) : (
        <>
          <Stack.Screen name="Tabs" component={Tabs} options={{ headerShown: false }} />
          <Stack.Screen name="Chat" component={ChatScreen} options={chatScreenOptions} />
          <Stack.Screen name="IssueDetail" component={IssueDetailScreen} options={{ headerShown: false }} />
          <Stack.Screen name="OlderIssues" component={OlderIssuesScreen} options={{ headerShown: false }} />
          <Stack.Screen name="More" component={MoreScreen} options={MORE_SCREEN_OPTIONS} />
          <Stack.Screen name="Threads" component={ThreadsScreen} options={THREADS_SCREEN_OPTIONS} />
          <Stack.Screen name="GroupInfo" component={GroupInfoScreen} options={{ headerShown: false, title: "Group info" }} />
          <Stack.Screen name="AgentInfo" component={AgentInfoScreen} options={{ headerShown: false, title: "Agent info" }} />
          <Stack.Screen name="AgentThinking" component={AgentThinkingScreen} options={{ headerShown: false, title: "How it thinks" }} />
          <Stack.Screen
            name="Rooms"
            component={RoomsScreen}
            // A sheet from the bottom at 60% of the screen that pulls up to full height.
            options={{
              title: "Channels",
              presentation: "formSheet",
              headerShown: false,
              sheetAllowedDetents: [0.6, 1],
              sheetGrabberVisible: true,
              sheetCornerRadius: 28,
              // iOS: the sheet's own material shows through (Liquid Glass on iOS 26); the rows stay readable on it.
              // Android's sheet has no material of its own: the color here is its surface (rounded at the top), so it
              // must be solid or the chat shows through the rows.
              contentStyle: { backgroundColor: Platform.OS === "ios" ? "transparent" : colors.surface },
            }}
          />
          {/* What waits on you, a card at a time, over the home list. A modal that floats its own chrome hides the stack's
              header here, never with setOptions: on iOS a modal's header is part of how it is presented, and one hidden
              after that stays on screen above the floating bar (RootStack.test.tsx holds every such modal to it). */}
          <Stack.Screen name="Waiting" component={NeedsYouScreen} options={WAITING_SCREEN_OPTIONS} />
          <Stack.Screen name="TaskList" component={TasksScreen} options={{ title: "Tasks" }} />
          <Stack.Screen name="Apps" component={AppsScreen} options={{ title: "Apps", headerShown: false }} />
          <Stack.Screen name="TeamDrawer" component={TeamDrawerScreen} options={{ title: "Teammates", headerShown: false }} />
          <Stack.Screen
            name="ImportTeammate"
            component={ImportTeammateScreen}
            options={{ title: "Add a teammate", presentation: "modal" }}
          />
          <Stack.Screen name="Task" component={TaskRedirectScreen} options={{ title: "Thread" }} />
          <Stack.Screen name="Project" component={ProjectScreen} options={{ title: "Project" }} />
          <Stack.Screen name="Area" component={AreaScreen} options={{ title: "Area" }} />
          <Stack.Screen name="Today" component={TodayScreen} options={{ title: "Today" }} />
          <Stack.Screen
            name="Session"
            component={SessionRedirectScreen}
            options={({ route }) => ({ title: route.params.title ?? "Thread" })}
          />
          <Stack.Screen name="RunOnDevice" component={RunOnDeviceScreen} options={{ title: "Run on device", presentation: "modal" }} />
          <Stack.Screen name="RenameTask" component={RenameTaskScreen} options={{ title: "Rename task", presentation: "modal" }} />
          <Stack.Screen name="Browser" component={BrowserRouteScreen} options={BROWSER_SCREEN_OPTIONS} />
          <Stack.Screen
            name="File"
            component={FileScreen}
            // Pushed viewer so iOS left-edge swipe-back closes it alongside the native back button; Share sits on the right.
            options={({ route }) => ({ ...FILE_SCREEN_OPTIONS, title: route.params.name })}
          />
          <Stack.Screen name="AboutYou" component={AboutYouScreen} options={{ title: aboutYouTitle }} />
          <Stack.Screen name="Fact" component={FactScreen} options={{ title: "Fix a fact", presentation: "modal" }} />
          <Stack.Screen name="Settings" component={SettingsScreen} options={{ title: "Settings", headerShown: false }} />
          <Stack.Screen
            name="AddServer"
            component={AddServerScreen}
            options={({ route }) => ({
              title: route.params.role === "server" ? "Link a computer" : "Pair with a device",
              presentation: "modal",
              headerShown: false,
            })}
          />
          <Stack.Screen
            name="SettingsGroup"
            component={SettingsGroupScreen}
            options={({ route }) => ({ title: groupName[route.params.group] })}
          />
          <Stack.Screen name="Credentials" component={CredentialsScreen} options={{ title: "What your assistant thinks with" }} />
          <Stack.Screen name="EmberModel" component={EmberModelScreen} options={{ title: "Assistant's model" }} />
          <Stack.Screen name="Agents" component={AgentsScreen} options={{ title: "Teammates", headerShown: false }} />
          <Stack.Screen
            name="AgentDetail"
            component={AgentDetailScreen}
            options={({ route }) => ({
              title: route.params.name ?? route.params.id,
              presentation: "formSheet",
              headerShown: false,
              sheetAllowedDetents: [0.92, 1],
              sheetGrabberVisible: true,
              sheetCornerRadius: 28,
              contentStyle: { backgroundColor: colors.background },
            })}
          />
          <Stack.Screen name="Providers" component={ProvidersScreen} options={{ title: "Providers" }} />
          <Stack.Screen
            name="PoolEditor"
            component={PoolEditorScreen}
            options={({ route }) => ({
              title: route.params?.id ? "Edit failover pool" : "New failover pool",
              presentation: "modal",
            })}
          />
          <Stack.Screen name="FailoverHistory" component={FailoverHistoryScreen} options={{ title: "Failover history" }} />
          <Stack.Screen
            name="ProviderDetail"
            component={ProviderDetailScreen}
            options={({ route }) => ({ title: route.params.label ?? route.params.id })}
          />
          <Stack.Screen name="AddProvider" component={AddProviderScreen} options={{ title: "Add provider", presentation: "modal" }} />
          <Stack.Screen
            name="EditProvider"
            component={EditProviderScreen}
            options={({ route }) => ({ title: `Edit ${route.params.label ?? route.params.id}`, presentation: "modal" })}
          />
          <Stack.Screen name="Focus" component={FocusRouteScreen} options={{ title: "Focus" }} />
          <Stack.Screen
            name="ExtensionRoute"
            component={ExtensionRouteScreen}
            options={({ route }) => ({
              title:
                route.params?.title ??
                (route.params?.routeId ? mobileKernel.resolveRoute(route.params.routeId)?.declaration.title : undefined) ??
                route.params?.routeId ??
                "Extension",
            })}
          />
          <Stack.Screen
            name="Notifications"
            component={NotificationsSettingsScreen}
            options={{ title: "Notifications", headerShown: false }}
          />
          <Stack.Screen
            name="RoomNotifications"
            component={RoomNotificationsScreen}
            options={({ route }) => ({
              title: route.params.roomName ? `${route.params.roomName} notifications` : "Channel notifications",
            })}
          />
          <Stack.Screen name="Machines" component={MachinesScreen} options={{ title: "Devices" }} />
          <Stack.Screen name="LiveScreen" component={LiveScreenRouteScreen} options={LIVE_SCREEN_OPTIONS} />
          {account}
          <Stack.Screen name="Approvals" component={ApprovalsScreen} options={{ title: "Approvals" }} />
          <Stack.Screen name="Approval" component={ApprovalScreen} options={{ title: "Approval" }} />
          <Stack.Screen name="Diary" component={DiaryRouteScreen} options={{ title: "Diary" }} />
          {/* A page sheet with Cancel and Save: a swipe down closes it, and a quick note closed unsaved keeps its draft. */}
          <Stack.Screen name="QuickNote" component={QuickNoteRouteScreen} options={{ title: "Quick note", presentation: "modal" }} />
        </>
      )}
    </Stack.Navigator>
  );
}
