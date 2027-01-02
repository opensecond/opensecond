import { FlashList } from "@shopify/flash-list";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import * as Haptics from "expo-haptics";
import { Suspense, useMemo, useState } from "react";
import { Alert, Pressable, StyleSheet, View } from "react-native";
import { useReducedMotion } from "react-native-reanimated";
import type { AgentRow, RoomRow } from "@/api";
import { useEmberTint } from "@/features/ember/useEmberTint";
import { isRoomMuted } from "@/features/notifications/model";
import { RoomIconBadge } from "@/features/notifications/RoomIconBadge";
import { inBackground } from "@/log";
import { openChat } from "@/navigation/openChat";
import type { RootScreenProps } from "@/navigation/types";
import { usePluginEnabled } from "@/plugins/contributions";
import { LazyAgentsConfigSheet } from "@/plugins/agents/mentionsBridge";
import { api, prefsStore } from "@/services";
import { formatDraftPreview, selectServerDrafts } from "@/state/drafts";
import { useDraftStore, usePrefs, useRoomNotificationsStore, useServerKey } from "@/state/hooks";
import { runOptimisticRoomStatus } from "@/state/optimisticMutations";
import { useOpenSecondState, useDeleteRoom, usePrioritizeVisibleRooms } from "@/state/queries";
import { queryKeys } from "@/state/query";
import { selectRoomNotificationPrefs } from "@/state/roomNotifications";
import { minTap, useTheme } from "@/theme";
import { ActionSheet, Face, Icon, Loading, Screen, Text, TextField, type IconName } from "@/ui";
import { AddExternalSheet, CreateChannelSheet, RosterSheet, ScopeMark, confirmDeleteChannel } from "./ChannelSheets";
import { workingAgentsAnywhere } from "./turnHelpers";
import { ActivityRing } from "./turnMarks";
import {
  assistantName,
  canDeleteChannel,
  channelRows,
  externalPeople,
  isBounded,
  isUnread,
  starredRows,
  type ChannelShow,
  type ChannelSort,
  type ExternalPerson,
} from "./channels";
import { isArchived, isPaused, mainRoomOf, roomActions, roomNeeds, roomNeedsTo, roomsSections, splitAgentRooms } from "./rooms";

export type RoomsSectionKey = "starred" | "external" | "channels" | "paused" | "agents";

/** One line of a section before flattening into FlashList rows. */
type Line =
  | { kind: "room"; room: RoomRow; agent?: AgentRow; main?: boolean }
  | { kind: "person"; person: ExternalPerson }
  | { kind: "note"; text: string }
  | { kind: "addExternal" };

export interface RoomsListSection {
  key: RoomsSectionKey;
  title: string;
  icon?: IconName;
  data: Line[];
}

/** One flattened FlashList row for the Channels screen. */
export type RoomsListItem =
  | { kind: "header"; sectionKey: RoomsSectionKey; title: string; icon?: IconName }
  | { kind: "room"; room: RoomRow; agent?: AgentRow; main?: boolean }
  | { kind: "person"; person: ExternalPerson }
  | { kind: "note"; id: string; text: string }
  | { kind: "addExternal" };

/** Flattens grouped room sections into a single FlashList data array while preserving header order. */
export function flattenRoomsSections(sections: readonly RoomsListSection[]): RoomsListItem[] {
  const out: RoomsListItem[] = [];
  for (const section of sections) {
    out.push({ kind: "header", sectionKey: section.key, title: section.title, icon: section.icon });
    section.data.forEach((line, index) => {
      if (line.kind === "note") {
        out.push({ kind: "note", id: `${section.key}:note:${index}`, text: line.text });
      } else {
        out.push(line);
      }
    });
  }
  return out;
}

export const roomsListItemKey = (item: RoomsListItem): string => {
  switch (item.kind) {
    case "header":
      return `header:${item.sectionKey}`;
    case "room":
      return `r${item.room.id}`;
    case "person":
      return `p${item.person.key}`;
    case "note":
      return `note:${item.id}`;
    case "addExternal":
      return "addExternal";
  }
};

