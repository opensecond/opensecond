import { createNativeBottomTabNavigator } from "@bottom-tabs/react-navigation";
import { Platform } from "react-native";
import { HomeScreen } from "@/features/team/HomeScreen";
import { MoreScreen } from "@/features/more/MoreScreen";
import { useTheme } from "@/theme";
import { TranslucentBars } from "@/ui";
import { withHeader } from "./TabHeader";
import { TAB_SCREENS } from "./tabScreens";
import type { TabParamList } from "./types";

// Home and More, side by side under no tab bar at all: the home list's own floating dock (Apps and Search, HomeParts.tsx)
// holds the bottom of the screen, and what waits on you is the Waiting pill at the top of the list, shown only while
// something waits. There are no Needs you or Tasks tabs. Chat is pushed on RootStack so native iOS left-edge swipe-back
// returns cleanly to Home (or the parent room when inside a thread). The navigator stays a tab navigator so Home and More
// keep their place and their headers (TabHeader.tsx) when switching between them.
const Tab = createNativeBottomTabNavigator<TabParamList>();

const Home = withHeader(HomeScreen, { largeTitle: true });
const More = withHeader(MoreScreen, { largeTitle: true });

/** No bar: the home list's dock stands in for it. */
const noTabBar = () => null;

export function Tabs() {
  const { colors } = useTheme();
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
        <Tab.Screen name="More" component={More} options={{ title: "More" }} />
      </Tab.Navigator>
    </TranslucentBars.Provider>
  );
}
