import { Fragment, useMemo, useState } from "react";
import { Alert, Pressable, ScrollView, StyleSheet, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import type { Agent, RoomRow, SpaceView } from "@/api";
import { FloatingPage, useFloatingChrome } from "@/features/settings/FloatingPage";
import { inBackground } from "@/log";
import { openChat } from "@/navigation/openChat";
import type { ChatTeammateContext, RootStackParamList } from "@/navigation/types";
import { useAgents, useOpenAgentDm, useOpenSecondState } from "@/state/queries";
import { useSpaces } from "@/state/spaces";
import { useTheme } from "@/theme";
import {
  EditorialHeading,
  EmptyState,
  ErrorState,
  GlassCircle,
  GlassPill,
  Icon,
  Loading,
  TeammateAvatar,
  Text,
  WarmGlow,
  castRoleFor,
  usePullRefresh,
} from "@/ui";
import { NewTeammateSheet } from "./NewTeammateSheet";
import {
  PERSONAL_SPACE_ID,
  avatarTileBg,
  calmStatus,
  chiefOfStaffOf,
  groupTeammatesBySpace,
  humanRoleSummary,
  newTeammateContext,
  newTeammatePrompt,
  spaceNameOf,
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
  onMessageAgent?: (agent: Agent) => void;
  onNewTeammate?: () => void;
}

/**
 * Pure Space-native teammates body matching W11.1L/D: warm editorial heading, Space section headers
 * with icons & counts, rounded-square tinted avatar tiles, inline `Main assistant`/`Paused` badges,
 * amber waiting line only when needing your OK, and crisp `Chat` pills.
 */
export function SpaceTeammatesContent({
  groups,
  spaces,
  selectedSpaceId,
  chief,
  onSelectSpace,
  onOpenTeammate,
  onOpenChat,
  onMessageAgent,
}: SpaceTeammatesContentProps) {
  const { colors, scheme, warm } = useTheme();
  const visibleSpaces = userSpaces(spaces);
  const showFilterPills = visibleSpaces.length > 2 || selectedSpaceId !== null;
  const waitingColor = scheme === "dark" ? warm.waitingInk : "#9A5B00";
  const cardBg = scheme === "dark" ? colors.surfaceL1 : colors.surface;
  const badgeBg = scheme === "dark" ? colors.surfaceL3 : colors.controlFill;
  const chatBg = scheme === "dark" ? colors.surfaceL2 : colors.surface;

  return (
    <View style={styles.root}>
      <View style={styles.headerBlock}>
        <EditorialHeading lead="Your" serif="teammates" size={30} testID="teammates-heading" />
        <Text style={[styles.subtitle, { color: colors.textSecondary }]}>{`Grouped by Space. Ask ${chief.name} to tune anyone.`}</Text>
      </View>

      {showFilterPills ? (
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
                    borderColor: active ? colors.brand : warm.glassEdge,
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
          <View style={styles.sectionHeader} accessibilityRole="header">
            <Icon name={group.personal ? "home" : "briefcase"} weight="regular" size={14} color={colors.textSecondary} />
            <Text style={[styles.sectionName, { color: colors.textSecondary }]}>{group.spaceName}</Text>
            <Text style={[styles.sectionCount, { color: colors.textTertiary }]}>{group.teammates.length}</Text>
          </View>

          {group.teammates.length === 0 ? (
            <View style={[styles.emptyCard, { backgroundColor: cardBg, borderColor: warm.glassEdge }]}>
              <EmptyState
                icon="people-outline"
                title={`No teammates in ${group.spaceName} yet`}
                message={`Tell ${chief.name} who you need and they will set one up here.`}
              />
            </View>
          ) : (
            <View style={[styles.card, { backgroundColor: cardBg, borderColor: warm.glassEdge }]}>
              {group.teammates.map((agent, index) => {
                const isMain = agent.id === "main";
                const status = calmStatus(agent);
                const roleLine = humanRoleSummary(agent, group.spaceName);
                const avatarRole = castRoleFor({ id: agent.id, name: agent.name, lead: isMain });
                const badgeLabel = isMain ? "Main assistant" : !agent.enabled ? "Paused" : null;
                return (
                  <Fragment key={agent.id}>
                    {index > 0 ? <View style={[styles.divider, { backgroundColor: warm.glassEdge }]} /> : null}
                    <Pressable
                      testID={`teammate-row-${agent.id}`}
                      onPress={() => onOpenTeammate(agent)}
                      accessibilityRole="button"
                      accessibilityLabel={`${agent.name}. ${roleLine}${status ? `. ${status.label}` : ""}`}
                      style={({ pressed }) => [styles.row, { backgroundColor: pressed ? colors.surfaceL3 : "transparent" }]}
                    >
                      <View
                        style={[
                          styles.avatarTile,
                          { backgroundColor: avatarTileBg(avatarRole, scheme), opacity: agent.enabled ? 1 : 0.72 },
                        ]}
                      >
                        <TeammateAvatar
                          role={avatarRole}
                          name={agent.name}
                          lead={isMain}
                          state={!agent.enabled ? "sleep" : "idle"}
                          size={38}
                        />
                      </View>

                      <View style={styles.rowBody}>
                        <View style={styles.nameLine}>
                          <Text numberOfLines={1} style={[styles.name, { color: agent.enabled ? colors.text : colors.textSecondary }]}>
                            {agent.name}
                          </Text>
                          {badgeLabel ? (
                            <View style={[styles.inlineBadge, { backgroundColor: badgeBg }]}>
                              <Text style={[styles.inlineBadgeText, { color: colors.textSecondary }]}>{badgeLabel}</Text>
                            </View>
                          ) : null}
                        </View>
                        <Text numberOfLines={1} style={[styles.summary, { color: colors.textSecondary }]}>
                          {roleLine}
                        </Text>
                        {status?.tone === "needs" ? (
                          <View testID={`teammate-status-${agent.id}`} style={styles.statusRow}>
                            <View style={[styles.sunDot, { backgroundColor: warm.sun }]} />
                            <Text numberOfLines={1} style={[styles.statusText, { color: waitingColor }]}>
                              {status.label}
                            </Text>
                          </View>
                        ) : null}
                      </View>

                      <Pressable
                        testID={`teammate-chat-${agent.id}`}
                        onPress={(e) => {
                          e.stopPropagation();
                          if (onMessageAgent) {
                            onMessageAgent(agent);
                            return;
                          }
                          const dmId = agent.dmRoomId ?? agent.room;
                          if (dmId != null) onOpenChat(dmId);
                        }}
                        accessibilityRole="button"
                        accessibilityLabel={`Chat with ${agent.name}`}
                        style={({ pressed }) => [
                          styles.chatBtn,
                          {
                            backgroundColor: pressed ? colors.surfaceL3 : chatBg,
                            borderColor: warm.glassEdge,
                          },
                        ]}
                      >
                        <Text style={[styles.chatText, { color: agent.enabled ? colors.text : colors.textSecondary }]}>Chat</Text>
                      </Pressable>
                    </Pressable>
                  </Fragment>
                );
              })}
            </View>
          )}
        </View>
      ))}
    </View>
  );
}