/** Keeps the filter-bearing Channels header in its own recycling pool. */
export const getRoomsListItemType = (item: RoomsListItem): string =>
  item.kind === "header" && item.sectionKey === "channels" ? "header-channels" : item.kind;

/**
 * Channels, Slack's way, inside the Personal Space: Starred; External connections with `+ Add external people`; Channels
 * (`#` public, a lock private, bold while unread) with `+`, a filter and `⋮`; and Agents, the owner's assistant first. Each
 * heading folds. A tap opens the Scope; a long press offers star, agents, notifications, pause or archive.
 */
export function RoomsScreen({ navigation }: RootScreenProps<"Rooms">) {
  const { spacing } = useTheme();
  const room = usePrefs((s) => s.room);
  const agentsEnabled = usePluginEnabled("agents");
  const showAgents = usePrefs((s) => s.showAgents) && agentsEnabled;
  const agentsPlace = usePrefs((s) => s.agentsPlace);
  const state = useOpenSecondState(room);
  const [folded, setFolded] = useState<Record<RoomsSectionKey, boolean>>({
    starred: false,
    external: false,
    channels: false,
    paused: true,
    agents: false,
  });
  const [filtering, setFiltering] = useState(false);
  const [filter, setFilter] = useState("");
  const [sort, setSort] = useState<ChannelSort>("name");
  const [show, setShow] = useState<ChannelShow>("all");
  const [menu, setMenu] = useState<RoomRow | null>(null);
  const [channelsMenu, setChannelsMenu] = useState(false);
  const [creating, setCreating] = useState(false);
  const [inviting, setInviting] = useState<number | undefined | null>(null);
  const [roster, setRoster] = useState<RoomRow | null>(null);
  const [configAgent, setConfigAgent] = useState<{ id: string; name: string; room: number } | null>(null);
  const client = useQueryClient();
  const change = useMutation({
    mutationFn: async (projectSet: { id: number; status: string; pausedUntil?: string }) => {
      let failure: unknown = null;
      const roomId = state.data?.rooms?.find((r) => r.project === projectSet.id)?.id;
      const ok = await runOptimisticRoomStatus({
        api,
        queryClient: client,
        roomId,
        projectId: projectSet.id,
        status: projectSet.status,
        pausedUntil: projectSet.pausedUntil,
        onError: (_msg, err) => {
          failure = err;
        },
      });
      if (!ok) {
        throw failure instanceof Error ? failure : new Error("Couldn't update channel");
      }
    },
    onError: (error) => Alert.alert("Couldn't update channel", error instanceof Error ? error.message : undefined),
  });
  const star = useMutation({
    mutationFn: ({ id, on }: { id: number; on: boolean }) => (on ? api.scopes.star(id) : api.scopes.unstar(id)),
    onSettled: () => client.invalidateQueries({ queryKey: queryKeys.allStates }),
    onError: (error) => Alert.alert("Couldn't change the star", error instanceof Error ? error.message : undefined),
  });
  const deleteRoom = useDeleteRoom();

  const activeServerKey = useServerKey();
  const serverDrafts = useDraftStore(useMemo(() => selectServerDrafts(activeServerKey), [activeServerKey]));
  const notifState = useRoomNotificationsStore((s) => s);
  const all = useMemo(() => state.data?.rooms ?? [], [state.data?.rooms]);
  const visibleRoomIds = useMemo(() => all.filter((r) => !isArchived(r) && !isPaused(r)).map((r) => r.id), [all]);
  usePrioritizeVisibleRooms(visibleRoomIds, state.data !== undefined);
  // Every Agent taking a turn anywhere, its own Channel or another's: the Agents section marks them working.
  const workingAgents = useMemo(() => workingAgentsAnywhere(all), [all]);
  const split = useMemo(() => splitAgentRooms(all, state.data?.agents), [all, state.data?.agents]);
  const agentOf = useMemo(() => new Map(split.agents.map((a) => [a.room.id, a.agent])), [split.agents]);
  // Core room waiting counts from room.needs + pending approvals waiting on the owner.
  const needs = useMemo(() => {
    const byRoom = roomNeeds(all, [], undefined, state.data?.approvals ?? [], state.data?.agents ?? []);
    for (const r of all) {
      if (r.needs > 0) byRoom.set(r.id, Math.max(byRoom.get(r.id) ?? 0, r.needs));
    }
    return roomNeedsTo(byRoom, null, mainRoomOf(all, state.data?.agents ?? []));
  }, [all, state.data]);
  if (state.data === undefined) return <Loading label="Reaching OpenSecond" />;

  const assistant = assistantName(state.data);
  const mainId = mainRoomOf(all, state.data.agents ?? []);
  const mainRow = all.find((r) => r.id === mainId);
  const { channels, paused } = channelRows(split.rooms, { sort, show, filter, mainId });
  const starred = starredRows(all, state.data.starred);
  const people = externalPeople(state.data.externalConnections, all);
  const inviteTargets = all.filter((r) => !isArchived(r) && r.id !== mainId && !agentOf.has(r.id));
  const roomLine = (r: RoomRow): Line => ({ kind: "room", room: r, agent: agentOf.get(r.id), main: r.id === mainId });

  const agentLines: Line[] = [
    ...(mainRow ? [{ kind: "room" as const, room: { ...mainRow, name: assistant }, main: true }] : []),
    ...(showAgents ? split.agents.map((a): Line => ({ kind: "room", room: a.room, agent: a.agent })) : []),
  ];
  const order = roomsSections(true, agentsPlace).map((k) => (k === "open" ? "channels" : k));
  const sections: RoomsListSection[] = [
    {
      key: "starred",
      title: "Starred",
      icon: "star-outline",
      data: folded.starred
        ? []
        : starred.length > 0
          ? starred.map((r) => roomLine(r.id === mainId ? { ...r, name: assistant } : r))
          : [{ kind: "note", text: "Star a channel or thread to keep it here" }],
    },
    {
      key: "external",
      title: "External connections",
      icon: "business-outline",
      data: folded.external ? [] : [...people.map((person): Line => ({ kind: "person", person })), { kind: "addExternal" }],
    },
    ...order.flatMap((key): RoomsListSection[] => {
      switch (key) {
        case "channels":
          return [
            {
              key,
              title: "Channels",
              data: folded.channels
                ? []
                : channels.length > 0
                  ? channels.map(roomLine)
                  : [{ kind: "note", text: filter || show === "unread" ? "No channels match" : "No channels yet" }],
            },
          ];
        case "paused":
          return paused.length > 0 && !folded.channels
            ? [{ key, title: `Paused · ${paused.length}`, data: folded.paused ? [] : paused.map(roomLine) }]
            : [];
        case "agents":
          return agentsEnabled ? [{ key, title: "Agents", data: folded.agents ? [] : agentLines }] : [];
      }
    }),
  ];

  const flatItems = flattenRoomsSections(sections);
  const listExtra = { folded, filtering, filter, room, workingAgents, needs, notifState, serverDrafts };

  const open = (id: number) => {
    inBackground(Haptics.selectionAsync(), "RoomsScreen: selectionAsync");
    prefsStore.getState().setRoom(id);
    openChat(navigation, { room: id });
  };
  const fold = (key: RoomsSectionKey) => setFolded((cur) => ({ ...cur, [key]: !cur[key] }));
  const check = (on: boolean): IconName | undefined => (on ? "checkmark" : undefined);

  return (
    <Screen padded={false} edges={["bottom"]} transparent>
      <FlashList<RoomsListItem>
        data={flatItems}
        keyExtractor={roomsListItemKey}
        getItemType={getRoomsListItemType}
        extraData={listExtra}
        keyboardShouldPersistTaps="handled"
        renderItem={({ item }) => {
          switch (item.kind) {
            case "header":
              return (
                <View>
                  <SectionHead
                    title={item.title}
                    icon={item.icon}
                    open={!folded[item.sectionKey]}
                    onToggle={() => fold(item.sectionKey)}
                    actions={
                      item.sectionKey === "channels"
                        ? [
                            { icon: "add", label: "Create a channel", onPress: () => setCreating(true) },
                            {
                              icon: "search-outline",
                              label: filtering ? "Close the filter" : "Filter channels",
                              onPress: () => {
                                setFiltering((on) => !on);
                                setFilter("");
                              },
                            },
                            { icon: "ellipsis-vertical", label: "Channel options", onPress: () => setChannelsMenu(true) },
                          ]
                        : item.sectionKey === "agents" && agentsEnabled
                          ? [
                              { icon: "add", label: "Add an agent", onPress: () => navigation.navigate("Agents") },
                              { icon: "ellipsis-vertical", label: "Manage agents", onPress: () => navigation.navigate("Agents") },
                            ]
                          : []
                    }
                  />
                  {item.sectionKey === "channels" && filtering && !folded.channels && (
                    <View style={{ paddingHorizontal: spacing.lg, paddingBottom: spacing.sm }}>
                      <TextField
                        value={filter}
                        onChangeText={setFilter}
                        placeholder="Filter channels"
                        autoFocus
                        autoCapitalize="none"
                        autoCorrect={false}
                        accessibilityLabel="Filter channels"
                        returnKeyType="done"
                      />
                    </View>
                  )}
                </View>
              );
            case "note":
              return <QuietLine text={item.text} />;
            case "addExternal":
              return <ActionLine icon="add" text="Add external people" onPress={() => setInviting(room)} />;
            case "person":
              return <PersonLine person={item.person} onPress={(id) => open(id)} />;
            case "room": {
              const prefs = selectRoomNotificationPrefs(notifState, item.room.id, item.room.notifications);
              return (
                <ChannelLine
                  room={item.room}
                  agent={item.agent}
                  main={item.main === true}
                  working={item.main === true ? workingAgents.has("main") : item.agent ? workingAgents.has(item.agent.id) : false}
                  needs={needs.get(item.room.id) ?? 0}
                  current={item.room.id === room}
                  muted={isRoomMuted(prefs)}
                  customIcon={prefs.icon}
                  draftPreview={formatDraftPreview(serverDrafts[item.room.id]?.text ?? "")}
                  onPress={() => open(item.room.id)}
                  onMenu={() => setMenu(item.room)}
                />
              );
            }
          }
        }}
        ListFooterComponent={
          <Text variant="footnote" tone="tertiary" style={{ padding: spacing.lg }}>
            Long-press a channel to star it, change its agents or notifications, pause or archive it.
          </Text>
        }
        ListHeaderComponent={
          <Text variant="headline" style={[styles.center, { paddingTop: spacing.xl, paddingBottom: spacing.sm }]}>
            Channels
          </Text>
        }
        contentContainerStyle={{ paddingBottom: spacing.sm }}
      />
      <ActionSheet
        visible={menu !== null}
        title={menu?.name}
        actions={
          menu
            ? roomActions(menu, {
                starred: menu.starred === true || (state.data.starred ?? []).includes(menu.id),
                star: (on) => star.mutate({ id: menu.id, on }),
                agents: menu.id === mainId || agentOf.has(menu.id) ? undefined : () => setRoster(menu),
                notifications: () => navigation.replace("RoomNotifications", { room: menu.id, roomName: menu.name }),
                apply: (set) => change.mutate(set),
                onDelete: canDeleteChannel(menu, { mainId, agents: state.data.agents })
                  ? () => {
                      const target = menu;
                      confirmDeleteChannel(target.name, () => {
                        deleteRoom.mutate(target.id, {
                          onSuccess: () => {
                            if (prefsStore.getState().room === target.id) prefsStore.getState().setRoom(mainId ?? 1);
                          },
                          onError: (error) =>
                            Alert.alert("Couldn't delete channel", error instanceof Error ? error.message : "Something went wrong."),
                        });
                      });
                    }
                  : undefined,
              })
            : []
        }
        onClose={() => setMenu(null)}
      />
      <ActionSheet
        visible={channelsMenu}
        title="Channels"
        actions={[
          { label: "Sort A to Z", icon: check(sort === "name"), onPress: () => setSort("name") },
          { label: "Sort by recent activity", icon: check(sort === "recent"), onPress: () => setSort("recent") },
          { label: "Show all", icon: check(show === "all"), onPress: () => setShow("all") },
          { label: "Show unread only", icon: check(show === "unread"), onPress: () => setShow("unread") },
          ...(agentsEnabled
            ? [{ label: "Manage agents", icon: "people-outline" as const, onPress: () => navigation.navigate("Agents") }]
            : []),
        ]}
        onClose={() => setChannelsMenu(false)}
      />
      <CreateChannelSheet
        visible={creating}
        onClose={() => setCreating(false)}
        agents={state.data.agents}
        assistant={assistant}
        onCreated={(scope) => {
          setCreating(false);
          open(scope.room);
        }}
      />
      <AddExternalSheet
        visible={inviting !== null}
        onClose={() => setInviting(null)}
        rooms={inviteTargets}
        initialRoom={inviteTargets.some((r) => r.id === inviting) ? (inviting ?? undefined) : undefined}
      />
      <RosterSheet
        visible={roster !== null}
        onClose={() => setRoster(null)}
        room={roster ?? undefined}
        agents={state.data.agents}
        assistant={assistant}
        onOpenAgent={(a) => {
          const targetRoom = roster?.id ?? room;
          setRoster(null);
          setConfigAgent({ ...a, room: targetRoom });
        }}
        onInviteOutside={() => {
          const id = roster?.id;
          setRoster(null);
          setInviting(id);
        }}
      />
      {agentsEnabled && configAgent !== null ? (
        <Suspense fallback={null}>
          <LazyAgentsConfigSheet
            visible
            agentId={configAgent.id}
            agentName={configAgent.name}
            room={configAgent.room}
            onClose={() => setConfigAgent(null)}
            onOpenDetails={(a) => navigation.navigate("AgentDetail", { id: a.id, name: a.name })}
            navigation={navigation}
          />
        </Suspense>
      ) : null}
    </Screen>
  );
}

