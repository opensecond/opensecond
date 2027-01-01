import type { ClientPerfBuffer } from "@opensecond/client-kernel/perf";
import { FlashList, type FlashListRef } from "@shopify/flash-list";
import { useCallback, useContext, useEffect, useMemo, useRef, useState, type ComponentRef } from "react";
import { Alert, Keyboard, Pressable, StyleSheet, TextInput, View } from "react-native";
import { useReducedMotion } from "react-native-reanimated";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { checkCompatibility } from "@/api";
import { CreateChannelSheet } from "@/features/chat/ChannelSheets";
import { assistantName } from "@/features/chat/channels";
import { mainRoomOf } from "@/features/chat/rooms";
import { UpdateNotice } from "@/features/connection/UpdateNotice";
import { isRoomMuted } from "@/features/notifications/model";
import { mainRoom } from "@/config";
import { inBackground } from "@/log";
import { bottomBarSpace } from "@/navigation/BottomBar";
import { openTask, resolveThreadRoom } from "@/navigation/openTask";
import { TabScrollTopContext } from "@/navigation/tabScroll";
import { teammateImportSlug } from "@/navigation/teammateLink";
import type { TabScreenProps } from "@/navigation/types";
import { api, prefsStore, probeInternetConnectivity, roomSyncStore, syncEngine } from "@/services";
import { selectActionGone } from "@/state/actions";
import { mobilePerf } from "@/state/clientPerf";
import { connectionDiagnosis } from "@/state/connection";
import { formatDraftPreview, selectServerDrafts } from "@/state/drafts";
import {
  useActions,
  useChat,
  useConnection,
  useDraftStore,
  useMirror,
  usePrefs,
  useRoomNotificationsStore,
  useServerKey,
  useSession,
} from "@/state/hooks";
import { runOptimisticDecisionResponse } from "@/state/optimisticMutations";
import { useOpenSecondState, usePrioritizeVisibleRooms } from "@/state/queries";
import { queryClient } from "@/state/query";
import { selectRoomNotificationPrefs } from "@/state/roomNotifications";
import { useCreateSpace, useSpaces } from "@/state/spaces";
import { renderIsolatedContribution, useAvatarDecorators, type ActiveAvatarDecoratorPopover } from "@/plugins/contributions";
import { minTap, useTheme } from "@/theme";
import { Button, EmptyState, GlassCircle, Icon, ListRow, Sheet, TeammateAvatar, Text, TextField, WarmGlow, usePullRefresh } from "@/ui";
import { ChatsSearchBar, FinishedFold, HomeRowView, QuietBotsFold, SpaceChipsRow } from "./HomeParts";
import { HomeStandIn } from "./HomeStates";
import { IssueStoryModal } from "./IssueStoryModal";
import {
  buildChatList,
  buildUnifiedHomePartition,
  chatCountsSummary,
  duplicateChatNames,
  homeStage,
  isMainRow,
  type ChatListEntry,
  type HomeRow,
} from "./model";
import { buildTeammateRings, buildGroupRings, type TeammateRingSummary } from "./rings";
import { openGroupStory, openTeammateStory, stepStory, storyConfirmationText, type StorySession } from "./storyModel";

/** Splits Home chat rows by circle owner and whether a search snippet is shown. */
export function getHomeListItemType(entry: { row: { kind: string; circleOwner?: string }; matchedSnippet?: string | null }): string {
  const owner = entry.row.circleOwner ?? entry.row.kind;
  return `${owner}:${entry.matchedSnippet ? "match" : "plain"}`;
}

/** Runs cached SQLite FTS message search while recording a passive `fts_search` perf span. */
export function searchHomeCachedMessages<T extends ReadonlyMap<number, unknown>>(
  search: ((query: string, roomIds?: readonly number[]) => T) | undefined,
  query: string,
  roomIds?: readonly number[],
  perf: ClientPerfBuffer = mobilePerf,
): T | undefined {
  if (!search || query === "") return undefined;
  const endSpan = perf.startSpan("fts_search", { queryLength: query.length });
  try {
    const hits = search(query, roomIds);
    endSpan({ hitCount: hits.size });
    return hits;
  } catch (err) {
    endSpan({ error: true });
    throw err;
  }
}

