import * as Haptics from "expo-haptics";
import { useCallback, useContext, useEffect, useMemo, useRef, type ComponentRef } from "react";
import { Pressable, ScrollView, StyleSheet, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { AppLogoTile } from "@/features/apps/logos/AppLogoTile";
import { homeLabel, homeState, spacesLine } from "@/features/more/model";
import { OwnerAvatar } from "@/features/more/OwnerAvatar";
import { inBackground } from "@/log";
import { bottomBarSpace } from "@/navigation/BottomBar";
import { TabScrollTopContext } from "@/navigation/tabScroll";
import type { TabScreenProps } from "@/navigation/types";
import { prefsStore } from "@/services";
import { connectionDiagnosis } from "@/state/connection";
import { useConnection, usePrefs, usePush } from "@/state/hooks";
import { useOpenSecondState } from "@/state/queries";
import { useConnections, useSpaces } from "@/state/spaces";
import { minTap, useTheme } from "@/theme";
import { Icon, Text, WarmGlow } from "@/ui";

/**
 * You tab: profile header, connected Apps preview, Notifications, Appearance switch, and Settings.
 */
export function YouScreen({ navigation }: TabScreenProps<"You">) {
  const { colors, scheme, warm } = useTheme();
  const insets = useSafeAreaInsets();
  const registerScrollTop = useContext(TabScrollTopContext);
  const scrollRef = useRef<ComponentRef<typeof ScrollView> | null>(null);
  const state = useOpenSecondState();
  const spaces = useSpaces();
  const connections = useConnections(null);
  const homeDeviceName = usePrefs((s) => s.homeDeviceName);
  const pushPermission = usePush((s) => s.permission);
  const pushRegistered = usePush((s) => s.registered);
  const diagnosis = useConnection(connectionDiagnosis);
  const noInternet = diagnosis === "offline_no_internet";
  const slowConnecting = diagnosis === "slow_connecting";
  const offline = diagnosis === "server_unreachable";
  const evening = scheme === "dark";

  const scrollToTop = useCallback(() => {
    scrollRef.current?.scrollTo({ y: 0, animated: true });
  }, []);

  useEffect(() => {
    registerScrollTop("You", scrollToTop);
    return () => registerScrollTop("You", null);
  }, [registerScrollTop, scrollToTop]);

  const home = homeState(offline, state.data !== undefined, noInternet, slowConnecting);
  const subline = spacesLine((spaces.data?.spaces ?? []).map((s) => s.name)) ?? homeLabel(homeDeviceName, home);

  const appLogos = useMemo(() => {
    const seen = new Set<string>();
    const out: { key: string; connector: string; kind?: Parameters<typeof AppLogoTile>[0]["kind"] }[] = [];
    for (const conn of connections.data?.connections ?? []) {
      const id = conn.connector.toLowerCase();
      if (seen.has(id)) continue;
      seen.add(id);
      out.push({ key: id, connector: conn.connector, kind: conn.kind });
      if (out.length >= 3) break;
    }
    return out;
  }, [connections.data?.connections]);

  const notifStatus = pushRegistered ? "On" : pushPermission === "denied" ? "Off" : undefined;

  const pickLight = (light: "morning" | "evening") => {
    if ((light === "evening") === evening) return;
    inBackground(Haptics.selectionAsync(), "YouScreen: appearance haptic");
    prefsStore.getState().setLight(light);
  };

  return (
    <View testID="you-screen" style={[styles.fill, { backgroundColor: warm.paper }]}>
      <WarmGlow />
      <ScrollView
        ref={scrollRef}
        showsVerticalScrollIndicator={false}
        contentContainerStyle={{
          paddingTop: insets.top + 32,
          paddingHorizontal: 18,
          paddingBottom: bottomBarSpace(insets.bottom),
        }}
      >
        <View style={styles.profile}>
          <OwnerAvatar testID="you-avatar" size={92} />
          <Text accessibilityRole="header" style={[styles.name, { color: colors.text }]}>
            You
          </Text>
          <Text numberOfLines={1} style={[styles.subtitle, { color: colors.textSecondary }]}>
            {subline}
          </Text>
        </View>

        <View style={[styles.card, { backgroundColor: colors.surfaceL3 }]}>
          <Pressable
            testID="you-apps"
            onPress={() => navigation.navigate("Apps")}
            accessibilityRole="button"
            accessibilityLabel={appLogos.length > 0 ? `Apps, ${appLogos.length} connected shown` : "Apps"}
            style={({ pressed }) => [styles.row, pressed && { opacity: 0.7 }]}
          >
            <Icon name="grid-outline" size={22} color={colors.text} />
            <Text style={[styles.rowTitle, { color: colors.text }]}>Apps</Text>
            {appLogos.length > 0 ? (
              <View style={styles.logos}>
                {appLogos.map((logo) => (
                  <AppLogoTile key={logo.key} connector={logo.connector} kind={logo.kind} size={26} />
                ))}
              </View>
            ) : null}
            <Icon name="chevron-forward" size={18} color={colors.textTertiary} />
          </Pressable>

          <Pressable
            testID="you-notifications"
            onPress={() => navigation.navigate("Notifications")}
            accessibilityRole="button"
            accessibilityLabel={notifStatus ? `Notifications, ${notifStatus}` : "Notifications"}
            style={({ pressed }) => [styles.row, pressed && { opacity: 0.7 }]}
          >
            <Icon name="notifications-outline" size={22} color={colors.text} />
            <Text style={[styles.rowTitle, { color: colors.text }]}>Notifications</Text>
            {notifStatus ? <Text style={[styles.rowMeta, { color: colors.textSecondary }]}>{notifStatus}</Text> : null}
            <Icon name="chevron-forward" size={18} color={colors.textTertiary} />
          </Pressable>

          <View testID="you-appearance" style={styles.row}>
            <Icon name={evening ? "moon-outline" : "sunny-outline"} size={22} color={colors.text} />
            <Text style={[styles.rowTitle, { color: colors.text }]}>Appearance</Text>
            <View accessibilityRole="radiogroup" accessibilityLabel="Appearance" style={[styles.pair, { backgroundColor: warm.paper }]}>
              <Pressable
                testID="you-appearance-morning"
                onPress={() => pickLight("morning")}
                accessibilityRole="radio"
                accessibilityState={{ selected: !evening, checked: !evening }}
                accessibilityLabel="Morning light theme"
                style={styles.pairTarget}
              >
                <View style={[styles.pairPill, { backgroundColor: !evening ? warm.userBubble : "transparent" }]}>
                  <Text style={[styles.pairLabel, { color: !evening ? colors.text : colors.textSecondary }]}>Morning</Text>
                </View>
              </Pressable>
              <Pressable
                testID="you-appearance-evening"
                onPress={() => pickLight("evening")}
                accessibilityRole="radio"
                accessibilityState={{ selected: evening, checked: evening }}
                accessibilityLabel="Evening dark theme"
                style={styles.pairTarget}
              >
                <View style={[styles.pairPill, { backgroundColor: evening ? warm.userBubble : "transparent" }]}>
                  <Text style={[styles.pairLabel, { color: evening ? colors.text : colors.textSecondary }]}>Evening</Text>
                </View>
              </Pressable>
            </View>
          </View>

          <Pressable
            testID="you-settings"
            onPress={() => navigation.navigate("Settings")}
            accessibilityRole="button"
            accessibilityLabel="Settings"
            style={({ pressed }) => [styles.row, pressed && { opacity: 0.7 }]}
          >
            <Icon name="options-outline" size={22} color={colors.text} />
            <Text style={[styles.rowTitle, { color: colors.text }]}>Settings</Text>
            <Icon name="chevron-forward" size={18} color={colors.textTertiary} />
          </Pressable>
        </View>
      </ScrollView>
    </View>
  );
}

const styles = StyleSheet.create({
  fill: { flex: 1 },
  profile: {
    alignItems: "center",
    paddingBottom: 4,
    gap: 4,
  },
  name: {
    fontSize: 30,
    lineHeight: 34,
    fontWeight: "700",
    letterSpacing: -0.9,
    marginTop: 8,
  },
  subtitle: {
    fontSize: 15,
    lineHeight: 20,
  },
  card: {
    marginTop: 22,
    borderRadius: 26,
    paddingHorizontal: 14,
    paddingVertical: 6,
  },
  row: {
    minHeight: 58,
    flexDirection: "row",
    alignItems: "center",
    gap: 12,
    paddingVertical: 4,
  },
  rowTitle: {
    flex: 1,
    fontSize: 16.5,
    lineHeight: 22,
    fontWeight: "500",
  },
  rowMeta: {
    fontSize: 15,
    lineHeight: 20,
  },
  logos: {
    flexDirection: "row",
    alignItems: "center",
    gap: 6,
  },
  pair: {
    flexDirection: "row",
    alignItems: "center",
    borderRadius: 22,
    paddingHorizontal: 4,
    overflow: "hidden",
  },
  pairTarget: {
    minHeight: minTap,
    justifyContent: "center",
    paddingHorizontal: 1,
  },
  pairPill: {
    height: 36,
    borderRadius: 18,
    paddingHorizontal: 13,
    alignItems: "center",
    justifyContent: "center",
  },
  pairLabel: {
    fontSize: 14.5,
    lineHeight: 18,
    fontWeight: "600",
  },
});
