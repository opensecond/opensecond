import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { FlatList, StyleSheet, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { checkCompatibility, isUnsupportedThreadRoute } from "@/api";
import { UpdateNotice } from "@/features/connection/UpdateNotice";
import { openTask, resolveThreadRoom } from "@/navigation/openTask";
import { teammateImportSlug } from "@/navigation/teammateLink";
import type { TabScreenProps } from "@/navigation/types";
import { inBackground } from "@/log";
import { api, prefsStore, probeInternetConnectivity, roomSyncStore } from "@/services";
import { selectActionGone } from "@/state/actions";
import { connectionDiagnosis } from "@/state/connection";
import { formatDraftPreview, selectServerDrafts } from "@/state/drafts";
import { useActions, useConnection, useDraftStore, usePrefs, useServerKey, useSession } from "@/state/hooks";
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
  Text,
  TitleCapsule,
  WarmGlow,
  floatingTopInset,
  usePullRefresh,
} from "@/ui";
import { HomeDock, HomeRowView, TeamDrawerPill, WaitingPill } from "./HomeParts";
import { HomeStandIn } from "./HomeStates";
import { IssueStoryModal } from "./IssueStoryModal";
import { homeRows, homeStage, partOfDay, searchRows, teamDrawerSummary, waitingCount, waitingSummary } from "./model";
import { buildTeammateRings, type TeammateRingSummary } from "./rings";
import { openTeammateStory, stepStory, storyConfirmationText, type StorySession } from "./storyModel";

/**
 * Home: your team, under iOS 26's floating chrome. Your profile at the top left, the Space you're in as the title
 * capsule (a tap picks another), a new chat at the right; then the greeting, the Waiting pill while something waits on
 * you, your teammates (each a face from the cast) and your channels. The floating dock holds Apps and Search. There are no
 * Needs you or Tasks tabs: what waits on you is the pill and the sun dots. The chrome is drawn whatever is known: before
 * your team is here (or with no computer linked at all) only the list gives way, to HomeStandIn.
 */
