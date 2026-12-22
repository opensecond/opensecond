import { Fragment, useMemo, useState } from "react";
import { Pressable, ScrollView, StyleSheet, View } from "react-native";
import type { Agent, RoomRow, SpaceView } from "@/api";
import { inBackground } from "@/log";
import { openChat } from "@/navigation/openChat";
import { usePrefs } from "@/state/hooks";
import { useAgents, useOpenSecondState } from "@/state/queries";
import { useSpaces } from "@/state/spaces";
import { minTap, useTheme } from "@/theme";
import { Button, EmptyState, ErrorState, Icon, Loading, Screen, TeammateAvatar, Text, castRoleFor, usePullRefresh } from "@/ui";
import { NewTeammateSheet } from "./NewTeammateSheet";
import {
  PERSONAL_SPACE_ID,
  calmStatus,
  chiefOfStaffOf,
  groupTeammatesBySpace,
  humanRoleSummary,
  userSpaces,
  type ChiefOfStaff,
  type SpaceTeammateGroup,
} from "./spaceTeammates";

export interface SpaceTeammatesContentProps {
  groups: readonly SpaceTeammateGroup[];
  spaces: readonly SpaceView[];
  selectedSpaceId: number | null;
  chief: ChiefOfStaff;
  onSelectSpace: (spaceId: number | null) => void;
  onOpenTeammate: (agent: Agent) => void;
  onOpenChat: (room: number) => void;
  onNewTeammate: () => void;
}

/**
 * Pure Space-native teammates view: clean Space pills (when >1 Space exists),
 * airy grouped Space cards with Avatar, Name, 1 plain-English line, subtle status
 * only when needing your OK or paused, and one effortless `Chat` tap target.
 */
