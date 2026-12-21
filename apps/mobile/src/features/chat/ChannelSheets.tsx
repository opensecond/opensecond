import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useEffect, useMemo, useState, type ReactNode } from "react";
import { Alert, Pressable, ScrollView, StyleSheet, View } from "react-native";
import type { AgentMode, AgentRow, RoomRow, RosterAgent, ScopeAgent, ScopeView, ScopeVisibility } from "@/api";
import { inBackground } from "@/log";
import { api } from "@/services";
import { queryKeys } from "@/state/query";
import { minTap, useTheme } from "@/theme";
import { Icon, Segmented, Sheet, Text, TextField } from "@/ui";
import { AgentEmblem } from "./AgentMarks";
import { MODE_LABEL, MODE_LINE, channelSlug, isBounded, modeOf, rosterName, visibilityOf } from "./channels";

const MODES: readonly { value: AgentMode; label: string }[] = [
  { value: "active", label: MODE_LABEL.active },
  { value: "listen", label: MODE_LABEL.listen },
  { value: "mention", label: MODE_LABEL.mention },
];

/** The Space's Agents to pick from: the owner's assistant first (`main`), then every enabled agent. */
export function spaceAgents(agents: readonly AgentRow[] | null | undefined, assistant: string): { id: string; name: string }[] {
  const others = (agents ?? []).filter((a) => a.id !== "main" && a.enabled).map((a) => ({ id: a.id, name: a.name }));
  return [{ id: "main", name: assistant }, ...others];
}

function failed(title: string) {
  return (error: unknown) => Alert.alert(title, error instanceof Error ? error.message : undefined);
}

export { confirmDeleteChannel } from "./deleteChannel";

/** A row in a sheet: an icon, a title and a line, and what sits on its right. */
function SheetRow({
  icon,
  title,
  line,
  right,
  onPress,
}: {
  icon?: ReactNode;
  title: string;
  line?: string;
  right?: ReactNode;
  onPress?: () => void;
}) {
  const { colors, spacing } = useTheme();
  return (
    <Pressable
      onPress={onPress}
      disabled={!onPress}
      accessibilityRole={onPress ? "button" : undefined}
      accessibilityLabel={line ? `${title}, ${line}` : title}
      style={({ pressed }) => [
        styles.row,
        { gap: spacing.md, minHeight: minTap, paddingVertical: spacing.sm, backgroundColor: pressed ? colors.controlFill : "transparent" },
      ]}
    >
      {icon}
      <View style={styles.fill}>
        <Text numberOfLines={1}>{title}</Text>
        {line ? (
          <Text variant="footnote" tone="secondary" numberOfLines={1}>
            {line}
          </Text>
        ) : null}
      </View>
      {right}
    </Pressable>
  );
}

function Label({ children }: { children: string }) {
  const { spacing } = useTheme();
  return (
    <Text variant="footnote" tone="secondary" weight="600" style={{ marginTop: spacing.lg, marginBottom: spacing.sm }}>
      {children}
    </Text>
  );
}

/**
 * `+` on Channels: a new Channel. Its name (lowercase, words joined with `-`), Public `#` or Private (the Personal
 * Space's default), and the Agents to put in it, each with its mode.
 */
