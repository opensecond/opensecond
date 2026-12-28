import { Pressable, StyleSheet, View, useWindowDimensions } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { useAccountAuth } from "@/account/accountStatus";
import { accountConfig } from "@/config/account";
import { handoffLine } from "@opensecond/ext-browser/model";
import { useBrowserDevice } from "@/features/browser/browserDevice";
import { FloatingPage, useFloatingChrome } from "@/features/settings/FloatingPage";
import { todayLists } from "@/features/tasks/model";
import type { RootScreenProps } from "@/navigation/types";
import { prefsStore } from "@/services";
import { connectionDiagnosis } from "@/state/connection";
import { useActions, useConnection, usePrefs } from "@/state/hooks";
import { useOpenSecondState } from "@/state/queries";
import { useSpaces } from "@/state/spaces";
import { useTheme } from "@/theme";
import { GlassCircle, GlassPill, Icon, Text } from "@/ui";
import { SettingsCard, SettingsRow } from "@/ui/SettingsCard";
import { DayScene, DaySwitch } from "./DayScene";
import { homeLabel, homeState, spacesLine } from "./model";

/**
 * Profile: you, under the floating chrome (Settings in the circle at the right); the Morning/Evening card, a little scene
 * of the light showing now over the switch that keeps it; your teammates, apps, the live browser and channels, your day
 * (Today, Tasks, Diary), Settings and the account; and, floating at the foot, your home computer and how it stands, a tap
 * to where OpenSecond lives.
 */
