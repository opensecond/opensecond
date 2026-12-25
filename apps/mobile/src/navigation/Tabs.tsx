import {
  CommonActions,
  TabRouter,
  createNavigatorFactory,
  useIsFocused,
  useNavigation,
  useNavigationBuilder,
  type DefaultNavigatorOptions,
  type ParamListBase,
  type TabActionHelpers,
  type TabNavigationState,
  type TabRouterOptions,
} from "@react-navigation/native";
import type { NativeStackNavigationProp } from "@react-navigation/native-stack";
import { BlurTargetView } from "expo-blur";
import { useCallback, useEffect, useMemo, useRef, useState, type ComponentRef } from "react";
import { Keyboard, Platform, StyleSheet, View } from "react-native";
import { mainRoom } from "@/config";
import { assistantName } from "@/features/chat/channels";
import { mainRoomOf } from "@/features/chat/rooms";
import { YouScreen } from "@/features/more/YouScreen";
import { isRoomMuted } from "@/features/notifications/model";
import { HomeScreen } from "@/features/team/HomeScreen";
import { chatCountsSummary, homeRows } from "@/features/team/model";
import { buildTeammateRings } from "@/features/team/rings";
import { roomSyncStore } from "@/services";
import { selectActionGone } from "@/state/actions";
import { useActions, useRoomNotificationsStore } from "@/state/hooks";
import { useOpenSecondState } from "@/state/queries";
import { selectRoomNotificationPrefs } from "@/state/roomNotifications";
import { useSpaces } from "@/state/spaces";
import { useTheme } from "@/theme";
import { TranslucentBars } from "@/ui";
import { BottomBar } from "./BottomBar";
import { TabScrollTopContext } from "./tabScroll";
import { TAB_SCREENS } from "./tabScreens";
import type { RootStackParamList, TabParamList } from "./types";

type BottomBarTabNavigatorOptions = DefaultNavigatorOptions<
  ParamListBase,
  string | undefined,
  TabNavigationState<ParamListBase>,
  object,
  Record<string, never>,
  unknown
> &
  TabRouterOptions;