export function CreateChannelSheet({
  visible,
  onClose,
  onCreated,
  agents,
  assistant,
}: {
  visible: boolean;
  onClose: () => void;
  onCreated: (scope: ScopeView) => void;
  agents: readonly AgentRow[] | null | undefined;
  assistant: string;
}) {
  const { colors, spacing } = useTheme();
  const client = useQueryClient();
  const [typed, setTyped] = useState("");
  const [visibility, setVisibility] = useState<ScopeVisibility>("private");
  const [picked, setPicked] = useState<Record<string, AgentMode>>({ main: "active" });
  // Each time it opens, it starts blank.
  const [opened, setOpened] = useState(visible);
  if (opened !== visible) {
    setOpened(visible);
    if (visible) {
      setTyped("");
      setVisibility("private");
      setPicked({ main: "active" });
    }
  }
  const name = channelSlug(typed);
  const choices = useMemo(() => spaceAgents(agents, assistant), [agents, assistant]);
  const create = useMutation({
    mutationFn: () =>
      api.scopes.createChannel({
        name,
        visibility,
        agents: Object.entries(picked).map(([agent, mode]): RosterAgent => ({ agent, mode })),
      }),
    onSuccess: (scope) => {
      inBackground(client.invalidateQueries({ queryKey: queryKeys.allStates }), "ChannelSheets: refresh");
      onCreated(scope);
    },
    onError: failed("Couldn't create the channel"),
  });
  return (
    <Sheet
      visible={visible}
      title="New channel"
      onClose={onClose}
      left={{ label: "Cancel", onPress: onClose }}
      right={{ label: "Create", strong: true, disabled: name === "" || create.isPending, onPress: () => create.mutate() }}
    >
      <ScrollView keyboardShouldPersistTaps="handled" contentContainerStyle={{ paddingHorizontal: spacing.lg, paddingBottom: spacing.xl }}>
        <Label>Name</Label>
        <View style={[styles.row, { gap: spacing.sm }]}>
          <Icon name={visibility === "public" ? "hash" : "lock-closed-outline"} size={18} color={colors.textSecondary} />
          <TextField
            value={typed}
            onChangeText={setTyped}
            placeholder="e.g. plan-the-launch"
            autoCapitalize="none"
            autoCorrect={false}
            accessibilityLabel="Channel name"
            style={styles.fill}
          />
        </View>
        {name !== "" && name !== typed && (
          <Text variant="caption" tone="tertiary" style={{ marginTop: spacing.xs }}>
            {`Will be #${name}`}
          </Text>
        )}
        <Label>Who can see it</Label>
        <Segmented
          accessibilityLabel="Who can see it"
          value={visibility}
          onChange={setVisibility}
          options={[
            { value: "public", label: "# Public" },
            { value: "private", label: "Private" },
          ]}
        />
        <Text variant="caption" tone="tertiary" style={{ marginTop: spacing.xs }}>
          {visibility === "public"
            ? "Everyone in this Space can find and join it."
            : "Only the people and agents you add see that it exists."}
        </Text>
        <Label>Agents</Label>
        {choices.map((agent) => {
          const mode = picked[agent.id];
          return (
            <View key={agent.id} style={{ marginBottom: spacing.sm }}>
              <SheetRow
                icon={<Icon name="person-circle-outline" size={26} color={mode ? colors.accent : colors.textTertiary} weight="duotone" />}
                title={agent.name}
                line={mode ? MODE_LINE[mode] : "Not in this channel"}
                onPress={() =>
                  setPicked((cur) => {
                    const next = { ...cur };
                    if (next[agent.id]) delete next[agent.id];
                    else next[agent.id] = "active";
                    return next;
                  })
                }
                right={
                  <Icon name={mode ? "checkmark-circle" : "ellipse-outline"} size={22} color={mode ? colors.accent : colors.textTertiary} />
                }
              />
              {mode && (
                <Segmented
                  accessibilityLabel={`${agent.name}'s mode`}
                  value={mode}
                  onChange={(next) => setPicked((cur) => ({ ...cur, [agent.id]: next }))}
                  options={MODES}
                />
              )}
            </View>
          );
        })}
      </ScrollView>
    </Sheet>
  );
}

/**
 * `+ Add external people`: let someone from outside the Space into one Thread, Task or Channel (the open one first). A
 * Channel takes them as a member, a Thread or Task as a guest who sees that one conversation only.
 */
export function AddExternalSheet({
  visible,
  onClose,
  rooms,
  initialRoom,
}: {
  visible: boolean;
  onClose: () => void;
  rooms: readonly RoomRow[];
  /** The Scope to invite into first (the open one). */
  initialRoom?: number;
}) {
  const { colors, spacing } = useTheme();
  const client = useQueryClient();
  const [room, setRoom] = useState<number | undefined>(initialRoom);
  const [address, setAddress] = useState("");
  const [name, setName] = useState("");
  // Each time it opens: the open Scope first, nobody typed in yet.
  const [opened, setOpened] = useState(visible);
  if (opened !== visible) {
    setOpened(visible);
    if (visible) {
      setRoom(initialRoom ?? rooms[0]?.id);
      setAddress("");
      setName("");
    }
  }
  const target = rooms.find((r) => r.id === room);
  const guest = target ? isBounded(target) : false;
  const invite = useMutation({
    mutationFn: () =>
      api.scopes.addExternal(room ?? 0, {
        address: address.trim(),
        ...(name.trim() ? { name: name.trim() } : {}),
        role: guest ? "thread_guest" : "member",
      }),
    onSuccess: () => {
      inBackground(client.invalidateQueries({ queryKey: queryKeys.allStates }), "ChannelSheets: refresh");
      onClose();
    },
    onError: failed("Couldn't add them"),
  });
  const ready = room !== undefined && address.trim() !== "" && !invite.isPending;
  return (
    <Sheet
      visible={visible}
      title="Add external people"
      onClose={onClose}
      left={{ label: "Cancel", onPress: onClose }}
      right={{ label: "Add", strong: true, disabled: !ready, onPress: () => invite.mutate() }}
    >
      <ScrollView keyboardShouldPersistTaps="handled" contentContainerStyle={{ paddingHorizontal: spacing.lg, paddingBottom: spacing.xl }}>
        <Label>Who</Label>
        <TextField
          value={address}
          onChangeText={setAddress}
          placeholder="Email address or handle"
          autoCapitalize="none"
          autoCorrect={false}
          keyboardType="email-address"
          accessibilityLabel="Their address"
        />
        <TextField
          value={name}
          onChangeText={setName}
          placeholder="Their name (optional)"
          accessibilityLabel="Their name"
          style={{ marginTop: spacing.sm }}
        />
        <Label>Where</Label>
        {rooms.map((r) => (
          <SheetRow
            key={r.id}
            icon={<ScopeMark room={r} />}
            title={r.name}
            line={isBounded(r) ? "Guest in this thread only" : "Member of this channel"}
            onPress={() => setRoom(r.id)}
            right={room === r.id ? <Icon name="checkmark" size={18} color={colors.accent} /> : null}
          />
        ))}
      </ScrollView>
    </Sheet>
  );
}