export function HomeScreen({ navigation }: TabScreenProps<"Home">) {
  const { spacing, warm } = useTheme();
  const insets = useSafeAreaInsets();
  const state = useOpenSecondState();
  const spaces = useSpaces();
  const pull = usePullRefresh(() => Promise.all([state.refetch(), spaces.refetch()]));
  const gone = useActions(selectActionGone);
  const space = usePrefs((s) => s.space);
  const activeServerKey = useServerKey();
  const serverDrafts = useDraftStore(useMemo(() => selectServerDrafts(activeServerKey), [activeServerKey]));
  const starting = useSession((s) => s.status === "starting");
  const hasServer = useSession((s) => s.serverUrl !== null);
  const diagnosis = useConnection(connectionDiagnosis);
  const noInternet = diagnosis === "offline_no_internet";
  const slowConnecting = diagnosis === "slow_connecting";
  const offline = diagnosis === "server_unreachable";
  const homeName = usePrefs((s) => s.homeDeviceName) ?? "Home";
  const [query, setQuery] = useState("");
  const [picking, setPicking] = useState(false);
  const [storySession, setStorySession] = useState<StorySession | null>(null);
  const ensuredSpacesRef = useRef<Set<string>>(new Set());
  const confirmTokenRef = useRef(0);
  const rows = useMemo(() => homeRows(state.data, gone, space), [state.data, gone, space]);
  const rings = useMemo(() => buildTeammateRings(state.data, gone, space), [state.data, gone, space]);
  const orderedTeammates = useMemo(
    () => rows.map((r) => (r.agentId ? rings.get(r.agentId) : undefined)).filter((s): s is TeammateRingSummary => s !== undefined),
    [rows, rings],
  );
  const shown = useMemo(() => searchRows(rows, query), [rows, query]);
  const waiting = useMemo(() => waitingCount(state.data, gone), [state.data, gone]);
  const summary = useMemo(() => waitingSummary(rows), [rows]);
  const team = useMemo(() => teamDrawerSummary(state.data), [state.data]);
  const importSlug = teammateImportSlug(query);
  const list = useMemo(() => spaces.data?.spaces ?? [], [spaces.data?.spaces]);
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

  const stage = homeStage({ hasState: state.data !== undefined, starting, hasServer, offline, noInternet, slowConnecting });
  const refetchState = state.refetch;

  useEffect(() => {
    if (stage !== "ready" || !hasServer || offline || noInternet) return;
    const ensure = api?.issues?.ensureChannel;
    if (!ensure) return;
    if (rows.some((r) => r.isIssues)) return;
    const targetSpace = space ?? list[0]?.id ?? 1;
    const key = `${activeServerKey}:${targetSpace}`;
    if (ensuredSpacesRef.current.has(key)) return;
    ensuredSpacesRef.current.add(key);
    inBackground(
      ensure({ spaceId: targetSpace }).then((res) => (res.created ? refetchState() : undefined)),
      "HomeScreen: ensure # issues",
    );
  }, [stage, hasServer, offline, noInternet, rows, space, list, activeServerKey, refetchState]);

  const openRoomChat = useCallback(
    (room: number, unread = 0) => {
      if (unread > 0) roomSyncStore.getState().bumpRevealNewest(room);
      navigation.navigate("Chat", { room });
    },
    [navigation],
  );
  const handleStoryPrev = useCallback(() => {
    setStorySession((cur) => (cur ? stepStory(cur, -1, orderedTeammates) : null));
  }, [orderedTeammates]);
  const handleStoryNext = useCallback(() => {
    setStorySession((cur) => (cur ? stepStory(cur, 1, orderedTeammates) : null));
  }, [orderedTeammates]);
  const handleStoryAutoAdvance = useCallback(
    (token: number) => {
      setStorySession((cur) => {
        if (!cur || cur.confirmation?.token !== token) return cur;
        return stepStory(cur, 1, orderedTeammates);
      });
    },
    [orderedTeammates],
  );
  const handleStoryAnswer = useCallback(
    async (taskId: number, threadRoom: number | null, choice: string) => {
      try {
        if (threadRoom != null) {
          await api.threads.updateWork(threadRoom, { decideChoice: choice });
        } else {
          await api.settings.apply({ taskDecide: taskId, choice });
        }
      } catch (err) {
        if (threadRoom != null && isUnsupportedThreadRoute(err)) {
          await api.settings.apply({ taskDecide: taskId, choice });
        } else {
          throw err;
        }
      }
      const token = ++confirmTokenRef.current;
      setStorySession((cur) => (cur ? { ...cur, confirmation: { text: storyConfirmationText(choice), token } } : null));
      inBackground(refetchState(), "HomeScreen: story answer refetch");
    },
    [refetchState],
  );
  const handleStoryOpenChat = useCallback(
    (taskId: number, threadRoom: number | null) => {
      setStorySession(null);
      const targetRoom = threadRoom ?? resolveThreadRoom(state.data, taskId);
      openTask(navigation, prefsStore.getState().setRoom, taskId, targetRoom);
    },
    [navigation, state.data],
  );
  const openChat = () => navigation.navigate("Chat", {});
  const top = floatingTopInset(insets.top, warm.circle);
  const dockSpace = warm.dockHeight + insets.bottom + spacing.xl;
  const header = (
    <View style={{ gap: spacing.md, paddingBottom: spacing.sm }}>
      <EditorialHeading testID="home-greeting" lead={`Good ${partOfDay(new Date().getHours())},`} serif="team." style={styles.greeting} />
      <UpdateNotice compatibility={checkCompatibility(state.data)} />
      {query === "" ? <WaitingPill count={waiting} summary={summary} onPress={() => navigation.navigate("Waiting")} /> : null}
      {query === "" ? (
        <TeamDrawerPill
          total={team.total}
          tucked={team.tucked}
          warnings={team.warnings}
          brakes={team.brakes}
          onPress={() => navigation.navigate("TeamDrawer")}
        />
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
    <View style={[styles.fill, { backgroundColor: warm.paper }]}>
      <WarmGlow />
      {stage === "ready" ? (
        <FlatList
          testID="home-list"
          data={shown}
          keyExtractor={(row) => row.key}
          renderItem={({ item }) => {
            const ring = item.agentId ? rings.get(item.agentId) : undefined;
            return (
              <HomeRowView
                row={item}
                ring={ring}
                draftPreview={formatDraftPreview(serverDrafts[item.room]?.text ?? "")}
                onPress={() => openRoomChat(item.room, item.unread)}
                onRingPress={
                  item.agentId
                    ? () => {
                        const opened = openTeammateStory(item.agentId!, rings);
                        if (opened) setStorySession(opened);
                        else openRoomChat(item.room, item.unread);
                      }
                    : undefined
                }
              />
            );
          }}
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
      ) : (
        <HomeStandIn
          stage={stage}
          homeName={homeName}
          top={top}
          bottom={dockSpace}
          onRetry={() => {
            inBackground(probeInternetConnectivity(true), "HomeScreen: probe internet");
            inBackground(Promise.all([state.refetch(), spaces.refetch()]), "HomeScreen: refetch");
          }}
          onLite={openChat}
          onLinkComputer={() => navigation.navigate("AddServer", { role: "server" })}
          onDevices={() => navigation.navigate("Machines")}
        />
      )}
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
        right={<GlassCircle testID="home-new-chat" icon="add-outline" label="New chat" onPress={openChat} />}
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
      <IssueStoryModal
        session={storySession}
        onPrev={handleStoryPrev}
        onNext={handleStoryNext}
        onClose={() => setStorySession(null)}
        onAnswer={handleStoryAnswer}
        onOpenChat={handleStoryOpenChat}
        onAutoAdvance={handleStoryAutoAdvance}
      />
    </View>
  );
}

const styles = StyleSheet.create({
  fill: { flex: 1 },
  greeting: { paddingLeft: 4 },
});