/**
 * Chats tab: large title + New chat button, inline live search (over names and messages, including the main agent),
 * Space filter chips (All, each Space with its count, and + New Space), and the chat list with approved face rings.
 */
export function HomeScreen({ navigation }: TabScreenProps<"Home">) {
  const { colors, spacing, warm } = useTheme();
  const insets = useSafeAreaInsets();
  const reducedMotion = useReducedMotion() === true;
  const registerScrollTop = useContext(TabScrollTopContext);
  const listRef = useRef<FlashListRef<ChatListEntry>>(null);
  const searchInputRef = useRef<ComponentRef<typeof TextInput> | null>(null);
  const ensuredSpacesRef = useRef<Set<string>>(new Set());
  const confirmTokenRef = useRef(0);

  const state = useOpenSecondState();
  const spaces = useSpaces();
  const createSpace = useCreateSpace();
  const pull = usePullRefresh(() => Promise.all([state.refetch(), spaces.refetch()]));
  const gone = useActions(selectActionGone);
  const space = usePrefs((s) => s.space);
  const activeServerKey = useServerKey();
  const serverDrafts = useDraftStore(useMemo(() => selectServerDrafts(activeServerKey), [activeServerKey]));
  const chatMessages = useChat((s) => s.chats);
  const mirrorRevision = useMirror((s) => s.revision ?? 0);
  const notifState = useRoomNotificationsStore((s) => s);
  const starting = useSession((s) => s.status === "starting");
  const hasServer = useSession((s) => s.serverUrl !== null);
  const diagnosis = useConnection(connectionDiagnosis);
  const noInternet = diagnosis === "offline_no_internet";
  const slowConnecting = diagnosis === "slow_connecting";
  const offline = diagnosis === "server_unreachable";
  const homeName = usePrefs((s) => s.homeDeviceName) ?? "Home";

  const [query, setQuery] = useState("");
  const [searchFocused, setSearchFocused] = useState(false);
  const [newChatOpen, setNewChatOpen] = useState(false);
  const [newChannelOpen, setNewChannelOpen] = useState(false);
  const [newSpaceOpen, setNewSpaceOpen] = useState(false);
  const [newSpaceName, setNewSpaceName] = useState("");
  const [storySession, setStorySession] = useState<StorySession | null>(null);
  const [activeAvatarPopover, setActiveAvatarPopover] = useState<ActiveAvatarDecoratorPopover | null>(null);
  const [quietBotsOpen, setQuietBotsOpen] = useState(false);
  const [finishedOpen, setFinishedOpen] = useState(false);
  const avatarDecorators = useAvatarDecorators();

  const searching = searchFocused || query !== "";
  const trimmedQuery = query.trim();

  const spaceList = useMemo(() => spaces.data?.spaces ?? [], [spaces.data?.spaces]);
  const spaceNameById = useMemo(() => new Map(spaceList.map((s) => [s.id, s.name])), [spaceList]);
  const activeSpaceName = space === null ? "All Spaces" : (spaceNameById.get(space) ?? spaceList[0]?.name ?? "Personal");
  const mainRoomId = useMemo(
    () => mainRoomOf(state.data?.rooms ?? [], state.data?.agents ?? []) ?? mainRoom,
    [state.data?.rooms, state.data?.agents],
  );
  const mainName = assistantName(state.data);

  const globalPartition = useMemo(() => buildUnifiedHomePartition(state.data, gone, null), [state.data, gone]);
  const spacePartition = useMemo(
    () => (space === null ? globalPartition : buildUnifiedHomePartition(state.data, gone, space)),
    [globalPartition, state.data, gone, space],
  );
  const allRows = useMemo(() => [...(globalPartition.main ? [globalPartition.main] : []), ...globalPartition.active], [globalPartition]);
  const searchableRows = useMemo(
    () => [...allRows, ...globalPartition.quietBots, ...globalPartition.finished],
    [allRows, globalPartition.quietBots, globalPartition.finished],
  );
  const rings = useMemo(() => buildTeammateRings(state.data, gone, null), [state.data, gone]);
  const groupRings = useMemo(() => buildGroupRings(state.data, gone, null), [state.data, gone]);
  const mutedRooms = useMemo(() => {
    const set = new Set<number>();
    for (const r of state.data?.rooms ?? []) {
      const prefs = selectRoomNotificationPrefs(notifState, r.id, r.notifications);
      if (isRoomMuted(prefs)) set.add(r.id);
    }
    return set;
  }, [state.data?.rooms, notifState]);

  const counts = useMemo(
    () =>
      chatCountsSummary({
        allRows,
        spaces: spaceList,
        mainRoomId,
        mainRing: rings.get("main"),
        mutedRooms,
      }),
    [allRows, spaceList, mainRoomId, rings, mutedRooms],
  );
  const dupNames = useMemo(() => duplicateChatNames(searchableRows), [searchableRows]);

  const candidateRoomIds = useMemo(() => {
    if (space === null) return undefined;
    return searchableRows.filter((r) => isMainRow(r, mainRoomId) || r.space === null || r.space === space).map((r) => r.room);
  }, [searchableRows, mainRoomId, space]);

  const mirrorHits = useMemo(() => {
    if (trimmedQuery === "" || mirrorRevision < 0) return undefined;
    return searchHomeCachedMessages(syncEngine?.searchCachedMessages, trimmedQuery, candidateRoomIds);
  }, [trimmedQuery, mirrorRevision, candidateRoomIds]);

  const listResult = useMemo(() => {
    if (trimmedQuery === "") {
      return {
        entries: spacePartition.active.map((row) => ({
          row,
          matchedName: false,
          matchedSnippet: null,
          matchedMessageId: null,
        })),
        otherSpacesCount: 0,
      };
    }
    return buildChatList({
      allRows: searchableRows,
      space,
      query,
      mainRoomId,
      chatMessages,
      mirrorHits,
    });
  }, [trimmedQuery, spacePartition.active, searchableRows, space, query, mainRoomId, chatMessages, mirrorHits]);

  const orderedTeammates = useMemo(
    () =>
      listResult.entries
        .map((entry) => (entry.row.agentId ? rings.get(entry.row.agentId) : undefined))
        .filter((s): s is TeammateRingSummary => s !== undefined),
    [listResult.entries, rings],
  );

  const newChatTeammates = useMemo(
    () =>
      [...allRows, ...globalPartition.quietBots].filter(
        (row) => row.kind === "teammate" && !isMainRow(row, mainRoomId) && (space === null || row.space === null || row.space === space),
      ),
    [allRows, globalPartition.quietBots, mainRoomId, space],
  );

  const importSlug = teammateImportSlug(query);
  const stage = homeStage({ hasState: state.data !== undefined, starting, hasServer, offline, noInternet, slowConnecting });
  const visibleRoomIds = useMemo(() => listResult.entries.map((entry) => entry.row.room), [listResult.entries]);
  usePrioritizeVisibleRooms(visibleRoomIds, stage === "ready" && !offline && !noInternet && !slowConnecting);
  const refetchState = state.refetch;

  const scrollToTop = useCallback(() => {
    listRef.current?.scrollToOffset({ offset: 0, animated: !reducedMotion });
  }, [reducedMotion]);

  useEffect(() => {
    registerScrollTop("Home", scrollToTop);
    return () => registerScrollTop("Home", null);
  }, [registerScrollTop, scrollToTop]);

  useEffect(() => {
    if (stage !== "ready" || !hasServer || offline || noInternet) return;
    const ensure = api?.issues?.ensureChannel;
    if (!ensure) return;
    const targetSpace = space ?? spaceList[0]?.id ?? 1;
    if (allRows.some((r) => r.isIssues && (r.space === targetSpace || r.space === null))) return;
    const key = `${activeServerKey}:${targetSpace}`;
    if (ensuredSpacesRef.current.has(key)) return;
    ensuredSpacesRef.current.add(key);
    inBackground(
      ensure({ spaceId: targetSpace }).then((res) => (res.created ? refetchState() : undefined)),
      "HomeScreen: ensure # issues",
    );
  }, [stage, hasServer, offline, noInternet, allRows, space, spaceList, activeServerKey, refetchState]);

  const openRoomChat = useCallback(
    (room: number, unread = 0, matchedMessageId: number | null = null) => {
      if (unread > 0) roomSyncStore.getState().bumpRevealNewest(room);
      if (matchedMessageId != null) roomSyncStore.getState().requestJumpToMessage(room, matchedMessageId);
      navigation.navigate("Chat", matchedMessageId != null ? { room, issuesView: "chat" } : { room });
    },
    [navigation],
  );

  const handleCancelSearch = useCallback(() => {
    setQuery("");
    setSearchFocused(false);
    searchInputRef.current?.blur();
    Keyboard.dismiss();
  }, []);

  const handleSelectSpace = useCallback(
    (next: number | null) => {
      prefsStore.getState().setSpace(next);
      listRef.current?.scrollToOffset({ offset: 0, animated: !reducedMotion });
    },
    [reducedMotion],
  );

  const handleCreateSpace = useCallback(() => {
    const trimmed = newSpaceName.trim();
    if (!trimmed || createSpace.isPending) return;
    createSpace
      .mutateAsync({ name: trimmed })
      .then((created) => {
        setNewSpaceOpen(false);
        setNewSpaceName("");
        handleCancelSearch();
        prefsStore.getState().setSpace(created.id);
      })
      .catch((error: unknown) => {
        Alert.alert("Couldn't create Space", error instanceof Error ? error.message : "Try again.");
      });
  }, [newSpaceName, createSpace, handleCancelSearch]);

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
      let failure: unknown = null;
      const ok = await runOptimisticDecisionResponse({
        api,
        queryClient,
        roomId: threadRoom ?? mainRoomId,
        threadRoom,
        taskId,
        choice,
        onError: (_msg, err) => {
          failure = err;
        },
      });
      if (!ok) {
        throw failure instanceof Error ? failure : new Error("Could not record your answer");
      }
      const token = ++confirmTokenRef.current;
      setStorySession((cur) => (cur ? { ...cur, confirmation: { text: storyConfirmationText(choice), token } } : null));
      inBackground(refetchState(), "HomeScreen: story answer refetch");
    },
    [mainRoomId, refetchState],
  );
  const handleStoryOpenChat = useCallback(
    (taskId: number, threadRoom: number | null) => {
      setStorySession(null);
      const targetRoom = threadRoom ?? resolveThreadRoom(state.data, taskId);
      openTask(navigation, prefsStore.getState().setRoom, taskId, targetRoom);
    },
    [navigation, state.data],
  );

  const barClearance = bottomBarSpace(insets.bottom);
  const searchPlaceholder = space === null ? "Search" : `Search ${activeSpaceName}`;
  const searchAccessibilityLabel = space === null ? "Search chats" : `Search chats in ${activeSpaceName}`;
  const compatibility = checkCompatibility(state.data);
  const showChips = spaces.data !== null;

  const listHeader =
    compatibility !== "ok" || importSlug ? (
      <View style={styles.listNotice}>
        <UpdateNotice compatibility={compatibility} />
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
    ) : null;

  const renderHomeRow = useCallback(
    (row: HomeRow, matchedSnippet: string | null = null, matchedMessageId: number | null = null) => {
      const ring = row.agentId ? rings.get(row.agentId) : undefined;
      const groupRing = row.circleOwner === "group" || row.kind === "channel" ? groupRings.get(row.room) : undefined;
      const showSpaceTag = space === null && row.space != null && dupNames.has(row.name.trim().toLowerCase());
      const spaceTag = showSpaceTag ? (spaceNameById.get(row.space!) ?? null) : null;
      return (
        <HomeRowView
          key={row.key}
          row={row}
          ring={ring}
          groupRing={groupRing}
          spaceTag={spaceTag}
          query={trimmedQuery}
          matchedSnippet={matchedSnippet}
          muted={mutedRooms.has(row.room)}
          draftPreview={formatDraftPreview(serverDrafts[row.room]?.text ?? "")}
          avatarDecorators={avatarDecorators}
          onOpenAvatarPopover={setActiveAvatarPopover}
          onPress={() => openRoomChat(row.room, row.unread, matchedMessageId)}
          onRingPress={
            row.agentId
              ? () => {
                  const opened = openTeammateStory(row.agentId!, rings);
                  if (opened) setStorySession(opened);
                  else openRoomChat(row.room, row.unread);
                }
              : row.circleOwner === "model"
                ? () => openRoomChat(row.room, row.unread)
                : () => {
                    const opened = openGroupStory(row.room, groupRings);
                    if (opened) setStorySession(opened);
                    else openRoomChat(row.room, row.unread);
                  }
          }
        />
      );
    },
    [rings, groupRings, space, dupNames, spaceNameById, trimmedQuery, mutedRooms, serverDrafts, avatarDecorators, openRoomChat],
  );

  const showFolds = trimmedQuery === "" && (spacePartition.quietBots.length > 0 || spacePartition.finished.length > 0);
  const listFooter = showFolds ? (
    <View testID="home-folds" style={styles.folds}>
      <QuietBotsFold
        rows={spacePartition.quietBots}
        open={quietBotsOpen}
        onToggle={() => setQuietBotsOpen((cur) => !cur)}
        renderRow={(row) => renderHomeRow(row)}
      />
      <FinishedFold
        rows={spacePartition.finished}
        open={finishedOpen}
        onToggle={() => setFinishedOpen((cur) => !cur)}
        renderRow={(row) => renderHomeRow(row)}
      />
    </View>
  ) : undefined;

  return (
    <View testID="chats-screen" style={[styles.fill, { backgroundColor: warm.paper }]}>
      <WarmGlow />
      <View style={[styles.header, { paddingTop: insets.top + 8 }]}>
        {!searching ? (
          <View style={styles.titleRow}>
            <Text testID="chats-title" accessibilityRole="header" style={[styles.title, { color: colors.text }]}>
              Chats
            </Text>
            <GlassCircle testID="chats-new-chat" icon="add-outline" label="New chat" onPress={() => setNewChatOpen(true)} />
          </View>
        ) : null}
        <ChatsSearchBar
          inputRef={searchInputRef}
          value={query}
          placeholder={searchPlaceholder}
          accessibilityLabel={searchAccessibilityLabel}
          searching={searching}
          onFocus={() => setSearchFocused(true)}
          onChangeText={setQuery}
          onClear={() => setQuery("")}
          onCancel={handleCancelSearch}
        />
        {showChips ? (
          <SpaceChipsRow
            spaces={spaceList}
            counts={counts.bySpace}
            value={space}
            onChange={handleSelectSpace}
            onAddSpace={() => {
              setNewSpaceName("");
              setNewSpaceOpen(true);
            }}
          />
        ) : null}
      </View>

      {stage === "ready" ? (
        <FlashList<ChatListEntry>
          ref={listRef}
          testID="home-list"
          data={listResult.entries}
          keyExtractor={(entry) => entry.row.key}
          getItemType={getHomeListItemType}
          extraData={{
            rings,
            groupRings,
            mutedRooms,
            serverDrafts,
            trimmedQuery,
            space,
            dupNames,
            quietBotsOpen,
            finishedOpen,
            avatarDecorators,
          }}
          renderItem={({ item }) => renderHomeRow(item.row, item.matchedSnippet, item.matchedMessageId)}
          ListHeaderComponent={listHeader ?? undefined}
          ListFooterComponent={listFooter}
          ListEmptyComponent={
            trimmedQuery !== "" ? (
              <View testID="chats-search-empty" style={styles.emptySearch}>
                <Text style={[styles.emptyTitle, { color: colors.text }]}>
                  {`Nothing for “${trimmedQuery}”${space !== null ? ` in ${activeSpaceName}` : ""}`}
                </Text>
                <Text style={[styles.emptyHint, { color: colors.textSecondary }]}>
                  {listResult.otherSpacesCount > 0 ? "Try searching across every Space." : "Try a name, or a word from a message."}
                </Text>
                {listResult.otherSpacesCount > 0 ? (
                  <Pressable
                    testID="chats-search-other-spaces"
                    onPress={() => handleSelectSpace(null)}
                    accessibilityRole="button"
                    style={[styles.otherSpacesBtn, { backgroundColor: warm.chipBg }]}
                  >
                    <Text style={[styles.otherSpacesText, { color: colors.text }]}>
                      {`Show ${listResult.otherSpacesCount} from other Spaces`}
                    </Text>
                  </Pressable>
                ) : null}
              </View>
            ) : (
              <EmptyState
                icon="chatbubbles-outline"
                title={space === null ? "No chats yet" : `No chats in ${activeSpaceName}`}
                message="Start a channel or add a teammate with the + button."
              />
            )
          }
          keyboardShouldPersistTaps="handled"
          keyboardDismissMode="on-drag"
          contentContainerStyle={{ paddingHorizontal: 18, paddingTop: 2, paddingBottom: barClearance }}
          scrollIndicatorInsets={{ bottom: barClearance }}
          {...pull}
        />
      ) : (
        <HomeStandIn
          stage={stage}
          homeName={homeName}
          top={spacing.md}
          bottom={barClearance}
          onRetry={() => {
            inBackground(probeInternetConnectivity(true), "HomeScreen: probe internet");
            inBackground(Promise.all([state.refetch(), spaces.refetch()]), "HomeScreen: refetch");
          }}
          onLite={() => navigation.navigate("Chat", { room: mainRoomId, autoFocus: true })}
          onLinkComputer={() => navigation.navigate("AddServer", { role: "server" })}
          onDevices={() => navigation.navigate("Machines")}
        />
      )}

      <Sheet visible={newChatOpen} title="New chat" onClose={() => setNewChatOpen(false)}>
        <View style={styles.sheetBody}>
          <Pressable
            testID="new-chat-thread"
            onPress={() => {
              setNewChatOpen(false);
              navigation.navigate("Chat", { newThread: true, spaceId: space ?? undefined, autoFocus: true });
            }}
            accessibilityRole="button"
            accessibilityLabel="New thread"
            style={({ pressed }) => [styles.sheetRow, pressed && { backgroundColor: colors.surfaceL3 }]}
          >
            <View style={[styles.sheetCircle, { backgroundColor: colors.accent }]}>
              <Icon name="create-outline" size={20} color={colors.onAccent} />
            </View>
            <View style={styles.flex}>
              <Text style={[styles.sheetRowTitle, { color: colors.text, fontWeight: "600" }]}>New thread</Text>
              <Text variant="footnote" tone="secondary" numberOfLines={1}>
                Pick a project, device, or model
              </Text>
            </View>
          </Pressable>
          {newChatTeammates.map((mate) => (
            <Pressable
              key={mate.key}
              testID={`new-chat-teammate-${mate.room}`}
              onPress={() => {
                setNewChatOpen(false);
                openRoomChat(mate.room, mate.unread);
              }}
              accessibilityRole="button"
              accessibilityLabel={`Message ${mate.name}`}
              style={({ pressed }) => [styles.sheetRow, pressed && { backgroundColor: colors.surfaceL3 }]}
            >
              <View style={styles.sheetIcon}>
                <TeammateAvatar role={mate.role ?? "coder"} name={mate.name} state={mate.state === "sleep" ? "sleep" : "idle"} size={36} />
              </View>
              <View style={styles.flex}>
                <Text numberOfLines={1} style={[styles.sheetRowTitle, { color: colors.text }]}>
                  {mate.name}
                </Text>
                {space === null && mate.space != null && spaceNameById.has(mate.space) ? (
                  <Text variant="footnote" tone="secondary" numberOfLines={1}>
                    {spaceNameById.get(mate.space)}
                  </Text>
                ) : null}
              </View>
            </Pressable>
          ))}
          <Pressable
            testID="new-chat-channel"
            onPress={() => {
              setNewChatOpen(false);
              setNewChannelOpen(true);
            }}
            accessibilityRole="button"
            accessibilityLabel="New channel"
            style={({ pressed }) => [styles.sheetRow, pressed && { backgroundColor: colors.surfaceL3 }]}
          >
            <View style={[styles.sheetCircle, { backgroundColor: colors.surfaceL3 }]}>
              <Icon name="people-outline" size={20} color={colors.text} />
            </View>
            <Text style={[styles.sheetRowTitle, { color: colors.text }]}>New channel</Text>
          </Pressable>
          <Pressable
            testID="new-chat-teammate"
            onPress={() => {
              setNewChatOpen(false);
              navigation.navigate("Chat", {
                room: mainRoomId,
                autoFocus: true,
                teammateContext: {
                  kind: "create",
                  spaceName: space === null ? (spaceList[0]?.name ?? "Personal") : activeSpaceName,
                },
              });
            }}
            accessibilityRole="button"
            accessibilityLabel="New teammate"
            style={({ pressed }) => [styles.sheetRow, pressed && { backgroundColor: colors.surfaceL3 }]}
          >
            <View style={[styles.sheetCircle, { backgroundColor: colors.surfaceL3 }]}>
              <Icon name="add-outline" size={20} color={colors.text} />
            </View>
            <Text style={[styles.sheetRowTitle, { color: colors.text }]}>New teammate</Text>
          </Pressable>
        </View>
      </Sheet>

      <CreateChannelSheet
        visible={newChannelOpen}
        onClose={() => setNewChannelOpen(false)}
        onCreated={(scope) => {
          setNewChannelOpen(false);
          navigation.navigate("Chat", { room: scope.room });
        }}
        agents={state.data?.agents}
        assistant={mainName}
        space={space ?? spaceList[0]?.id ?? 1}
      />

      <Sheet visible={newSpaceOpen} title="New Space" onClose={() => setNewSpaceOpen(false)}>
        <View testID="new-space-sheet" style={[styles.sheetBody, { gap: spacing.md }]}>
          <Text variant="footnote" tone="secondary">
            Its own chats and teammates
          </Text>
          <TextField
            testID="new-space-name-input"
            value={newSpaceName}
            onChangeText={setNewSpaceName}
            placeholder="Name"
            accessibilityLabel="Space name"
            maxLength={80}
            autoFocus
            returnKeyType="done"
            onSubmitEditing={handleCreateSpace}
          />
          <View testID="new-space-submit">
            <Button
              label="Add Space"
              block
              loading={createSpace.isPending}
              disabled={newSpaceName.trim() === "" || createSpace.isPending}
              onPress={handleCreateSpace}
            />
          </View>
        </View>
      </Sheet>

      <IssueStoryModal
        session={storySession}
        onPrev={handleStoryPrev}
        onNext={handleStoryNext}
        onClose={() => setStorySession(null)}
        onAnswer={handleStoryAnswer}
        onOpenChat={handleStoryOpenChat}
        onAutoAdvance={handleStoryAutoAdvance}
      />
      {activeAvatarPopover && activeAvatarPopover.entry.value.renderPopover
        ? renderIsolatedContribution(activeAvatarPopover.entry.pluginId, `avatar-popover:${activeAvatarPopover.entry.id}`, () =>
            activeAvatarPopover.entry.value.renderPopover!({
              ...activeAvatarPopover.context,
              isOpen: true,
              onClose: () => setActiveAvatarPopover(null),
            }),
          )
        : null}
    </View>
  );
}

