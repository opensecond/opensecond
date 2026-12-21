import { useMutation, useQueryClient } from "@tanstack/react-query";
import * as Haptics from "expo-haptics";
import { useMemo, useState } from "react";
import { Alert, Pressable, SectionList, StyleSheet, View } from "react-native";
import { useReducedMotion } from "react-native-reanimated";
import type { AgentRow, RoomRow } from "@/api";
import { AgentConfigSheet } from "@/features/agents/AgentConfigSheet";
import { useEmberTint } from "@/features/ember/useEmberTint";
import { isRoomMuted } from "@/features/notifications/model";
import { RoomIconBadge } from "@/features/notifications/RoomIconBadge";
import { inBackground } from "@/log";
import { openChat } from "@/navigation/openChat";
import type { RootScreenProps } from "@/navigation/types";
import { api, prefsStore } from "@/services";
import { needsRows, needsSummary } from "@/features/needsYou/model";
import { useActions, usePrefs, useRoomNotificationsStore } from "@/state/hooks";
import { useOpenSecondState } from "@/state/queries";
import { queryKeys } from "@/state/query";
import { selectRoomNotificationPrefs } from "@/state/roomNotifications";
import { minTap, useTheme } from "@/theme";
import { ActionSheet, Face, Icon, Loading, Screen, Text, TextField, type IconName, type SheetAction } from "@/ui";
import { ActivityRing } from "./AgentMarks";
import { AddExternalSheet, CreateChannelSheet, RosterSheet, ScopeMark } from "./ChannelSheets";
import { workingAgentsAnywhere } from "./liveAgents";
import {
  assistantName,
  channelRows,
  externalPeople,
  isBounded,
  isUnread,
  starredRows,
  type ChannelShow,
  type ChannelSort,
  type ExternalPerson,
} from "./channels";
import { dayFromNow, isArchived, isPaused, mainRoomOf, roomNeeds, roomNeedsTo, roomsSections, splitAgentRooms } from "./rooms";

type SectionKey = "starred" | "external" | "channels" | "paused" | "agents";

/** One line of the list: a Scope, an Agent's own Channel, a person from outside, or a quiet placeholder or action. */
type Line =
  | { kind: "room"; room: RoomRow; agent?: AgentRow; main?: boolean }
  | { kind: "person"; person: ExternalPerson }
  | { kind: "note"; text: string }
  | { kind: "addExternal" };

interface ListSection {
  key: SectionKey;
  title: string;
  icon?: IconName;
  data: Line[];
}

const lineKey = (line: Line, index: number): string =>
  line.kind === "room" ? `r${line.room.id}` : line.kind === "person" ? `p${line.person.key}` : `${line.kind}${index}`;

/**
 * Channels, Slack's way, inside the Personal Space: Starred; External connections with `+ Add external people`; Channels
 * (`#` public, a lock private, bold while unread) with `+`, a filter and `⋮`; and Agents, the owner's assistant first. Each
 * heading folds. A tap opens the Scope; a long press offers star, agents, notifications, pause or archive.
 */