export function MoreScreen({ navigation }: RootScreenProps<"More">) {
  const { colors, scheme, warm } = useTheme();
  useFloatingChrome(navigation);
  const insets = useSafeAreaInsets();
  const { width } = useWindowDimensions();
  const accountAuth = useAccountAuth();
  const state = useOpenSecondState();
  const spaces = useSpaces();
  const gone = useActions((s) => s.gone);
  const homeDeviceName = usePrefs((s) => s.homeDeviceName);
  const diagnosis = useConnection(connectionDiagnosis);
  const noInternet = diagnosis === "offline_no_internet";
  const slowConnecting = diagnosis === "slow_connecting";
  const offline = diagnosis === "server_unreachable";
  const evening = scheme === "dark";
  const lists = todayLists(state.data, gone);
  const today = lists.decide.length + lists.ranked.length;
  const teammates = state.data?.agents?.length ?? 0;
  const device = useBrowserDevice();
  // Handed to you, the browser waits on you (the sun); otherwise it is open while Chrome is connected.
  const browserWaits = handoffLine(state.data?.browser, device) !== null;
  const browserOpen = state.data?.browser?.connected === true;
  const home = homeState(offline, state.data !== undefined, noInternet, slowConnecting);
  const subline = spacesLine((spaces.data?.spaces ?? []).map((s) => s.name));
  const footBottom = Math.max(insets.bottom - 4, 16);

  return (
    <FloatingPage
      testID="profile"
      title="Profile"
      onBack={() =>
        typeof navigation.canGoBack === "function" && navigation.canGoBack()
          ? navigation.goBack()
          : navigation.navigate("Tabs", { screen: "Home" })
      }
      right={
        <GlassCircle testID="profile-settings" icon="options-outline" label="Settings" onPress={() => navigation.navigate("Settings")} />
      }
      footSpace={52 + footBottom}
      overlay={
        <View pointerEvents="box-none" style={[styles.foot, { bottom: footBottom }]}>
          <GlassPill interactive style={styles.capsule}>
            <Pressable
              testID="profile-home"
              onPress={() => navigation.navigate("Machines")}
              accessibilityRole="button"
              accessibilityLabel={`${homeLabel(homeDeviceName, home)}. Where it lives`}
              style={styles.capsuleRow}
            >
              <View
                style={[
                  styles.dot,
                  {
                    backgroundColor:
                      home === "online"
                        ? warm.okDot
                        : home === "offline"
                          ? colors.statusError
                          : home === "noInternet" || home === "reconnecting"
                            ? colors.warning
                            : colors.textTertiary,
                  },
                ]}
              />
              <Text numberOfLines={1} style={[styles.capsuleTitle, { color: colors.text }]}>
                {homeLabel(homeDeviceName, home)}
              </Text>
              <Text style={[styles.capsuleNote, { color: colors.textSecondary }]}>Where it lives</Text>
            </Pressable>
          </GlassPill>
        </View>
      }
    >
      <View style={styles.who}>
        <View
          accessible
          accessibilityRole="image"
          accessibilityLabel="Your picture"
          style={[styles.avatar, { backgroundColor: colors.surfaceL3, borderColor: warm.glassEdge, shadowColor: warm.glassShadow }]}
        >
          <Icon name="person-outline" size={40} color={colors.textSecondary} />
        </View>
        <Text accessibilityRole="header" style={[styles.name, { color: colors.text }]}>
          You
        </Text>
        {subline ? <Text style={[styles.subline, { color: colors.textSecondary }]}>{subline}</Text> : null}
      </View>

      <SettingsCard testID="profile-day" style={styles.day}>
        <View>
          <DayScene width={width - 34} evening={evening} />
          <DaySwitch evening={evening} onPick={(light) => prefsStore.getState().setLight(light)} />
        </View>
      </SettingsCard>

      <SettingsCard testID="profile-team" style={styles.group}>
        <SettingsRow
          key="agents"
          variant="plain"
          icon="people-outline"
          title="Teammates & routines"
          meta={teammates > 0 ? String(teammates) : undefined}
          onPress={() => navigation.navigate("Agents")}
        />
        <SettingsRow key="apps" variant="plain" icon="grid-outline" title="Apps" onPress={() => navigation.navigate("Apps")} />
        <SettingsRow
          key="browser"
          variant="plain"
          icon="globe-outline"
          title="Live browser"
          accessibilityLabel={browserWaits ? "Live browser, waits on you" : browserOpen ? "Live browser, open" : "Live browser"}
          meta={
            browserWaits || browserOpen ? (
              <View style={styles.meta}>
                <View style={[styles.dot, { backgroundColor: browserWaits ? warm.sun : warm.okDot }]} />
                <Text style={[styles.metaText, { color: colors.textTertiary }]}>{browserWaits ? "Yours" : "Open"}</Text>
              </View>
            ) : undefined
          }
          onPress={() => navigation.navigate("Browser")}
        />
        <SettingsRow key="rooms" variant="plain" icon="albums-outline" title="Channels" onPress={() => navigation.navigate("Rooms")} />
      </SettingsCard>

      <SettingsCard testID="profile-day-tools" style={styles.group}>
        <SettingsRow
          key="today"
          variant="plain"
          icon="today-outline"
          title="Today"
          meta={today > 0 ? String(today) : undefined}
          onPress={() => navigation.navigate("Today")}
        />
        <SettingsRow key="tasks" variant="plain" icon="checkbox-outline" title="Tasks" onPress={() => navigation.navigate("TaskList")} />
        <SettingsRow key="diary" variant="plain" icon="book-outline" title="Diary" onPress={() => navigation.navigate("Diary")} />
      </SettingsCard>

      <SettingsCard testID="profile-settings-group" style={styles.group}>
        <SettingsRow
          key="settings"
          variant="plain"
          icon="settings-outline"
          title="Settings"
          onPress={() => navigation.navigate("Settings")}
        />
        {accountConfig ? (
          <SettingsRow
            key="account"
            variant="plain"
            icon="person-circle-outline"
            title="Account"
            meta={accountAuth.isSignedIn ? "Signed in" : "Sign in"}
            onPress={() => navigation.navigate("Account")}
          />
        ) : null}
      </SettingsCard>
    </FloatingPage>
  );
}

const styles = StyleSheet.create({
  who: { alignItems: "center" },
  avatar: {
    width: 88,
    height: 88,
    borderRadius: 44,
    borderWidth: 1,
    alignItems: "center",
    justifyContent: "center",
    shadowOpacity: 0.16,
    shadowRadius: 12,
    shadowOffset: { width: 0, height: 6 },
  },
  name: { fontSize: 25, lineHeight: 30, fontWeight: "600", letterSpacing: -0.88, marginTop: 8 },
  subline: { fontSize: 15, lineHeight: 20 },
  day: { marginTop: 14, borderRadius: 24 },
  group: { marginTop: 12, borderRadius: 24 },
  meta: { flexDirection: "row", alignItems: "center", gap: 7 },
  metaText: { fontSize: 15, lineHeight: 20 },
  dot: { width: 8, height: 8, borderRadius: 4 },
  foot: { position: "absolute", left: 16, right: 16 },
  capsule: { height: 52 },
  capsuleRow: { flex: 1, flexDirection: "row", alignItems: "center", gap: 10, paddingHorizontal: 18 },
  capsuleTitle: { flexShrink: 1, fontSize: 15.5, lineHeight: 20, fontWeight: "600", letterSpacing: -0.2 },
  capsuleNote: { marginLeft: "auto", fontSize: 14, lineHeight: 19 },
});