function BottomBarTabNavigator({ initialRouteName, children, screenOptions }: BottomBarTabNavigatorOptions) {
  const { colors } = useTheme();
  const rootNav = useNavigation<NativeStackNavigationProp<RootStackParamList>>();
  const tabsFocused = useIsFocused();
  const { state, descriptors, navigation, NavigationContent } = useNavigationBuilder<
    TabNavigationState<ParamListBase>,
    TabRouterOptions,
    TabActionHelpers<ParamListBase>,
    object,
    Record<string, never>
  >(TabRouter, {
    children,
    screenOptions,
    initialRouteName,
  });

  const scrollHandlers = useRef<Partial<Record<keyof TabParamList, () => void>>>({});
  const blurTargetRef = useRef<ComponentRef<typeof View> | null>(null);
  const registerScrollTop = useCallback((tab: keyof TabParamList, handler: (() => void) | null) => {
    if (handler) scrollHandlers.current[tab] = handler;
    else delete scrollHandlers.current[tab];
  }, []);

  const [keyboardOpen, setKeyboardOpen] = useState(false);
  useEffect(() => {
    const showEvent = Platform.OS === "ios" ? "keyboardWillShow" : "keyboardDidShow";
    const hideEvent = Platform.OS === "ios" ? "keyboardWillHide" : "keyboardDidHide";
    const onShow = Keyboard.addListener(showEvent, () => setKeyboardOpen(true));
    const onHide = Keyboard.addListener(hideEvent, () => setKeyboardOpen(false));
    return () => {
      onShow.remove();
      onHide.remove();
    };
  }, []);

  const appState = useOpenSecondState();
  const spaces = useSpaces();
  const gone = useActions(selectActionGone);
  const notifState = useRoomNotificationsStore((s) => s);

  const mainRoomId = useMemo(
    () => mainRoomOf(appState.data?.rooms ?? [], appState.data?.agents ?? []) ?? mainRoom,
    [appState.data?.rooms, appState.data?.agents],
  );
  const mainName = assistantName(appState.data);
  const allRows = useMemo(() => homeRows(appState.data, gone, null), [appState.data, gone]);
  const rings = useMemo(() => buildTeammateRings(appState.data, gone, null), [appState.data, gone]);
  const mutedRooms = useMemo(() => {
    const set = new Set<number>();
    for (const r of appState.data?.rooms ?? []) {
      const prefs = selectRoomNotificationPrefs(notifState, r.id, r.notifications);
      if (isRoomMuted(prefs)) set.add(r.id);
    }
    return set;
  }, [appState.data?.rooms, notifState]);
  const mainRing = rings.get("main");
  const counts = useMemo(
    () =>
      chatCountsSummary({
        allRows,
        spaces: spaces.data?.spaces ?? [],
        mainRoomId,
        mainRing,
        mutedRooms,
      }),
    [allRows, spaces.data?.spaces, mainRoomId, mainRing, mutedRooms],
  );

  const activeRoute = state.routes[state.index];
  const activeTab: "Home" | "You" = activeRoute?.name === "You" ? "You" : "Home";

  const onSelectTab = useCallback(
    (target: "Home" | "You") => {
      if (activeTab === target) {
        scrollHandlers.current[target]?.();
        return;
      }
      const route = state.routes.find((r) => r.name === target);
      if (!route) return;
      navigation.dispatch({
        ...CommonActions.navigate(route.name, route.params),
        target: state.key,
      });
    },
    [activeTab, navigation, state.key, state.routes],
  );

  const onOpenMain = useCallback(() => {
    if (counts.mainUnread > 0) roomSyncStore.getState().bumpRevealNewest(mainRoomId);
    rootNav.navigate("Chat", { room: mainRoomId, autoFocus: true });
  }, [counts.mainUnread, mainRoomId, rootNav]);

  return (
    <NavigationContent>
      <TabScrollTopContext.Provider value={registerScrollTop}>
        <View style={[styles.container, { backgroundColor: colors.background }]}>
          <BlurTargetView ref={blurTargetRef} style={StyleSheet.absoluteFill}>
            {state.routes.map((route, idx) => {
              const focused = idx === state.index;
              return (
                <View
                  key={route.key}
                  pointerEvents={focused ? "auto" : "none"}
                  accessibilityElementsHidden={!focused}
                  importantForAccessibility={focused ? "auto" : "no-hide-descendants"}
                  style={[StyleSheet.absoluteFill, focused ? styles.shown : styles.hidden]}
                >
                  {descriptors[route.key]?.render()}
                </View>
              );
            })}
          </BlurTargetView>
          <BottomBar
            activeTab={activeTab}
            mainName={mainName}
            mainRing={mainRing}
            chatsBadge={counts.chatsBadge}
            mainWaiting={counts.mainWaiting}
            mainUnread={counts.mainUnread}
            hidden={keyboardOpen && tabsFocused}
            blurTarget={blurTargetRef}
            onSelectTab={onSelectTab}
            onOpenMain={onOpenMain}
          />
        </View>
      </TabScrollTopContext.Provider>
    </NavigationContent>
  );
}

const createBottomBarTabNavigator = createNavigatorFactory(BottomBarTabNavigator);
const Tab = createBottomBarTabNavigator();

export function Tabs() {
  return (
    <TranslucentBars.Provider value={Platform.OS === "ios"}>
      <Tab.Navigator initialRouteName={TAB_SCREENS[0]}>
        <Tab.Screen name="Home" component={HomeScreen} options={{ title: "Chats" }} />
        <Tab.Screen name="You" component={YouScreen} options={{ title: "You" }} />
      </Tab.Navigator>
    </TranslucentBars.Provider>
  );
}

const styles = StyleSheet.create({
  container: { flex: 1 },
  shown: { opacity: 1 },
  hidden: { opacity: 0 },
});