/** Signature W11.1 floating Liquid Glass bottom bar: 1-tap straight to Chief of Staff chat. */
export function FloatingNewTeammateBar({ chief, spaceName, onPress }: { chief: ChiefOfStaff; spaceName: string; onPress: () => void }) {
  const { colors } = useTheme();
  const insets = useSafeAreaInsets();
  const bottom = Math.max(insets.bottom, 12) + 6;
  return (
    <View pointerEvents="box-none" style={[styles.floatingWrap, { bottom }]}>
      <GlassPill interactive style={styles.floatingBar}>
        <Pressable
          testID="space-teammates-new"
          onPress={onPress}
          accessibilityRole="button"
          accessibilityLabel={`New teammate. Tell ${chief.name} who you need in ${spaceName}`}
          style={({ pressed }) => [styles.floatingInner, pressed && styles.floatingPressed]}
        >
          <View style={[styles.plusCircle, { backgroundColor: colors.brand }]}>
            <Icon name="add-outline" size={22} color={colors.onBrand} />
          </View>
          <View style={styles.floatingText}>
            <Text numberOfLines={1} style={[styles.floatingTitle, { color: colors.text }]}>
              New teammate
            </Text>
            <Text numberOfLines={1} style={[styles.floatingSub, { color: colors.textSecondary }]}>
              {`Tell ${chief.name} who you need`}
            </Text>
          </View>
          <TeammateAvatar role="lead" name={chief.name} size={28} />
          <Icon name="chevron-forward" size={16} color={colors.textTertiary} />
        </Pressable>
      </GlassPill>
    </View>
  );
}