export function SpaceTeammatesContent({
  groups,
  spaces,
  selectedSpaceId,
  chief,
  onSelectSpace,
  onOpenTeammate,
  onOpenChat,
  onNewTeammate,
}: SpaceTeammatesContentProps) {
  const { colors, warm } = useTheme();
  const visibleSpaces = userSpaces(spaces);

  return (
    <View style={styles.root}>
      {visibleSpaces.length > 1 ? (
        <ScrollView horizontal showsHorizontalScrollIndicator={false} contentContainerStyle={styles.spacePills} accessibilityRole="tablist">
          {[{ id: null as number | null, name: "All Spaces" }, ...visibleSpaces.map((s) => ({ id: s.id, name: s.name }))].map((chip) => {
            const active = chip.id === selectedSpaceId;
            return (
              <Pressable
                key={chip.id ?? "all"}
                testID={chip.id === null ? "space-pill-all" : `space-pill-${chip.id}`}
                accessibilityRole="tab"
                accessibilityState={{ selected: active }}
                onPress={() => onSelectSpace(chip.id)}
                style={[
                  styles.pill,
                  {
                    backgroundColor: active ? colors.brand : colors.surface,
                    borderColor: active ? colors.brand : colors.borderDefault,
                  },
                ]}
              >
                <Text style={[styles.pillText, { color: active ? colors.onBrand : colors.textSecondary }]}>{chip.name}</Text>
              </Pressable>
            );
          })}
        </ScrollView>
      ) : null}

      {groups.map((group) => (
        <View key={group.spaceId} testID={`space-group-${group.spaceId}`} style={styles.group}>
          <Text accessibilityRole="header" style={[styles.sectionLabel, { color: colors.textTertiary }]}>
            {group.spaceName.toUpperCase()}
          </Text>

          {group.teammates.length === 0 ? (
            <View style={[styles.emptyCard, { backgroundColor: colors.surface, borderColor: colors.borderDefault }]}>
              <EmptyState
                icon="people-outline"
                title={`No teammates in ${group.spaceName} yet`}
                message={`Tell ${chief.name} who you need and they will set one up here.`}
              />
            </View>
          ) : (
            <View style={[styles.card, { backgroundColor: colors.surface, borderColor: colors.borderDefault }]}>
              {group.teammates.map((agent, index) => {
                const isMain = agent.id === "main";
                const status = calmStatus(agent);
                const roleLine = humanRoleSummary(agent, group.spaceName);
                const avatarRole = castRoleFor({ id: agent.id, name: agent.name, lead: isMain });
                return (
                  <Fragment key={agent.id}>
                    {index > 0 ? <View style={[styles.divider, { backgroundColor: colors.borderLight }]} /> : null}
                    <Pressable
                      testID={`teammate-row-${agent.id}`}
                      onPress={() => onOpenTeammate(agent)}
                      accessibilityRole="button"
                      accessibilityLabel={`${agent.name}. ${roleLine}${status ? `. ${status.label}` : ""}`}
                      style={({ pressed }) => [styles.row, { backgroundColor: pressed ? colors.surfaceL3 : "transparent" }]}
                    >
                      <TeammateAvatar
                        role={avatarRole}
                        name={agent.name}
                        lead={isMain}
                        state={!agent.enabled ? "sleep" : status?.tone === "needs" ? "waiting" : "idle"}
                        size={44}
                      />

                      <View style={styles.rowBody}>
                        <View style={styles.nameLine}>
                          <Text numberOfLines={1} style={[styles.name, { color: colors.text }]}>
                            {agent.name}
                          </Text>
                          {isMain ? <Text style={[styles.mainCaption, { color: colors.textTertiary }]}>Main assistant</Text> : null}
                        </View>
                        <Text numberOfLines={1} style={[styles.summary, { color: colors.textSecondary }]}>
                          {roleLine}
                        </Text>
                        {status ? (
                          <View testID={`teammate-status-${agent.id}`} style={styles.statusRow}>
                            {status.tone === "needs" ? <View style={[styles.sunDot, { backgroundColor: warm.sun }]} /> : null}
                            <Text
                              numberOfLines={1}
                              style={[styles.statusText, { color: status.tone === "needs" ? warm.waitingInk : colors.textTertiary }]}
                            >
                              {status.label}
                            </Text>
                          </View>
                        ) : null}
                      </View>

                      <Pressable
                        testID={`teammate-chat-${agent.id}`}
                        onPress={(e) => {
                          e.stopPropagation();
                          onOpenChat(agent.room);
                        }}
                        accessibilityRole="button"
                        accessibilityLabel={`Chat with ${agent.name}`}
                        style={({ pressed }) => [
                          styles.chatBtn,
                          {
                            backgroundColor: pressed ? colors.surfaceL4 : colors.controlFill,
                            borderColor: colors.borderDefault,
                          },
                        ]}
                      >
                        <Text style={[styles.chatText, { color: colors.text }]}>Chat</Text>
                      </Pressable>
                    </Pressable>
                  </Fragment>
                );
              })}
            </View>
          )}
        </View>
      ))}

      <View testID="space-teammates-new">
        <Button label="New teammate" icon="add-outline" variant="secondary" block onPress={onNewTeammate} />
      </View>

      <Pressable
        onPress={onNewTeammate}
        accessibilityRole="button"
        accessibilityLabel={`Tell ${chief.name} who you need`}
        style={styles.hintRow}
      >
        <Icon name="sparkles-outline" size={14} color={colors.textTertiary} />
        <Text style={[styles.hintText, { color: colors.textTertiary }]}>{`Or tell ${chief.name} who you need`}</Text>
      </Pressable>
    </View>
  );
}

