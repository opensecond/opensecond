import { useLayoutEffect, useMemo, useState } from "react";
import { FlatList, StyleSheet, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { teammateImportSlug } from "@/navigation/teammateLink";
import type { TabScreenProps } from "@/navigation/types";
import { prefsStore } from "@/services";
import { selectActionGone } from "@/state/actions";
import { useActions, usePrefs } from "@/state/hooks";
import { useOpenSecondState } from "@/state/queries";
import { useSpaces } from "@/state/spaces";
import { useTheme } from "@/theme";
import {
  ActionSheet,
  EditorialHeading,
  EmptyState,
  FloatingTopBar,
  GlassCircle,
  ListRow,
  Loading,
  Text,
  TitleCapsule,
  WarmGlow,
  floatingTopInset,
  usePullRefresh,
} from "@/ui";
import { HomeDock, HomeRowView, WaitingPill } from "./HomeParts";
import { homeRows, partOfDay, searchRows, waitingCount, waitingSummary } from "./model";

/**
 * Home: your team, under iOS 26's floating chrome. Your profile at the top left, the Space you're in as the title
 * capsule (a tap picks another), a new chat at the right; then the greeting, the Waiting pill while something waits on
 * you, your teammates (each a face from the cast) and your channels. The floating dock holds Apps and Search. There are no
 * Needs you or Tasks tabs: what waits on you is the pill and the sun dots.
 */
export function HomeScreen({ navigation }: TabScreenProps<"Home">) {
  const { spacing, warm } = useTheme();
  const insets = useSafeAreaInsets();
  const state = useOpenSecondState();
  const pull = usePullRefresh(state.refetch);
  const gone = useActions(selectActionGone);
  const space = usePrefs((s) => s.space);
  const spaces = useSpaces();
  const [query, setQuery] = useState("");
  const [picking, setPicking] = useState(false);
  const rows = useMemo(() => homeRows(state.data, gone, space), [state.data, gone, space]);
  const shown = useMemo(() => searchRows(rows, query), [rows, query]);
  const waiting = useMemo(() => waitingCount(state.data, gone), [state.data, gone]);
  const summary = useMemo(() => waitingSummary(rows), [rows]);
  const importSlug = teammateImportSlug(query);
  const list = spaces.data?.spaces ?? [];
  const spaceName =
    space === null
      ? list.length > 1
        ? "All Spaces"
        : (list[0]?.name ?? "Personal")
      : (list.find((s) => s.id === space)?.name ?? "Personal");

  // The floating chrome is the page's own: no navigation bar over it.
  useLayoutEffect(() => {
    navigation.setOptions({ headerShown: false, title: spaceName });
  }, [navigation, spaceName]);

  if (state.data === undefined) return <Loading label="Reaching OpenSecond" />;

  const top = floatingTopInset(insets.top, warm.circle);
  const dockSpace = warm.dockHeight + insets.bottom + spacing.xl;
  const header = (
    <View style={{ gap: spacing.md, paddingBottom: spacing.sm }}>
      <EditorialHeading testID="home-greeting" lead={`Good ${partOfDay(new Date().getHours())},`} serif="team." style={styles.greeting} />
      {query === "" ? <WaitingPill count={waiting} summary={summary} onPress={() => navigation.navigate("Waiting")} /> : null}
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
    <View style={[styles.fill, { backgroundColor: warm.paper }]}>
      <WarmGlow />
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
        keyboardShouldPersistTaps="handled"
        keyboardDismissMode="on-drag"
        contentContainerStyle={{ paddingTop: top, paddingHorizontal: 18, paddingBottom: dockSpace }}
        scrollIndicatorInsets={{ top, bottom: dockSpace }}
        {...pull}
      />
      <FloatingTopBar
        testID="home-top-bar"
        ground={warm.paper}
        left={
          <GlassCircle testID="home-more" icon="person-outline" label="Profile and Settings" onPress={() => navigation.navigate("More")} />
        }
        center={
          <TitleCapsule
            testID="home-space"
            title={spaceName}
            picker={list.length > 1}
            onPress={list.length > 1 ? () => setPicking(true) : undefined}
            accessibilityLabel={list.length > 1 ? `Space: ${spaceName}. Pick another` : spaceName}
          />
        }
        right={<GlassCircle testID="home-new-chat" icon="add-outline" label="New chat" onPress={() => navigation.navigate("Chat", {})} />}
      />
      <HomeDock query={query} onQuery={setQuery} onApps={() => navigation.navigate("Apps")} bottom={insets.bottom} />
      <ActionSheet
        visible={picking}
        title="Show which Space?"
        onClose={() => setPicking(false)}
        actions={[
          {
            label: "All Spaces",
            icon: space === null ? "checkmark-circle" : undefined,
            onPress: () => prefsStore.getState().setSpace(null),
          },
          ...list.map((s) => ({
            label: s.name,
            icon: s.id === space ? ("checkmark-circle" as const) : undefined,
            onPress: () => prefsStore.getState().setSpace(s.id),
          })),
        ]}
      />
    </View>
  );
}

const styles = StyleSheet.create({
  fill: { flex: 1 },
  greeting: { paddingLeft: 4 },
});