/** A section's heading: its icon and title with a disclosure triangle that folds it, and its icon buttons on the right. */
function SectionHead({
  title,
  icon,
  open,
  onToggle,
  actions,
}: {
  title: string;
  icon?: IconName;
  open: boolean;
  onToggle: () => void;
  actions: { icon: IconName; label: string; onPress: () => void }[];
}) {
  const { colors, spacing } = useTheme();
  return (
    <View style={[styles.row, { paddingLeft: spacing.lg, paddingRight: spacing.sm, paddingTop: spacing.md, minHeight: minTap }]}>
      <Pressable
        onPress={onToggle}
        accessibilityRole="button"
        accessibilityState={{ expanded: open }}
        accessibilityLabel={title}
        style={[styles.row, styles.fill, { gap: spacing.sm, minHeight: minTap }]}
      >
        {icon ? (
          <Icon name={icon} size={18} color={colors.textSecondary} />
        ) : (
          <Icon name={open ? "chevron-down" : "chevron-forward"} size={14} color={colors.textSecondary} />
        )}
        <Text variant="callout" tone="secondary" weight="600" numberOfLines={1}>
          {title}
        </Text>
        {icon ? <Icon name={open ? "chevron-down" : "chevron-forward"} size={12} color={colors.textTertiary} /> : null}
      </Pressable>
      {actions.map((a) => (
        <Pressable
          key={a.label}
          onPress={a.onPress}
          accessibilityRole="button"
          accessibilityLabel={a.label}
          hitSlop={6}
          style={({ pressed }) => [styles.headButton, { backgroundColor: pressed ? colors.controlFill : "transparent" }]}
        >
          <Icon name={a.icon} size={18} color={colors.textSecondary} />
        </Pressable>
      ))}
    </View>
  );
}

