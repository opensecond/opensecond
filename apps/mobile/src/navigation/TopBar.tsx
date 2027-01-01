import { Header, HeaderBackButton, getHeaderTitle } from "@react-navigation/elements";
import { useNavigation } from "@react-navigation/native";
import type { NativeStackHeaderProps, NativeStackNavigationProp } from "@react-navigation/native-stack";
import { useState } from "react";
import { Pressable, ScrollView, StyleSheet, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { mobileKernel, usePluginEnabled } from "@/plugins";
import { minTap, shellChrome, useTheme } from "@/theme";
import { Drawer, Icon, Text } from "@/ui";
import { navDrawerGroups, type DrawerItem } from "./navDrawer";
import type { RootStackParamList } from "./types";

export interface TopBarProps extends NativeStackHeaderProps {
  /** A tab's root: a menu button on the left opens the navigation drawer. */
  menu?: boolean;
}

/**
 * Android's top bar, matched to the desktop header: 48px under the status bar, the page's own tone with a hairline
 * under it (no elevation shadow), the title on the left, and the screen's own left and right buttons.
 */
export function TopBar({ back, options, route, navigation, menu = false }: TopBarProps) {
  const { colors, borderWidth } = useTheme();
  const insets = useSafeAreaInsets();
  const [drawerOpen, setDrawerOpen] = useState(false);

  const headerLeft =
    options.headerLeft ??
    (back
      ? (props: { tintColor?: string }) => <HeaderBackButton tintColor={props.tintColor} onPress={navigation.goBack} />
      : menu
        ? () => (
            <Pressable
              onPress={() => setDrawerOpen(true)}
              accessibilityRole="button"
              accessibilityLabel="Open navigation"
              hitSlop={8}
              style={styles.menuButton}
            >
              <Icon name="list-outline" size={22} color={colors.text} />
            </Pressable>
          )
        : undefined);

  return (
    <>
      <Header
        title={getHeaderTitle(options, route.name)}
        headerTitle={options.headerTitle}
        headerTitleAlign="left"
        headerLeft={headerLeft}
        headerRight={options.headerRight}
        headerTintColor={options.headerTintColor ?? colors.text}
        headerStatusBarHeight={insets.top}
        headerShadowVisible={false}
        headerTitleStyle={styles.title}
        headerStyle={{
          height: shellChrome.topBarHeight + insets.top,
          backgroundColor: colors.background,
          borderBottomColor: colors.border,
          borderBottomWidth: borderWidth,
          elevation: 0,
        }}
      />
      {menu && <NavDrawer visible={drawerOpen} onClose={() => setDrawerOpen(false)} />}
    </>
  );
}

/** The navigation drawer's content: the primary rows, the Tools group, and Settings at the foot. */
function NavDrawer({ visible, onClose }: { visible: boolean; onClose: () => void }) {
  const { colors, spacing } = useTheme();
  const navigation = useNavigation<NativeStackNavigationProp<RootStackParamList>>();
  const diaryEnabled = usePluginEnabled("diary");
  const browserEnabled = usePluginEnabled("browser");
  const { groups, footer } = navDrawerGroups({
    isPluginEnabled: (id) => (id === "diary" ? diaryEnabled : id === "browser" ? browserEnabled : mobileKernel.isPluginEnabled(id)),
  });

  const go = (item: DrawerItem) => {
    onClose();
    if (item.target.kind === "tab") navigation.navigate("Tabs", { screen: item.target.tab });
    else if (item.target.screen === "Chat") navigation.navigate("Chat");
    else navigation.navigate(item.target.screen);
  };

  const row = (item: DrawerItem) => (
    <Pressable
      key={item.id}
      onPress={() => go(item)}
      accessibilityRole="button"
      accessibilityLabel={item.label}
      style={({ pressed }) => [styles.row, { paddingHorizontal: spacing.md }, pressed && { backgroundColor: colors.surfaceRaised }]}
    >
      <Icon name={item.icon} size={20} color={colors.textSecondary} />
      <Text variant="callout" numberOfLines={1} style={styles.rowLabel}>
        {item.label}
      </Text>
    </Pressable>
  );

  return (
    <Drawer visible={visible} onClose={onClose}>
      <ScrollView contentContainerStyle={{ padding: spacing.sm, gap: spacing.lg }}>
        {groups.map((group) => (
          <View key={group.id}>
            {group.title ? (
              <Text variant="caption" tone="tertiary" style={{ paddingHorizontal: spacing.md, paddingBottom: spacing.xs }}>
                {group.title}
              </Text>
            ) : null}
            {group.items.map(row)}
          </View>
        ))}
      </ScrollView>
      <View style={{ padding: spacing.sm }}>{row(footer)}</View>
    </Drawer>
  );
}

const styles = StyleSheet.create({
  menuButton: { width: minTap, height: minTap, alignItems: "center", justifyContent: "center", marginLeft: 4 },
  title: { fontSize: 17, fontWeight: "600" },
  row: { minHeight: minTap, flexDirection: "row", alignItems: "center", gap: 12, borderRadius: 10 },
  rowLabel: { flex: 1 },
});
