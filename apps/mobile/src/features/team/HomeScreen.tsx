import * as Haptics from "expo-haptics";
import { useLayoutEffect, useMemo, useState } from "react";
import { FlatList, Pressable, StyleSheet, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { inBackground } from "@/log";
import { teammateImportSlug } from "@/navigation/teammateLink";
import type { TabScreenProps } from "@/navigation/types";
import { prefsStore } from "@/services";
import { selectActionGone } from "@/state/actions";
import { useActions, usePrefs } from "@/state/hooks";
import { useOpenSecondState } from "@/state/queries";
import { useSpaces } from "@/state/spaces";
import { toggledLight, useTheme } from "@/theme";
import { EmptyState, Icon, ListRow, Loading, Text, usePullRefresh } from "@/ui";
import { HomeDock, HomeRowView, SpacesSwitcher, WaitingPill } from "./HomeParts";
import { homeRows, searchRows, waitingCount } from "./model";

/**
 * Home: your team. The Spaces switcher, the Waiting pill while something waits on you, then your teammates (each a face
 * from the cast, a sun dot on the ones waiting) and your channels; the floating dock holds Apps and Search. A tap opens
 * the conversation; the gear opens More; the sun and moon switch between Morning and Evening.
 */
export function HomeScreen({ navigation }: TabScreenProps<"Home">) {
  const { colors, spacing, scheme, warm } = useTheme();
  const insets = useSafeAreaInsets();
  const state = useOpenSecondState();
  const pull = usePullRefresh(state.refetch);
  const gone = useActions(selectActionGone);
  const space = usePrefs((s) => s.space);
  const look = usePrefs((s) => s.look);
  const spaces = useSpaces();
  const [query, setQuery] = useState("");
  const rows = useMemo(() => homeRows(state.data, gone, space), [state.data, gone, space]);
  const shown = useMemo(() => searchRows(rows, query), [rows, query]);
  const waiting = useMemo(() => waitingCount(state.data, gone), [state.data, gone]);
  const importSlug = teammateImportSlug(query);
  const spaceName = spaces.data?.spaces.find((s) => s.id === space)?.name;

  useLayoutEffect(() => {
    navigation.setOptions({
      title: spaceName ?? "Your team",
      headerRight: () => (
        <View style={[styles.headerButtons, { gap: spacing.lg, paddingHorizontal: spacing.md }]}>
          {look === "warm" ? (
            <Pressable
              testID="home-light-switch"
              onPress={() => {
                inBackground(Haptics.selectionAsync(), "Home: light");
                prefsStore.getState().setLight(toggledLight(scheme));
              }}
              hitSlop={10}
              accessibilityRole="button"
              accessibilityLabel={scheme === "dark" ? "Switch to Morning" : "Switch to Evening"}
            >
              <Icon name={scheme === "dark" ? "sunny-outline" : "moon-outline"} size={22} color={colors.text} />
            </Pressable>
          ) : null}
          <Pressable
            testID="home-more"
            onPress={() => navigation.navigate("More")}
            hitSlop={10}
            accessibilityRole="button"
            accessibilityLabel="More and Settings"
          >
            <Icon name="settings-outline" size={22} color={colors.text} />
          </Pressable>
        </View>
      ),
    });
  }, [navigation, colors.text, spacing.lg, spacing.md, scheme, look, spaceName]);

  if (state.data === undefined) return <Loading label="Reaching OpenSecond" />;

  const dockSpace = warm.dockHeight + insets.bottom + spacing.xl;
  const header = (
    <View style={{ gap: spacing.md, paddingTop: spacing.sm, paddingBottom: spacing.sm }}>
      <SpacesSwitcher spaces={spaces.data?.spaces} value={space} onChange={(id) => prefsStore.getState().setSpace(id)} />
      {query === "" ? (
        <View style={{ paddingHorizontal: spacing.lg }}>
          <WaitingPill count={waiting} onPress={() => navigation.navigate("Waiting")} />
        </View>
      ) : null}
      {importSlug ? (
        <ListRow
          icon="person-add-outline"
          title="Add this teammate"
          subtitle={importSlug}
          opens
          onPress={() => navigation.navigate("ImportTeammate", { slug: importSlug })}
        />
      ) : null}
    </View>
  );

  return (
    <View style={[styles.fill, { backgroundColor: colors.background }]}>
      <FlatList
        testID="home-list"
        data={shown}
        keyExtractor={(row) => row.key}
        renderItem={({ item }) => <HomeRowView row={item} onPress={() => navigation.navigate("Chat", { room: item.room })} />}
        ListHeaderComponent={header}
        ListEmptyComponent={
          query !== "" ? (
            <View style={{ padding: spacing.xl }}>
              <Text tone="secondary" align="center">
                Nothing called “{query}”
              </Text>
            </View>
          ) : (
            <EmptyState
              icon="people-outline"
              title="Your team gathers here"
              message="Your assistant and every teammate you add show here."
            />
          )
        }
        contentInsetAdjustmentBehavior="automatic"
        keyboardShouldPersistTaps="handled"
        keyboardDismissMode="on-drag"
        contentContainerStyle={{ paddingBottom: dockSpace }}
        {...pull}
      />
      <HomeDock query={query} onQuery={setQuery} onApps={() => navigation.navigate("Apps")} bottom={insets.bottom} />
    </View>
  );
}

const styles = StyleSheet.create({
  fill: { flex: 1 },
  headerButtons: { flexDirection: "row", alignItems: "center" },
});