function QuietLine({ text }: { text: string }) {
  const { spacing } = useTheme();
  return (
    <Text
      variant="footnote"
      tone="tertiary"
      style={{ paddingLeft: spacing.lg + 26, paddingRight: spacing.lg, paddingVertical: spacing.sm }}
    >
      {text}
    </Text>
  );
}

function ActionLine({ icon, text, onPress }: { icon: IconName; text: string; onPress: () => void }) {
  const { colors, radius, spacing } = useTheme();
  return (
    <Pressable
      onPress={onPress}
      accessibilityRole="button"
      accessibilityLabel={text}
      style={({ pressed }) => [
        styles.row,
        {
          gap: spacing.md,
          minHeight: minTap,
          marginHorizontal: spacing.sm,
          paddingLeft: spacing.md + 18,
          borderRadius: radius.md,
          backgroundColor: pressed ? colors.surfaceRaised : "transparent",
        },
      ]}
    >
      <Icon name={icon} size={16} color={colors.textSecondary} />
      <Text tone="secondary">{text}</Text>
    </Pressable>
  );
}

/** A person from outside the Space, with the Scopes they are in; a tap opens the first. */
function PersonLine({ person, onPress }: { person: ExternalPerson; onPress: (room: number) => void }) {
  const { colors, radius, spacing } = useTheme();
  const where = person.scopes.map((s) => s.room?.name ?? "a thread").join(", ");
  const first = person.scopes[0]?.connection.room;
  return (
    <Pressable
      onPress={() => first !== undefined && onPress(first)}
      accessibilityRole="button"
      accessibilityLabel={`${person.name}, in ${where}`}
      style={({ pressed }) => [
        styles.row,
        {
          gap: spacing.md,
          minHeight: minTap,
          marginHorizontal: spacing.sm,
          paddingHorizontal: spacing.md,
          borderRadius: radius.md,
          backgroundColor: pressed ? colors.surfaceRaised : "transparent",
        },
      ]}
    >
      <Icon name="person-outline" size={18} color={colors.textSecondary} />
      <Text numberOfLines={1} style={styles.shrink}>
        {person.name}
      </Text>
      <Text variant="footnote" tone="tertiary" numberOfLines={1} style={styles.fill}>
        {where}
      </Text>
    </Pressable>
  );
}