export function RoomsScreen({ navigation }: RootScreenProps<"Rooms">) {
  const { spacing } = useTheme();
  const room = usePrefs((s) => s.room);
  const showAgents = usePrefs((s) => s.showAgents);
  const agentsPlace = usePrefs((s) => s.agentsPlace);
  const state = useOpenSecondState(room);
  const [folded, setFolded] = useState<Record<SectionKey, boolean>>({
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
    mutationFn: (projectSet: { id: number; status: string; pausedUntil?: string }) => api.settings.apply({ projectSet }),
    onSettled: () => client.invalidateQueries({ queryKey: queryKeys.allStates }),
  });
  const star = useMutation({
    mutationFn: ({ id, on }: { id: number; on: boolean }) => (on ? api.scopes.star(id) : api.scopes.unstar(id)),
    onSettled: () => client.invalidateQueries({ queryKey: queryKeys.allStates }),
    onError: (error) => Alert.alert("Couldn't change the star", error instanceof Error ? error.message : undefined),
  });

  const gone = useActions((s) => s.gone);
  const notifState = useRoomNotificationsStore((s) => s);
  const all = useMemo(() => state.data?.rooms ?? [], [state.data?.rooms]);
  // Every Agent taking a turn anywhere, its own Channel or another's: the Agents section marks them working.
  const workingAgents = useMemo(() => workingAgentsAnywhere(all), [all]);
  const split = useMemo(() => splitAgentRooms(all, state.data?.agents), [all, state.data?.agents]);
  const agentOf = useMemo(() => new Map(split.agents.map((a) => [a.room.id, a.agent])), [split.agents]);
  // From what the Needs you tab counts, so the rows' counts add up to its badge (the server's one count when it sends it).
  const needs = useMemo(() => {
    const byRoom = roomNeeds(all, needsRows(state.data, gone), undefined, state.data?.approvals ?? [], state.data?.agents ?? []);
    const total = state.data?.needs ? needsSummary(state.data, gone).total : null;
    return roomNeedsTo(byRoom, total, mainRoomOf(all, state.data?.agents ?? []));
  }, [all, state.data, gone]);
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
  const sections: ListSection[] = [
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
    ...order.flatMap((key): ListSection[] => {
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
          return [{ key, title: "Agents", data: folded.agents ? [] : agentLines }];
      }
    }),
  ];

  const open = (id: number) => {
    inBackground(Haptics.selectionAsync(), "RoomsScreen: selectionAsync");
    prefsStore.getState().setRoom(id);
    openChat(navigation, { room: id });
  };
  const fold = (key: SectionKey) => setFolded((cur) => ({ ...cur, [key]: !cur[key] }));
  const check = (on: boolean): IconName | undefined => (on ? "checkmark" : undefined);

  return (
    <Screen padded={false} edges={["bottom"]} transparent>
      <SectionList<Line, ListSection>
        sections={sections}
        keyExtractor={lineKey}
        stickySectionHeadersEnabled={false}
        keyboardShouldPersistTaps="handled"
        renderItem={({ item }) => {
          switch (item.kind) {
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
                  onPress={() => open(item.room.id)}
                  onMenu={() => setMenu(item.room)}
                />
              );
            }
          }
        }}
        renderSectionHeader={({ section }) => (
          <View>
            <SectionHead
              title={section.title}
              icon={section.icon}
              open={!folded[section.key]}
              onToggle={() => fold(section.key)}
              actions={
                section.key === "channels"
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
                  : section.key === "agents"
                    ? [
                        { icon: "add", label: "Add an agent", onPress: () => navigation.navigate("Agents") },
                        { icon: "ellipsis-vertical", label: "Manage agents", onPress: () => navigation.navigate("Agents") },
                      ]
                    : []
              }
            />
            {section.key === "channels" && filtering && !folded.channels && (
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
        )}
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
          { label: "Manage agents", icon: "people-outline", onPress: () => navigation.navigate("Agents") },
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
      <AgentConfigSheet
        visible={configAgent !== null}
        agentId={configAgent?.id ?? "main"}
        agentName={configAgent?.name ?? assistant}
        room={configAgent?.room ?? room}
        onClose={() => setConfigAgent(null)}
        onOpenDetails={(a) => navigation.navigate("AgentDetail", { id: a.id, name: a.name })}
      />
    </Screen>
  );
}

// What you can do with a Scope: star it, its agents, its notifications, and for a project's room pause or archive.
function roomActions(
  room: RoomRow,
  on: {
    starred: boolean;
    star: (on: boolean) => void;
    agents?: () => void;
    notifications: () => void;
    apply: (set: { id: number; status: string; pausedUntil?: string }) => void;
  },
): SheetAction[] {
  const actions: SheetAction[] = [
    on.starred
      ? { label: "Unstar", icon: "star", onPress: () => on.star(false) }
      : { label: "Star", icon: "star-outline", onPress: () => on.star(true) },
    ...(on.agents ? [{ label: "Agents in this channel", icon: "people-outline" as const, onPress: on.agents }] : []),
    { label: "Notifications", icon: "notifications-outline", onPress: on.notifications },
  ];
  const id = room.project;
  const { apply } = on;
  if (id === null || id === undefined) return actions;
  if (isArchived(room)) {
    return [...actions, { label: "Unarchive", icon: "archive-outline", onPress: () => apply({ id, status: "active" }) }];
  }
  return [
    ...actions,
    ...(isPaused(room)
      ? [{ label: "Resume now", icon: "play-circle-outline" as const, onPress: () => apply({ id, status: "active" }) }]
      : []),
    { label: "Pause for a week", icon: "pause-circle-outline", onPress: () => apply({ id, status: "paused", pausedUntil: dayFromNow(7) }) },
    {
      label: "Pause for a month",
      icon: "pause-circle-outline",
      onPress: () => apply({ id, status: "paused", pausedUntil: dayFromNow(30) }),
    },
    { label: "Archive", icon: "archive-outline", destructive: true, onPress: () => apply({ id, status: "archived" }) },
  ];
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
      <Text
        weight={unread ? "700" : "400"}
        tone={unread ? "primary" : off || quiet ? "tertiary" : "secondary"}
        numberOfLines={1}
        style={styles.fill}
      >
        {room.name}
      </Text>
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