/** Connected Space-native Teammates screen used by both Home's team pill and Settings. */
export function SpaceTeammatesView({
  navigation,
}: {
  navigation: {
    navigate(name: "AgentDetail", params: { id: string; name?: string }): void;
    navigate(name: "ImportTeammate", params?: { slug?: string }): void;
    popTo(name: "Chat", params: { room?: number; draft?: string }): void;
  };
}) {
  const { spacing } = useTheme();
  const state = useOpenSecondState();
  const agents = useAgents();
  const spaces = useSpaces();
  const initialSpace = usePrefs((s) => s.space);
  const [selectedSpaceId, setSelectedSpaceId] = useState<number | null>(initialSpace);
  const [adding, setAdding] = useState(false);

  const pull = usePullRefresh(async () => {
    await Promise.all([state.refetch(), agents.refetch(), spaces.refetch()]);
  });

  const roomList: readonly RoomRow[] = useMemo(() => state.data?.rooms ?? [], [state.data?.rooms]);
  const spaceList: readonly SpaceView[] = useMemo(() => spaces.data?.spaces ?? [], [spaces.data?.spaces]);
  const agentList: readonly Agent[] = useMemo(() => agents.data ?? [], [agents.data]);
  const chief = useMemo(() => chiefOfStaffOf(state.data, agentList), [agentList, state.data]);
  const groups = useMemo(
    () => groupTeammatesBySpace(agentList, spaceList, roomList, selectedSpaceId),
    [agentList, roomList, selectedSpaceId, spaceList],
  );

  if (agents.isPending && agentList.length === 0) return <Loading />;
  if (agents.isError && agentList.length === 0) {
    return <ErrorState message={agents.error.message} onRetry={() => inBackground(agents.refetch(), "SpaceTeammatesView: refetch")} />;
  }

  return (
    <Screen scroll {...pull}>
      <View style={{ paddingBottom: spacing.xl }}>
        <SpaceTeammatesContent
          groups={groups}
          spaces={spaceList}
          selectedSpaceId={selectedSpaceId}
          chief={chief}
          onSelectSpace={setSelectedSpaceId}
          onOpenTeammate={(agent) => navigation.navigate("AgentDetail", { id: agent.id, name: agent.name })}
          onOpenChat={(room) => openChat(navigation, { room })}
          onNewTeammate={() => setAdding(true)}
        />
      </View>

      <NewTeammateSheet
        visible={adding}
        chief={chief}
        spaces={spaceList}
        defaultSpaceId={selectedSpaceId ?? PERSONAL_SPACE_ID}
        onClose={() => setAdding(false)}
        onAskChief={(prompt) => openChat(navigation, { room: chief.room, draft: prompt })}
        onCreated={(created) => navigation.navigate("AgentDetail", { id: created.id, name: created.name })}
        onImport={() => navigation.navigate("ImportTeammate")}
      />
    </Screen>
  );
}

const styles = StyleSheet.create({
  root: { gap: 20 },
  spacePills: { gap: 8, paddingVertical: 2 },
  pill: {
    minHeight: 34,
    paddingHorizontal: 14,
    borderRadius: 999,
    borderWidth: 1,
    alignItems: "center",
    justifyContent: "center",
  },
  pillText: { fontSize: 13.5, lineHeight: 18, fontWeight: "600", letterSpacing: -0.15 },
  group: { gap: 8 },
  sectionLabel: {
    fontSize: 12,
    lineHeight: 16,
    fontWeight: "600",
    letterSpacing: 0.8,
    paddingHorizontal: 6,
  },
  card: { borderRadius: 18, borderWidth: 1, overflow: "hidden" },
  emptyCard: { borderRadius: 18, borderWidth: 1, paddingVertical: 12 },
  divider: { height: 1, marginLeft: 72 },
  row: {
    flexDirection: "row",
    alignItems: "center",
    gap: 13,
    paddingHorizontal: 14,
    paddingVertical: 13,
    minHeight: 74,
  },
  rowBody: { flex: 1, minWidth: 0, gap: 2 },
  nameLine: { flexDirection: "row", alignItems: "baseline", gap: 8, minWidth: 0 },
  name: { fontSize: 16, lineHeight: 21, fontWeight: "600", letterSpacing: -0.3, flexShrink: 1 },
  mainCaption: { fontSize: 12, lineHeight: 16, fontWeight: "500" },
  summary: { fontSize: 13.5, lineHeight: 18 },
  statusRow: { flexDirection: "row", alignItems: "center", gap: 6, marginTop: 2 },
  sunDot: { width: 6, height: 6, borderRadius: 3 },
  statusText: { fontSize: 12.5, lineHeight: 16, fontWeight: "600" },
  chatBtn: {
    minHeight: 34,
    minWidth: minTap + 10,
    paddingHorizontal: 14,
    borderRadius: 999,
    borderWidth: 1,
    alignItems: "center",
    justifyContent: "center",
  },
  chatText: { fontSize: 13.5, lineHeight: 17, fontWeight: "600" },
  hintRow: {
    flexDirection: "row",
    alignItems: "center",
    justifyContent: "center",
    gap: 6,
    marginTop: -8,
    paddingVertical: 4,
  },
  hintText: { fontSize: 13, lineHeight: 18 },
});