/**
 * One Channel on one line: `#` or a lock (an agent's avatar with its presence dot under Agents), the name cut with an
 * ellipsis, bold and full contrast while unread, muted while read; what needs you on the right.
 */
function ChannelLine({
  room,
  agent,
  main,
  working = false,
  needs,
  current,
  muted,
  customIcon,
  draftPreview,
  onPress,
  onMenu,
}: {
  room: RoomRow;
  agent?: AgentRow;
  main: boolean;
  /** Its Agent is taking a turn somewhere now (in its own Channel or beside another's). */
  working?: boolean;
  needs: number;
  current: boolean;
  muted: boolean;
  customIcon: RoomRow["notifications"] extends infer T ? (T extends { icon?: infer I } ? I : never) : never;
  draftPreview?: string | null;
  onPress: () => void;
  onMenu: () => void;
}) {
  const { colors, radius, spacing } = useTheme();
  const tint = useEmberTint();
  const off = agent?.enabled === false;
  const reduced = useReducedMotion();
  const busy = room.busy || ((main || agent !== undefined) && working);
  const unread = isUnread(room, muted) && !off;
  const quiet = isPaused(room) || isArchived(room);
  const markColor = unread ? colors.text : colors.textSecondary;
  const label = [
    room.name,
    agent || main ? "agent" : isBounded(room) ? "thread" : room.visibility === "public" ? "public channel" : "private channel",
    muted ? "muted" : null,
    busy ? "working" : null,
    off ? "off" : null,
    unread ? "unread" : null,
    needs > 0 && !quiet ? `${needs} need you` : null,
  ]
    .filter(Boolean)
    .join(", ");
  const presence = busy ? colors.working : off ? null : colors.statusSuccess;
  return (
    <Pressable
      onPress={onPress}
      onLongPress={onMenu}
      accessibilityRole="button"
      accessibilityLabel={label}
      accessibilityState={{ selected: current }}
      accessibilityHint="Long press to star it, or for its agents and notifications"
      style={({ pressed }) => [
        styles.row,
        {
          gap: spacing.md,
          minHeight: minTap,
          marginHorizontal: spacing.sm,
          paddingHorizontal: spacing.md,
          borderRadius: radius.md,
          backgroundColor: current ? colors.selectedBg : pressed ? colors.surfaceRaised : "transparent",
        },
      ]}
    >
      <View style={styles.mark}>
        {busy && (main || agent) ? <ActivityRing size={22} reduced={reduced} /> : null}
        {main ? (
          <Face size={20} tint={tint} />
        ) : agent ? (
          <Icon
            name="person-circle-outline"
            size={22}
            color={off ? colors.textTertiary : colors.accent}
            weight={off ? "regular" : "duotone"}
          />
        ) : customIcon ? (
          <RoomIconBadge icon={customIcon} roomName={room.name} roomKey={String(room.id)} size={18} muted={muted} />
        ) : (
          <ScopeMark room={room} color={markColor} />
        )}
        {(main || agent) && (
          <View
            style={[
              styles.presence,
              presence
                ? { backgroundColor: presence, borderColor: colors.background }
                : { backgroundColor: colors.background, borderColor: colors.textTertiary },
            ]}
          />
        )}
      </View>
      <View style={styles.fill}>
        <Text weight={unread ? "700" : "400"} tone={unread ? "primary" : off || quiet ? "tertiary" : "secondary"} numberOfLines={1}>
          {room.name}
        </Text>
        {draftPreview ? (
          <Text variant="caption" tone="tertiary" numberOfLines={1}>
            <Text variant="caption" weight="600" tone="secondary">
              {"Draft: "}
            </Text>
            {draftPreview}
          </Text>
        ) : null}
      </View>
      {muted && <Icon name="notifications-off-outline" size={14} color={colors.textTertiary} />}
      {room.busy && !(main || agent) && <View style={[styles.small, { backgroundColor: colors.working }]} />}
      {isPaused(room) && (
        <Text variant="caption" tone="tertiary">
          {room.pausedUntil ? `Back ${room.pausedUntil.slice(5).replace("-", "/")}` : "Paused"}
        </Text>
      )}
      {needs > 0 && !quiet && <Needs count={needs} />}
    </Pressable>
  );
}

function Needs({ count }: { count: number }) {
  const { colors, spacing } = useTheme();
  return (
    <View
      style={[
        styles.row,
        { gap: 3, paddingHorizontal: spacing.sm, paddingVertical: 2, borderRadius: 999, borderWidth: 1, borderColor: colors.needsYou },
      ]}
    >
      <Icon name="hand-left" size={12} color={colors.needsYou} />
      <Text variant="caption" weight="600" tone="needsYou">
        {count}
      </Text>
    </View>
  );
}

const styles = StyleSheet.create({
  row: { flexDirection: "row", alignItems: "center" },
  fill: { flex: 1 },
  shrink: { flexShrink: 1 },
  center: { textAlign: "center" },
  mark: { width: 22, alignItems: "center" },
  small: { width: 7, height: 7, borderRadius: 4 },
  headButton: { width: 34, height: 34, borderRadius: 17, alignItems: "center", justifyContent: "center" },
  presence: { position: "absolute", right: -2, bottom: -2, width: 8, height: 8, borderRadius: 4, borderWidth: 1.5 },
});