/** Connected Space-native Teammates screen matching W11.1L/D with floating Liquid Glass chrome. */
export function SpaceTeammatesView({
  navigation,
}: {
  navigation: {
    goBack(): void;
    setOptions(options: { headerShown: boolean }): void;
    navigate(name: "AgentDetail", params: { id: string; name?: string }): void;
    navigate(name: "ImportTeammate", params?: { slug?: string }): void;
    popTo(name: "Chat", params: NonNullable<RootStackParamList["Chat"]>): void;
  };
}) {
  useFloatingChrome(navigation);
  const { colors } = useTheme();
  const state = useOpenSecondState();
  const agents = useAgents();
  const spaces = useSpaces();
  const openAgentDm = useOpenAgentDm();
  const [selectedSpaceId, setSelectedSpaceId] = useState<number | null>(null);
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
  const activeSpaceId = selectedSpaceId ?? PERSONAL_SPACE_ID;
  const activeSpaceName = useMemo(() => spaceNameOf(activeSpaceId, userSpaces(spaceList)), [activeSpaceId, spaceList]);

  const askChiefNew = (prompt: string, spaceName: string) => {
    const context: ChatTeammateContext = newTeammateContext(spaceName);
    openChat(navigation, { room: chief.room, draft: prompt, teammateContext: context });
  };

  if (agents.isPending && agentList.length === 0) return <Loading />;
  if (agents.isError && agentList.length === 0) {
    return <ErrorState message={agents.error.message} onRetry={() => inBackground(agents.refetch(), "SpaceTeammatesView: refetch")} />;
  }

  return (
    <View style={[styles.screen, { backgroundColor: colors.background }]}>
      <FloatingPage
        testID="space-teammates"
        title="Teammates"
        onBack={() => navigation.goBack()}
        right={<GlassCircle testID="space-teammates-add" icon="add-outline" label="New teammate" onPress={() => setAdding(true)} />}
        footSpace={86}
        overlay={
          <FloatingNewTeammateBar
            chief={chief}
            spaceName={activeSpaceName}
            onPress={() => askChiefNew(newTeammatePrompt(activeSpaceName), activeSpaceName)}
          />
        }
        {...pull}
      >
        <View style={styles.glowAnchor} pointerEvents="none">
          <WarmGlow height={300} />
        </View>
        <SpaceTeammatesContent
          groups={groups}
          spaces={spaceList}
          selectedSpaceId={selectedSpaceId}
          chief={chief}
          onSelectSpace={setSelectedSpaceId}
          onOpenTeammate={(agent) => navigation.navigate("AgentDetail", { id: agent.id, name: agent.name })}
          onOpenChat={(room) => openChat(navigation, { room })}
          onMessageAgent={(agent) => {
            const dmId = agent.dmRoomId ?? agent.room;
            if (dmId != null) {
              openChat(navigation, { room: dmId });
              return;
            }
            openAgentDm
              .mutateAsync({ id: agent.id })
              .then((res) => {
                if (res.dmRoomId != null) openChat(navigation, { room: res.dmRoomId });
              })
              .catch((err: unknown) => {
                Alert.alert("Couldn't open chat", err instanceof Error ? err.message : "Try again.");
              });
          }}
          onNewTeammate={() => setAdding(true)}
        />
      </FloatingPage>

      <NewTeammateSheet
        visible={adding}
        chief={chief}
        spaces={spaceList}
        defaultSpaceId={activeSpaceId}
        onClose={() => setAdding(false)}
        onAskChief={askChiefNew}
        onCreated={(created) => navigation.navigate("AgentDetail", { id: created.id, name: created.name })}
        onImport={() => navigation.navigate("ImportTeammate")}
      />
    </View>
  );
}

