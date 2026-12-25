import { useState } from "react";
import { Alert, Pressable, RefreshControl, ScrollView, StyleSheet, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import type { GroupInfoResponse, GroupMemberView } from "@/api";
import { inBackground } from "@/log";
import { openChat } from "@/navigation/openChat";
import type { RootScreenProps } from "@/navigation/types";
import { api, roomNotificationsStore, syncEngine } from "@/services";
import { runOptimisticRoomMute } from "@/state/optimisticMutations";
import { useDeleteRoom, useGroupInfo, useOpenAgentDm, useOpenSecondState, usePatchRoom } from "@/state/queries";
import { queryKeys } from "@/state/query";
import { useQueryClient } from "@tanstack/react-query";
import { useTheme } from "@/theme";
import {
  ActionSheet,
  Button,
  ErrorState,
  GlassCircle,
  Icon,
  Loading,
  Segmented,
  TeammateAvatar,
  Text,
  TextField,
  WarmGlow,
  castRoleFor,
  usePullRefresh,
  type IconName,
} from "@/ui";
import { ChannelIcon } from "@/features/notifications/ChannelIcon";
import { AddMembersSheet } from "./AddMembersSheet";
import { canDeleteChannel } from "./channels";
import { confirmDeleteChannel } from "./deleteChannel";
import { modeBadgeLabel } from "./groupEvents";
import { MemberParticipationSheet } from "./MemberParticipationSheet";

type GroupTab = "members" | "shared" | "settings";

export interface GroupInfoContentProps {
  info: GroupInfoResponse;
  busy?: boolean;
  onSaveBrief: (nextBrief: string | null) => void;
  onSearch: () => void;
  onThreads: () => void;
  onApps: () => void;
  onToggleMute: () => void;
  onToggleStar: () => void;
  onOpenNotifications: () => void;
  onAddMembers: () => void;
  onSelectMember: (member: GroupMemberView) => void;
  onDeleteChannel?: () => void;
}

/**
 * Pure presentation for W13.1L/D: Mobile Group Info screen.
 * Always renders `info.spaceName` dynamically in `<Space> · N members` (never hard-coded).
 */
export function GroupInfoContent({
  info,
  busy = false,
  onSaveBrief,
  onSearch,
  onThreads,
  onApps,
  onToggleMute,
  onToggleStar,
  onOpenNotifications,
  onAddMembers,
  onSelectMember,
  onDeleteChannel,
}: GroupInfoContentProps) {
  const { colors, radius, scheme, spacing, warm } = useTheme();
  const [tab, setTab] = useState<GroupTab>("members");
  const [editingBrief, setEditingBrief] = useState(false);
  const [briefDraft, setBriefDraft] = useState(info.groupBrief ?? "");

  const cardBg = scheme === "dark" ? colors.surfaceL1 : colors.surface;
  const headerMeta = `${info.spaceName} · ${info.memberCount} ${info.memberCount === 1 ? "member" : "members"}`;

  const quickActions: readonly { id: string; label: string; icon: IconName; badge?: number; active?: boolean; onPress: () => void }[] = [
    { id: "search", label: "Search", icon: "search-outline", onPress: onSearch },
    { id: "threads", label: "Threads", icon: "chatbubble-outline", badge: info.counts.threads, onPress: onThreads },
    { id: "apps", label: "Apps", icon: "grid-outline", badge: info.counts.appsTools, onPress: onApps },
    {
      id: "mute",
      label: info.muted ? "Muted" : "Mute",
      icon: info.muted ? "notifications-off-outline" : "notifications-outline",
      active: info.muted,
      onPress: onToggleMute,
    },
  ];

  const startBriefEdit = () => {
    setBriefDraft(info.groupBrief ?? "");
    setEditingBrief(true);
  };

  const commitBrief = () => {
    const trimmed = briefDraft.trim();
    onSaveBrief(trimmed.length > 0 ? trimmed : null);
    setEditingBrief(false);
  };

  return (
    <View testID="group-info-content" style={[styles.root, { gap: spacing.lg }]}>
      <View style={styles.hero}>
        <ChannelIcon room={info.room} name={info.name} icon={info.notifications?.notifications?.icon ?? null} size={68} />
        <Text variant="largeTitle" style={styles.center}>
          {info.name}
        </Text>
        <Text testID="group-info-meta" variant="callout" tone="secondary" style={styles.center}>
          {headerMeta}
        </Text>
      </View>

      {editingBrief ? (
        <View
          testID="group-brief-editor"
          style={[
            styles.card,
            { backgroundColor: cardBg, borderColor: colors.borderDefault, borderRadius: radius.lg, padding: 12, gap: 10 },
          ]}
        >
          <TextField
            testID="group-brief-input"
            value={briefDraft}
            onChangeText={(v) => setBriefDraft(v.slice(0, 2000))}
            placeholder="Describe this group's goal and rules…"
            multiline
            accessibilityLabel="Group brief"
          />
          <View style={styles.briefActions}>
            <Button label="Cancel" variant="secondary" onPress={() => setEditingBrief(false)} />
            <Button label="Save" loading={busy} onPress={commitBrief} />
          </View>
        </View>
      ) : (
        <Pressable
          testID="group-brief-pill"
          onPress={startBriefEdit}
          accessibilityRole="button"
          accessibilityLabel="Edit group brief"
          style={({ pressed }) => [
            styles.briefPill,
            { backgroundColor: cardBg, borderColor: scheme === "dark" ? warm.glassEdge : colors.borderDefault, opacity: pressed ? 0.8 : 1 },
          ]}
        >
          <Text numberOfLines={2} tone={info.groupBrief ? "secondary" : "tertiary"} style={styles.briefText}>
            {info.groupBrief || "Add a group brief…"}
          </Text>
          <Text
            weight="600"
            style={{
              color: warm.sunInk,
              backgroundColor: warm.sun,
              paddingHorizontal: 10,
              paddingVertical: 3,
              borderRadius: 999,
              fontSize: 12,
            }}
          >
            Edit
          </Text>
        </Pressable>
      )}

      <View testID="group-info-quick-actions" style={styles.quickRow}>
        {quickActions.map((a) => (
          <Pressable
            key={a.id}
            testID={`group-action-${a.id}`}
            onPress={a.onPress}
            accessibilityRole="button"
            accessibilityLabel={a.label}
            style={({ pressed }) => [styles.quickItem, { opacity: pressed ? 0.7 : 1 }]}
          >
            <View
              style={[
                styles.quickCircle,
                {
                  backgroundColor: a.active ? colors.surfaceL3 : cardBg,
                  borderColor: a.active ? colors.borderHeavy : scheme === "dark" ? warm.glassEdge : colors.borderDefault,
                },
              ]}
            >
              <Icon name={a.icon} size={20} color={a.active ? colors.text : colors.textSecondary} />
              {a.badge && a.badge > 0 ? (
                <View style={[styles.quickBadge, { backgroundColor: colors.text, borderColor: colors.background }]}>
                  <Text style={[styles.quickBadgeText, { color: colors.background }]}>{a.badge > 99 ? "99+" : a.badge}</Text>
                </View>
              ) : null}
            </View>
            <Text variant="caption" tone={a.active ? "primary" : "secondary"} weight="500">
              {a.label}
            </Text>
          </Pressable>
        ))}
      </View>

      <Segmented
        accessibilityLabel="Group info sections"
        value={tab}
        onChange={setTab}
        options={[
          { value: "members", label: "Members" },
          { value: "shared", label: "Shared" },
          { value: "settings", label: "Settings" },
        ]}
      />

      {tab === "members" ? (
        <View style={styles.section}>
          <View style={styles.sectionHead}>
            <Text variant="headline">{`${info.memberCount} ${info.memberCount === 1 ? "member" : "members"}`}</Text>
            <Pressable
              testID="group-add-members-btn"
              onPress={onAddMembers}
              accessibilityRole="button"
              style={[styles.addBtn, { backgroundColor: colors.surfaceL2, borderColor: colors.borderDefault }]}
            >
              <Icon name="add" size={14} color={colors.text} />
              <Text style={[styles.addBtnText, { color: colors.text }]}>Add</Text>
            </Pressable>
          </View>
          <View style={[styles.card, { backgroundColor: cardBg, borderColor: colors.borderDefault, borderRadius: radius.lg }]}>
            <Pressable
              onPress={onAddMembers}
              accessibilityRole="button"
              style={({ pressed }) => [styles.memberRow, pressed && { backgroundColor: colors.surfaceL3 }]}
            >
              <View style={[styles.plusTile, { backgroundColor: colors.statusWarningBg, borderColor: colors.statusWarning }]}>
                <Icon name="add" size={20} color={colors.statusWarningText} />
              </View>
              <Text weight="600" style={styles.fill}>
                Add members
              </Text>
              <Icon name="chevron-forward" size={16} color={colors.textTertiary} />
            </Pressable>

            <View style={[styles.memberRow, { borderTopWidth: StyleSheet.hairlineWidth, borderTopColor: colors.borderLight }]}>
              <View style={[styles.ownerTile, { backgroundColor: colors.surfaceL3, borderColor: colors.borderDefault }]}>
                <Text weight="600" style={{ color: colors.textSecondary, fontSize: 13 }}>
                  You
                </Text>
              </View>
              <View style={styles.fill}>
                <Text weight="500">You</Text>
                <Text variant="footnote" tone="secondary">
                  Owner
                </Text>
              </View>
              <View style={[styles.badge, { backgroundColor: colors.surfaceL2, borderColor: colors.borderDefault }]}>
                <Text style={[styles.badgeText, { color: colors.textSecondary }]}>Owner</Text>
              </View>
            </View>

            {info.members.map((m) => (
              <Pressable
                key={m.agentId}
                testID={`group-member-${m.agentId}`}
                onPress={() => onSelectMember(m)}
                accessibilityRole="button"
                accessibilityLabel={`${m.name}, ${modeBadgeLabel(m.mode)}${m.isLead ? ", Lead" : ""}${m.isGuest ? `, Guest from ${m.homeSpaceName}` : ""}`}
                style={({ pressed }) => [
                  styles.memberRow,
                  { borderTopWidth: StyleSheet.hairlineWidth, borderTopColor: colors.borderLight },
                  pressed && { backgroundColor: colors.surfaceL3 },
                ]}
              >
                <View>
                  <TeammateAvatar
                    role={castRoleFor({ id: m.agentId, name: m.name, lead: m.isLead })}
                    name={m.name}
                    lead={m.isLead}
                    size={40}
                  />
                  <View
                    style={[
                      styles.availDot,
                      {
                        borderColor: cardBg,
                        backgroundColor:
                          m.availabilityStatus === "active"
                            ? colors.statusSuccess
                            : m.availabilityStatus === "busy"
                              ? colors.statusInfo
                              : m.availabilityStatus === "idle"
                                ? colors.statusWarning
                                : colors.textTertiary,
                      },
                    ]}
                  />
                </View>
                <View style={styles.fill}>
                  <View style={styles.nameRow}>
                    <Text weight="500" numberOfLines={1} style={styles.shrink}>
                      {m.name}
                    </Text>
                    {m.isGuest ? (
                      <View style={[styles.badge, { backgroundColor: colors.statusErrorBg, borderColor: colors.statusError }]}>
                        <Text style={[styles.badgeText, { color: colors.statusErrorText }]}>Guest</Text>
                      </View>
                    ) : null}
                  </View>
                  <Text variant="footnote" tone="secondary" numberOfLines={1}>
                    {m.isGuest
                      ? `${[m.role, m.homeSpaceName].filter(Boolean).join(" · ")} · isolated`
                      : m.role || (!m.sharePastMessages ? "From join onward" : "Teammate")}
                  </Text>
                </View>
                <View style={styles.badgesRight}>
                  {m.isLead ? (
                    <View style={[styles.badge, { backgroundColor: colors.statusWarningBg, borderColor: colors.statusWarning }]}>
                      <Text style={[styles.badgeText, { color: colors.statusWarningText }]}>Lead</Text>
                    </View>
                  ) : null}
                  <View style={[styles.badge, { backgroundColor: colors.surfaceL2, borderColor: colors.borderDefault }]}>
                    <Text style={[styles.badgeText, { color: colors.textSecondary }]}>{modeBadgeLabel(m.mode)}</Text>
                  </View>
                </View>
                <Icon name="chevron-forward" size={16} color={colors.textTertiary} />
              </Pressable>
            ))}
          </View>
        </View>
      ) : null}

      {tab === "shared" ? (
        <View style={[styles.card, { backgroundColor: cardBg, borderColor: colors.borderDefault, borderRadius: radius.lg }]}>
          <Pressable onPress={onThreads} style={styles.memberRow} accessibilityRole="button">
            <Icon name="git-branch-outline" size={20} color={colors.textSecondary} />
            <Text style={styles.fill}>Threads</Text>
            <Text tone="tertiary">{info.counts.threads}</Text>
            <Icon name="chevron-forward" size={16} color={colors.textTertiary} />
          </Pressable>
          <View style={[styles.memberRow, { borderTopWidth: StyleSheet.hairlineWidth, borderTopColor: colors.borderLight }]}>
            <Icon name="images-outline" size={20} color={colors.textSecondary} />
            <Text style={styles.fill}>Media & files</Text>
            <Text tone="tertiary">{info.counts.media}</Text>
          </View>
          <View style={[styles.memberRow, { borderTopWidth: StyleSheet.hairlineWidth, borderTopColor: colors.borderLight }]}>
            <Icon name="pin-outline" size={20} color={colors.textSecondary} />
            <Text style={styles.fill}>Pinned messages</Text>
            <Text tone="tertiary">{info.counts.pinned}</Text>
          </View>
          <Pressable
            onPress={onApps}
            style={[styles.memberRow, { borderTopWidth: StyleSheet.hairlineWidth, borderTopColor: colors.borderLight }]}
            accessibilityRole="button"
          >
            <Icon name="grid-outline" size={20} color={colors.textSecondary} />
            <Text style={styles.fill}>Apps & tools</Text>
            <Text tone="tertiary">{info.counts.appsTools}</Text>
            <Icon name="chevron-forward" size={16} color={colors.textTertiary} />
          </Pressable>
        </View>
      ) : null}

      {tab === "settings" ? (
        <View style={[styles.card, { backgroundColor: cardBg, borderColor: colors.borderDefault, borderRadius: radius.lg }]}>
          <Pressable onPress={onOpenNotifications} style={styles.memberRow} accessibilityRole="button">
            <Icon name={info.muted ? "notifications-off-outline" : "notifications-outline"} size={20} color={colors.textSecondary} />
            <Text style={styles.fill}>Notifications</Text>
            <Text tone="tertiary">{info.muted ? "Muted" : "On"}</Text>
            <Icon name="chevron-forward" size={16} color={colors.textTertiary} />
          </Pressable>
          <Pressable
            onPress={onToggleStar}
            style={[styles.memberRow, { borderTopWidth: StyleSheet.hairlineWidth, borderTopColor: colors.borderLight }]}
            accessibilityRole="button"
          >
            <Icon name={info.starred ? "star" : "star-outline"} size={20} color={info.starred ? warm.sun : colors.textSecondary} />
            <Text style={styles.fill}>{info.starred ? "Starred" : "Star group"}</Text>
          </Pressable>
          {onDeleteChannel ? (
            <Pressable
              onPress={onDeleteChannel}
              style={[styles.memberRow, { borderTopWidth: StyleSheet.hairlineWidth, borderTopColor: colors.borderLight }]}
              accessibilityRole="button"
            >
              <Icon name="trash-outline" size={20} color={colors.statusErrorText} />
              <Text style={[styles.fill, { color: colors.statusErrorText }]} weight="600">
                Delete channel
              </Text>
            </Pressable>
          ) : null}
        </View>
      ) : null}
    </View>
  );
}

/** Connected W13.1L/D Group Info screen hosting AddMembersSheet (W13.2) and MemberParticipationSheet (W13.3). */
export function GroupInfoScreen({ route, navigation }: RootScreenProps<"GroupInfo">) {
  const { room } = route.params;
  const { colors, spacing } = useTheme();
  const insets = useSafeAreaInsets();
  const queryClient = useQueryClient();
  const infoQuery = useGroupInfo(room);
  const stateQuery = useOpenSecondState(room);
  const patchRoom = usePatchRoom(room);
  const deleteRoom = useDeleteRoom();
  const openAgentDm = useOpenAgentDm();

  const [addOpen, setAddOpen] = useState(false);
  const [selectedMember, setSelectedMember] = useState<GroupMemberView | null>(null);
  const [moreOpen, setMoreOpen] = useState(false);

  const pull = usePullRefresh(async () => {
    await infoQuery.refetch();
  });

  if (infoQuery.isPending) return <Loading label="Loading group info" />;
  if (infoQuery.isError) {
    return <ErrorState message={infoQuery.error.message} onRetry={() => inBackground(infoQuery.refetch(), "GroupInfo: refetch")} />;
  }

  const info = infoQuery.data;
  const roomRow = stateQuery.data?.rooms?.find((r) => r.id === room);
  const deletable = canDeleteChannel(roomRow ?? { id: room, kind: info.kind, task: null }, {
    mainId: 1,
    agents: stateQuery.data?.agents,
  });

  const liveSelected = selectedMember ? (info.members.find((m) => m.agentId === selectedMember.agentId) ?? selectedMember) : null;

  const toggleMute = () => {
    inBackground(
      runOptimisticRoomMute({
        api,
        queryClient,
        roomNotifications: roomNotificationsStore,
        room,
        patch: { mode: info.muted ? "all" : "muted" },
        onError: (msg) => Alert.alert("Couldn't update notifications", msg),
      }),
      "GroupInfo: toggle mute",
    );
  };

  const toggleStar = () => {
    inBackground(
      (info.starred ? api.scopes.unstar(room) : api.scopes.star(room))
        .then(() =>
          Promise.all([
            queryClient.invalidateQueries({ queryKey: queryKeys.groupInfo(room) }),
            queryClient.invalidateQueries({ queryKey: queryKeys.allStates }),
          ]),
        )
        .catch((err: unknown) => Alert.alert("Couldn't update star", err instanceof Error ? err.message : "Try again.")),
      "GroupInfo: toggle star",
    );
  };

  const handleDelete = () => {
    confirmDeleteChannel(info.name, () => {
      deleteRoom.mutate(room, {
        onSuccess: () => navigation.navigate("Tabs", { screen: "Home" }),
        onError: (err) => Alert.alert("Couldn't delete channel", err instanceof Error ? err.message : "Try again."),
      });
    });
  };

  return (
    <View style={[styles.screen, { backgroundColor: colors.background }]}>
      <WarmGlow height={260} />
      <View style={[styles.topBar, { paddingTop: Math.max(insets.top, 12) + 4, paddingHorizontal: spacing.lg }]}>
        <GlassCircle icon="chevron-back" label="Back" onPress={() => navigation.goBack()} />
        <GlassCircle icon="ellipsis-horizontal" label="More options" onPress={() => setMoreOpen(true)} />
      </View>

      <ScrollView
        contentContainerStyle={{
          paddingHorizontal: spacing.lg,
          paddingTop: spacing.md,
          paddingBottom: Math.max(insets.bottom, 16) + spacing.xl,
        }}
        refreshControl={<RefreshControl refreshing={pull.refreshing} onRefresh={pull.onRefresh} tintColor={colors.accent} />}
      >
        <GroupInfoContent
          info={info}
          busy={patchRoom.isPending}
          onSaveBrief={(groupBrief) =>
            patchRoom.mutate(
              { groupBrief },
              {
                onError: (err) => {
                  const isConflict = err instanceof Error && /updated elsewhere/i.test(err.message);
                  if (isConflict) {
                    inBackground(infoQuery.refetch(), "GroupInfo: refetch after brief conflict");
                    Alert.alert("Group brief updated elsewhere", err.message, [
                      { text: "OK", onPress: () => syncEngine?.clearGroupBriefConflict?.() },
                    ]);
                  } else {
                    Alert.alert("Couldn't save group brief", err instanceof Error ? err.message : "Try again.");
                  }
                },
              },
            )
          }
          onSearch={() => navigation.goBack()}
          onThreads={() => navigation.navigate("Threads", { room })}
          onApps={() => navigation.navigate("Apps")}
          onToggleMute={toggleMute}
          onToggleStar={toggleStar}
          onOpenNotifications={() => navigation.navigate("RoomNotifications", { room, roomName: info.name })}
          onAddMembers={() => setAddOpen(true)}
          onSelectMember={setSelectedMember}
          onDeleteChannel={deletable ? handleDelete : undefined}
        />
      </ScrollView>

      <AddMembersSheet visible={addOpen} room={room} spaceName={info.spaceName} onClose={() => setAddOpen(false)} />

      <MemberParticipationSheet
        visible={liveSelected !== null}
        room={room}
        groupSpaceName={info.spaceName}
        member={liveSelected}
        onClose={() => setSelectedMember(null)}
        onMessageDirect={(member) => {
          openAgentDm
            .mutateAsync({ id: member.agentId })
            .then((res) => {
              if (res.dmRoomId != null) openChat(navigation, { room: res.dmRoomId });
            })
            .catch((err: unknown) => Alert.alert("Couldn't open chat", err instanceof Error ? err.message : "Try again."));
        }}
        onViewAgentInfo={(member) => navigation.navigate("AgentInfo", { id: member.agentId, name: member.name, room })}
      />

      <ActionSheet
        visible={moreOpen}
        title={info.name}
        onClose={() => setMoreOpen(false)}
        actions={[
          { label: "Add members", icon: "person-add-outline", onPress: () => setAddOpen(true) },
          {
            label: "Notifications",
            icon: "notifications-outline",
            onPress: () => navigation.navigate("RoomNotifications", { room, roomName: info.name }),
          },
          { label: info.starred ? "Unstar" : "Star", icon: info.starred ? "star" : "star-outline", onPress: toggleStar },
          { label: "Run on device", icon: "laptop-outline", onPress: () => navigation.navigate("RunOnDevice") },
          ...(deletable ? [{ label: "Delete channel", icon: "trash-outline" as const, destructive: true, onPress: handleDelete }] : []),
        ]}
      />
    </View>
  );
}

const styles = StyleSheet.create({
  screen: { flex: 1 },
  topBar: { flexDirection: "row", alignItems: "center", justifyContent: "space-between", zIndex: 10 },
  root: { flexDirection: "column" },
  hero: { alignItems: "center", gap: 6 },
  center: { textAlign: "center" },
  briefPill: {
    flexDirection: "row",
    alignItems: "center",
    gap: 10,
    paddingHorizontal: 14,
    paddingVertical: 10,
    borderRadius: 999,
    borderWidth: StyleSheet.hairlineWidth,
  },
  briefText: { flex: 1, fontSize: 13.5, lineHeight: 18 },
  briefActions: { flexDirection: "row", justifyContent: "flex-end", gap: 8 },
  quickRow: { flexDirection: "row", justifyContent: "space-around" },
  quickItem: { alignItems: "center", gap: 6, minWidth: 64 },
  quickCircle: {
    width: 48,
    height: 48,
    borderRadius: 24,
    borderWidth: StyleSheet.hairlineWidth,
    alignItems: "center",
    justifyContent: "center",
  },
  quickBadge: {
    position: "absolute",
    top: -3,
    right: -4,
    minWidth: 18,
    height: 18,
    borderRadius: 9,
    borderWidth: 1.5,
    paddingHorizontal: 4,
    alignItems: "center",
    justifyContent: "center",
  },
  quickBadgeText: { fontSize: 10, lineHeight: 12, fontWeight: "700" },
  section: { gap: 8 },
  sectionHead: { flexDirection: "row", alignItems: "center", justifyContent: "space-between", paddingHorizontal: 2 },
  addBtn: {
    flexDirection: "row",
    alignItems: "center",
    gap: 4,
    paddingHorizontal: 10,
    paddingVertical: 5,
    borderRadius: 999,
    borderWidth: StyleSheet.hairlineWidth,
  },
  addBtnText: { fontSize: 12.5, lineHeight: 15, fontWeight: "600" },
  card: { borderWidth: StyleSheet.hairlineWidth, overflow: "hidden" },
  memberRow: { flexDirection: "row", alignItems: "center", gap: 12, paddingHorizontal: 14, paddingVertical: 11 },
  plusTile: {
    width: 40,
    height: 40,
    borderRadius: 12,
    borderWidth: StyleSheet.hairlineWidth,
    alignItems: "center",
    justifyContent: "center",
  },
  ownerTile: {
    width: 40,
    height: 40,
    borderRadius: 20,
    borderWidth: StyleSheet.hairlineWidth,
    alignItems: "center",
    justifyContent: "center",
  },
  availDot: { position: "absolute", right: -1, bottom: -1, width: 11, height: 11, borderRadius: 6, borderWidth: 2 },
  nameRow: { flexDirection: "row", alignItems: "center", gap: 6 },
  badgesRight: { flexDirection: "row", alignItems: "center", gap: 4 },
  badge: { paddingHorizontal: 8, paddingVertical: 3, borderRadius: 999, borderWidth: StyleSheet.hairlineWidth },
  badgeText: { fontSize: 11, lineHeight: 13, fontWeight: "600" },
  fill: { flex: 1, minWidth: 0 },
  shrink: { flexShrink: 1 },
});