/** A Scope's mark: `#` for a public Channel, a lock for a private one, a branch for a Thread or Task. */
export function ScopeMark({ room, size = 16, color }: { room: RoomRow; size?: number; color?: string }) {
  const { colors } = useTheme();
  const tint = color ?? colors.textSecondary;
  if (isBounded(room)) return <Icon name="git-branch-outline" size={size} color={tint} />;
  return <Icon name={visibilityOf(room) === "public" ? "hash" : "lock-closed-outline"} size={size} color={tint} />;
}

/**
 * The roster sheet from a Channel's header: each Agent with its mode (Active, Listen, Mention only) and Remove, `+ Add
 * agent` from the Space's others, and in a Thread or Task, `Invite someone outside…`.
 */
export function RosterSheet({
  visible,
  onClose,
  room,
  agents,
  assistant,
  working,
  editable = true,
  onInviteOutside,
  onOpenAgent,
  onDeleteChannel,
}: {
  visible: boolean;
  onClose: () => void;
  room: RoomRow | undefined;
  agents: readonly AgentRow[] | null | undefined;
  assistant: string;
  /** The roster's Agents running a live turn in this Channel now: a breathing ring marks each. */
  working?: ReadonlySet<string>;
  /** The server keeps rosters, so this one can be changed; an older one's only shows who is there. */
  editable?: boolean;
  onInviteOutside?: () => void;
  /** A tap on an Agent opens its configuration; without it the rows only say who is here. */
  onOpenAgent?: (agent: { id: string; name: string }) => void;
  /** Only provided when the caller verified this room is a deletable channel. */
  onDeleteChannel?: () => void;
}) {
  const { colors, spacing } = useTheme();
  const client = useQueryClient();
  const [roster, setRoster] = useState<ScopeAgent[]>(room?.agents ?? []);
  const [adding, setAdding] = useState(false);
  // Each time it opens on a Scope: the state's roster at once, then the server's own, fresher one.
  const showing = visible ? (room?.id ?? null) : null;
  const [opened, setOpened] = useState<number | null>(null);
  if (opened !== showing) {
    setOpened(showing);
    if (showing !== null) {
      setRoster(room?.agents ?? []);
      setAdding(false);
    }
  }
  useEffect(() => {
    if (showing === null) return;
    const ctrl = new AbortController();
    api.scopes
      .get(showing, ctrl.signal)
      .then((scope) => setRoster(scope.agents))
      .catch(() => undefined);
    return () => ctrl.abort();
  }, [showing]);
  const save = useMutation({
    mutationFn: (next: ScopeAgent[]) =>
      api.scopes.setRoster(room?.id ?? 0, {
        agents: next
          .filter((a) => a.role !== "thread_guest")
          .map((a) => ({ agent: a.agent, mode: modeOf(a), lanePolicy: a.lanePolicy === "per_agent" ? "per_agent" : "per_channel" })),
      }),
    onSuccess: (scope) => {
      setRoster(scope.agents);
      inBackground(client.invalidateQueries({ queryKey: queryKeys.allStates }), "ChannelSheets: refresh");
    },
    onError: failed("Couldn't change the agents"),
  });
  const change = (next: ScopeAgent[]) => {
    const before = roster;
    setRoster(next);
    save.mutate(next, { onError: () => setRoster(before) });
  };
  const others = spaceAgents(agents, assistant).filter((a) => !roster.some((r) => r.agent === a.id));
  const bounded = room ? isBounded(room) : false;
  const privateChannel = room ? !bounded && visibilityOf(room) === "private" : false;
  return (
    <Sheet
      visible={visible}
      title={room ? (bounded ? room.name : `#${room.name}`) : "Agents"}
      onClose={onClose}
      right={{ label: "Done", strong: true, onPress: onClose }}
    >
      <ScrollView contentContainerStyle={{ paddingHorizontal: spacing.lg, paddingBottom: spacing.xl }}>
        <Label>{`Agents · ${roster.length}`}</Label>
        {roster.length === 0 && (
          <Text variant="footnote" tone="tertiary">
            No agents here yet.
          </Text>
        )}
        {roster.map((agent) => {
          const name = rosterName(agent, agents, assistant);
          const guest = agent.role === "thread_guest";
          const busy = working?.has(agent.agent) === true;
          const line = guest
            ? "Guest in this thread"
            : agent.lanePolicy === "per_agent" && !privateChannel
              ? `${MODE_LINE[modeOf(agent)]} · shared across channels`
              : MODE_LINE[modeOf(agent)];
          return (
            <View key={agent.agent} testID={`roster-agent-${agent.agent}`} style={{ marginBottom: spacing.md }}>
              <SheetRow
                icon={
                  <View style={styles.emblemBox}>
                    <AgentEmblem id={agent.agent} name={name} size={24} active={busy} />
                  </View>
                }
                title={name}
                line={busy ? `Working now · ${line}` : line}
                onPress={onOpenAgent ? () => onOpenAgent({ id: agent.agent, name }) : undefined}
                right={
                  <View style={styles.rowRight}>
                    {editable ? (
                      <Pressable
                        onPress={() => change(roster.filter((r) => r.agent !== agent.agent))}
                        accessibilityRole="button"
                        accessibilityLabel={`Remove ${name}`}
                        hitSlop={8}
                      >
                        <Text tone="danger" variant="footnote">
                          Remove
                        </Text>
                      </Pressable>
                    ) : null}
                    {onOpenAgent ? <Icon name="chevron-forward" size={16} color={colors.textTertiary} /> : null}
                  </View>
                }
              />
              {editable && (
                <Segmented
                  accessibilityLabel={`${name}'s mode`}
                  value={modeOf(agent)}
                  onChange={(mode) => change(roster.map((r) => (r.agent === agent.agent ? { ...r, mode } : r)))}
                  options={MODES}
                />
              )}
            </View>
          );
        })}
        {!editable ? null : adding ? (
          others.length === 0 ? (
            <Text variant="footnote" tone="tertiary">
              Every agent in this Space is already here.
            </Text>
          ) : (
            others.map((agent) => (
              <SheetRow
                key={agent.id}
                icon={<Icon name="person-circle-outline" size={26} color={colors.textTertiary} weight="duotone" />}
                title={agent.name}
                line="Add as Active"
                onPress={() => {
                  setAdding(false);
                  change([...roster, { agent: agent.id, name: agent.name, mode: "active", lanePolicy: "per_channel", role: "member" }]);
                }}
                right={<Icon name="add-circle-outline" size={22} color={colors.accent} />}
              />
            ))
          )
        ) : (
          <SheetRow icon={<Icon name="add" size={20} color={colors.accent} />} title="Add agent" onPress={() => setAdding(true)} />
        )}
        {bounded && onInviteOutside && (
          <SheetRow
            icon={<Icon name="person-outline" size={20} color={colors.accent} />}
            title="Invite someone outside…"
            onPress={onInviteOutside}
          />
        )}
        {onDeleteChannel && (
          <View style={{ marginTop: spacing.lg, borderTopWidth: StyleSheet.hairlineWidth, borderTopColor: colors.border }}>
            <SheetRow
              icon={<Icon name="trash-outline" size={20} color={colors.danger} />}
              title="Delete channel"
              line="Permanently remove this channel and its messages"
              onPress={onDeleteChannel}
            />
          </View>
        )}
      </ScrollView>
    </Sheet>
  );
}

const styles = StyleSheet.create({
  emblemBox: { width: 26, height: 26, alignItems: "center", justifyContent: "center" },
  row: { flexDirection: "row", alignItems: "center" },
  rowRight: { flexDirection: "row", alignItems: "center", gap: 8 },
  fill: { flex: 1 },
});