const styles = StyleSheet.create({
  screen: { flex: 1 },
  glowAnchor: { position: "absolute", top: -120, left: -16, right: -16, height: 300 },
  root: { gap: 20, paddingTop: 6 },
  headerBlock: { gap: 4, paddingHorizontal: 2 },
  subtitle: { fontSize: 14.5, lineHeight: 20 },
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
  group: { gap: 9 },
  sectionHeader: {
    flexDirection: "row",
    alignItems: "center",
    gap: 7,
    paddingHorizontal: 6,
  },
  sectionName: { fontSize: 13.5, lineHeight: 18, fontWeight: "600", letterSpacing: -0.1 },
  sectionCount: { fontSize: 13, lineHeight: 18, fontWeight: "500" },
  card: { borderRadius: 22, borderWidth: 1, overflow: "hidden" },
  emptyCard: { borderRadius: 22, borderWidth: 1, paddingVertical: 12 },
  divider: { height: StyleSheet.hairlineWidth, marginHorizontal: 16 },
  row: {
    flexDirection: "row",
    alignItems: "center",
    gap: 13,
    paddingHorizontal: 14,
    paddingVertical: 14,
    minHeight: 78,
  },
  avatarTile: {
    width: 48,
    height: 48,
    borderRadius: 14,
    alignItems: "center",
    justifyContent: "center",
    flexShrink: 0,
  },
  rowBody: { flex: 1, minWidth: 0, gap: 2 },
  nameLine: { flexDirection: "row", alignItems: "center", gap: 8, minWidth: 0 },
  name: { fontSize: 16, lineHeight: 21, fontWeight: "600", letterSpacing: -0.3, flexShrink: 1 },
  inlineBadge: { borderRadius: 999, paddingHorizontal: 9, paddingVertical: 2.5, flexShrink: 0 },
  inlineBadgeText: { fontSize: 12, lineHeight: 15, fontWeight: "500" },
  summary: { fontSize: 13.5, lineHeight: 18 },
  statusRow: { flexDirection: "row", alignItems: "center", gap: 6, marginTop: 2 },
  sunDot: { width: 7, height: 7, borderRadius: 3.5 },
  statusText: { fontSize: 13, lineHeight: 17, fontWeight: "600" },
  chatBtn: {
    minHeight: 34,
    paddingHorizontal: 16,
    borderRadius: 999,
    borderWidth: 1,
    alignItems: "center",
    justifyContent: "center",
    flexShrink: 0,
  },
  chatText: { fontSize: 14, lineHeight: 18, fontWeight: "600" },
  floatingWrap: { position: "absolute", left: 16, right: 16, zIndex: 25 },
  floatingBar: { height: 64 },
  floatingInner: {
    flex: 1,
    flexDirection: "row",
    alignItems: "center",
    gap: 12,
    paddingLeft: 10,
    paddingRight: 16,
  },
  floatingPressed: { opacity: 0.72 },
  plusCircle: { width: 44, height: 44, borderRadius: 22, alignItems: "center", justifyContent: "center" },
  floatingText: { flex: 1, minWidth: 0, gap: 1 },
  floatingTitle: { fontSize: 15.5, lineHeight: 20, fontWeight: "600", letterSpacing: -0.25 },
  floatingSub: { fontSize: 13, lineHeight: 17 },
});