const styles = StyleSheet.create({
  fill: { flex: 1 },
  flex: { flex: 1 },
  header: {
    paddingHorizontal: 18,
    paddingBottom: 2,
    gap: 10,
  },
  titleRow: {
    flexDirection: "row",
    alignItems: "center",
    justifyContent: "space-between",
    minHeight: 44,
  },
  title: {
    fontSize: 33,
    lineHeight: 38,
    fontWeight: "700",
    letterSpacing: -1.1,
    paddingLeft: 4,
  },
  listNotice: {
    gap: 8,
    paddingVertical: 8,
  },
  folds: {
    paddingTop: 6,
    gap: 2,
  },
  emptySearch: {
    alignItems: "center",
    paddingHorizontal: 24,
    paddingVertical: 52,
    gap: 8,
  },
  emptyTitle: {
    fontSize: 18,
    lineHeight: 24,
    fontWeight: "600",
    textAlign: "center",
  },
  emptyHint: {
    fontSize: 15,
    lineHeight: 21,
    textAlign: "center",
  },
  otherSpacesBtn: {
    marginTop: 10,
    minHeight: 46,
    paddingHorizontal: 20,
    borderRadius: 999,
    alignItems: "center",
    justifyContent: "center",
  },
  otherSpacesText: {
    fontSize: 15.5,
    lineHeight: 20,
    fontWeight: "600",
  },
  sheetBody: {
    paddingHorizontal: 18,
    paddingBottom: 20,
    gap: 4,
  },
  sheetRow: {
    minHeight: minTap + 8,
    flexDirection: "row",
    alignItems: "center",
    gap: 12,
    paddingHorizontal: 8,
    borderRadius: 14,
  },
  sheetIcon: {
    width: 38,
    alignItems: "center",
    justifyContent: "center",
  },
  sheetCircle: {
    width: 38,
    height: 38,
    borderRadius: 19,
    alignItems: "center",
    justifyContent: "center",
  },
  sheetRowTitle: {
    fontSize: 16,
    lineHeight: 21,
    fontWeight: "500",
  },
});
