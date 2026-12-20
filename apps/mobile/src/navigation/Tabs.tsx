import { createNativeBottomTabNavigator } from "@bottom-tabs/react-navigation";
import { Platform } from "react-native";
import { ChatScreen } from "@/features/chat/ChatScreen";
import { useEmberTint } from "@/features/ember/useEmberTint";
import { emberName } from "@/features/ember/name";
import { HomeScreen } from "@/features/team/HomeScreen";
import { MoreScreen } from "@/features/more/MoreScreen";
import { useOpenSecondState } from "@/state/queries";
import { useTheme } from "@/theme";
import { TranslucentBars } from "@/ui";
import { emberTabOptions } from "./emberTab";
import { withHeader } from "./TabHeader";
import { TAB_SCREENS } from "./tabScreens";
import { emberFacesIn } from "./tabIcons";
import type { TabParamList } from "./types";

// Home, a conversation, and More, side by side under no tab bar at all: the home list's own floating dock (Apps and
// Search, HomeParts.tsx) holds the bottom of the screen, and what waits on you is the Waiting pill at the top of the list,
// shown only while something waits. There are no Needs you or Tasks tabs. The navigator stays a tab navigator so each
// screen keeps its place and its header (TabHeader.tsx) when you go from one to another.
const Tab = createNativeBottomTabNavigator<TabParamList>();

// The chat's list is drawn upside down, so iOS 26's scroll-edge fade would cover it whole: react-native-screens
// (4.30.1 here; native-stack 7.21's scrollEdgeEffects option, set on RNSScreen) turns it off for the screen's content
// scroll view, and the chat's header is the solid standard bar.
const Chat = withHeader(ChatScreen, { largeTitle: false, solid: true, screen: { scrollEdgeEffects: { top: "hidden", bottom: "hidden" } } });
const Home = withHeader(HomeScreen, { largeTitle: true });
const More = withHeader(MoreScreen, { largeTitle: true });

/** No bar: the home list's dock stands in for it. */
const noTabBar = () => null;

export function Tabs() {
  const { colors } = useTheme();
  const state = useOpenSecondState().data;
  const onDuty = state?.on;
  const ember = emberName(state);
  const tint = useEmberTint();
  return (
    <TranslucentBars.Provider value={Platform.OS === "ios"}>
      <Tab.Navigator
        initialRouteName={TAB_SCREENS[0]}
        tabBar={noTabBar}
        tabBarActiveTintColor={colors.focal}
        tabBarInactiveTintColor={colors.textTertiary}
        screenOptions={{ sceneStyle: { backgroundColor: colors.background } }}
      >
        <Tab.Screen name="Home" component={Home} options={{ title: "Home" }} />
        <Tab.Screen name="Chat" component={Chat} options={emberTabOptions(onDuty, emberFacesIn(tint), ember)} />
        <Tab.Screen name="More" component={More} options={{ title: "More" }} />
      </Tab.Navigator>
    </TranslucentBars.Provider>
  );
}
