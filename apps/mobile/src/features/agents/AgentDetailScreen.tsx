import { useMemo, useState } from "react";
import { Alert, Platform, Pressable, RefreshControl, ScrollView, StyleSheet, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import type { Agent, Policy } from "@/api";
import { inBackground } from "@/log";
import { openChat } from "@/navigation/openChat";
import type { RootScreenProps } from "@/navigation/types";
import {
  useAgent,
  useAgentSupervisionAction,
  useAgents,
  useApprovers,
  useCreateApprover,
  useDeleteAgent,
  useDeleteApprover,
  useOpenAgentDm,
  useOpenSecondState,
  useReplaceAgentPolicies,
  useReplaceTrustedRequesters,
  useTrustedRequesters,
  useUpdateAgent,
  useUpdateAgentSupervision,
  useUpdateApprover,
} from "@/state/queries";
import { useSpaces } from "@/state/spaces";
import { useTheme } from "@/theme";
import { ErrorState, Icon, Loading, TeammateAvatar, Text, WarmGlow, castRoleFor, usePullRefresh } from "@/ui";
import { SettingsCard, SettingsRow, SettingsSwitch } from "@/ui/SettingsCard";
import {
  PERSONAL_SPACE_ID,
  adjustTeammateContext,
  adjustTeammatePrompt,
  approvalsSummary,
  avatarTileBg,
  chiefOfStaffOf,
  humanRoleSummary,
  monthlyLimitSummary,
  resolveAgentSpaceId,
  spaceNameOf,
  type ChiefOfStaff,
} from "./spaceTeammates";
import { AdvancedTeammateSheet, ApprovalsSheet, MonthlyLimitSheet } from "./TeammateSecondarySheets";

export interface TeammateProfileContentProps {
  agent: Agent;
  spaceName: string;
  isPersonalSpace?: boolean;
  chief: ChiefOfStaff;
  policies: readonly Policy[];
  busy?: boolean;
  onToggleEnabled: (enabled: boolean) => void;
  onMessage: () => void;
  onAskChiefAdjust: (prompt: string) => void;
  onOpenApprovals: () => void;
  onOpenLimit: () => void;
  onOpenAdvanced: () => void;
}

/**
 * Pure calm, minimal Teammate profile sheet matching W11.2L/D: centered rounded-square hero avatar,
 * Space pill with icon, Active switch pill, side-by-side `Message` + `Ask [Chief] to adjust` buttons,
 * whisper caption, 2-row icon summary card, and one quiet `Manual & advanced settings` row.
 */
export function TeammateProfileContent({
  agent,
  spaceName,
  isPersonalSpace,
  chief,
  policies,
  busy = false,
  onToggleEnabled,
  onMessage,
  onAskChiefAdjust,
  onOpenApprovals,
  onOpenLimit,
  onOpenAdvanced,
}: TeammateProfileContentProps) {
  const { colors, scheme, warm } = useTheme();
  const isMain = agent.id === "main";
  const personal = isPersonalSpace ?? (agent.id === "main" || (agent.homeSpace ?? PERSONAL_SPACE_ID) === PERSONAL_SPACE_ID);
  const summary = humanRoleSummary(agent, spaceName);
  const avatarRole = castRoleFor({ id: agent.id, name: agent.name, lead: isMain });
  const approvalsLine = approvalsSummary(agent, policies);
  const limitLine = monthlyLimitSummary(agent);
  const surfaceBg = scheme === "dark" ? colors.surfaceL1 : colors.surface;

  return (
    <View testID="teammate-profile-clean" style={styles.root}>
      {/* Hero Header */}
      <View style={styles.hero}>
        <View
          style={[
            styles.heroTile,
            {
              backgroundColor: avatarTileBg(avatarRole, scheme),
              borderColor: scheme === "dark" ? warm.glassEdge : "transparent",
              opacity: agent.enabled ? 1 : 0.72,
            },
          ]}
        >
          <TeammateAvatar role={avatarRole} name={agent.name} lead={isMain} state={!agent.enabled ? "sleep" : "idle"} size={66} />
        </View>

        <Text style={[styles.name, { color: colors.text }]} accessibilityRole="header">
          {agent.name}
        </Text>

        <View style={styles.metaRow}>
          <View
            testID="teammate-space-pill"
            style={[styles.spacePill, { backgroundColor: scheme === "dark" ? colors.surfaceL2 : surfaceBg, borderColor: warm.glassEdge }]}
          >
            <Icon name={personal ? "home" : "briefcase"} weight="regular" size={13} color={colors.textSecondary} />
            <Text style={[styles.spaceText, { color: colors.textSecondary }]}>{spaceName}</Text>
          </View>
          {isMain ? <Text style={[styles.mainCaption, { color: colors.textTertiary }]}>Main assistant</Text> : null}
        </View>

        <Text numberOfLines={2} style={[styles.summary, { color: colors.textSecondary }]}>
          {summary}
        </Text>

        <View testID="teammate-active-toggle" style={[styles.statusPill, { backgroundColor: surfaceBg, borderColor: warm.glassEdge }]}>
          <View style={[styles.dot, { backgroundColor: agent.enabled ? warm.okDot : colors.textTertiary }]} />
          <Text style={[styles.statusLabel, { color: colors.text }]}>{agent.enabled ? "Active" : "Paused"}</Text>
          {!isMain ? (
            <SettingsSwitch
              testID="teammate-enabled-switch"
              value={agent.enabled}
              disabled={busy}
              label={`${agent.name} active`}
              onChange={onToggleEnabled}
            />
          ) : null}
        </View>
      </View>

      {/* Side-by-side Primary Actions + Whisper Caption */}
      <View style={styles.actionsWrap}>
        <View style={styles.actionsRow}>
          <Pressable
            testID="teammate-message-btn"
            onPress={onMessage}
            accessibilityRole="button"
            accessibilityLabel={`Message ${agent.name}`}
            style={({ pressed }) => [styles.messageBtn, { backgroundColor: colors.brand, opacity: pressed ? 0.85 : 1 }]}
          >
            <Icon name="chatbubble-outline" size={17} color={colors.onBrand} />
            <Text numberOfLines={1} style={[styles.messageText, { color: colors.onBrand }]}>
              Message
            </Text>
          </Pressable>

          <Pressable
            testID="teammate-adjust-btn"
            onPress={() => onAskChiefAdjust(adjustTeammatePrompt(agent))}
            accessibilityRole="button"
            accessibilityLabel={`Ask ${chief.name} to adjust ${agent.name}`}
            style={({ pressed }) => [
              styles.adjustBtn,
              {
                backgroundColor: pressed ? colors.surfaceL3 : surfaceBg,
                borderColor: warm.glassEdge,
              },
            ]}
          >
            <TeammateAvatar role="lead" name={chief.name} size={22} />
            <Text numberOfLines={1} style={[styles.adjustText, { color: colors.text }]}>
              {`Ask ${chief.name} to adjust`}
            </Text>
          </Pressable>
        </View>

        <Text style={[styles.whisper, { color: colors.textTertiary }]}>{`Tell ${chief.name} what to change — no forms or prompts.`}</Text>
      </View>

      {/* Compact 2-Row Human Summary Card with Icons & Chevrons */}
      <SettingsCard testID="teammate-summary-card" inset={64}>
        <SettingsRow
          testID="teammate-row-approvals"
          icon="shield-checkmark-outline"
          title="Approvals"
          subtitle={approvalsLine}
          meta={(agent.pendingApprovals ?? 0) > 0 ? <View style={[styles.sunDot, { backgroundColor: warm.sun }]} /> : undefined}
          onPress={onOpenApprovals}
        />
        <SettingsRow testID="teammate-row-limit" icon="card-outline" title="Monthly limit" subtitle={limitLine} onPress={onOpenLimit} />
      </SettingsCard>

      {/* One Quiet Bottom Row for Power Users */}
      <Pressable
        testID="teammate-row-advanced"
        onPress={onOpenAdvanced}
        accessibilityRole="button"
        accessibilityLabel="Manual and advanced settings"
        style={({ pressed }) => [
          styles.advancedRow,
          {
            backgroundColor: pressed ? colors.surfaceL3 : surfaceBg,
            borderColor: warm.glassEdge,
          },
        ]}
      >
        <View style={styles.advancedLeft}>
          <Icon name="options-outline" size={18} color={colors.textSecondary} />
          <Text style={[styles.advancedLabel, { color: colors.textSecondary }]}>Manual &amp; advanced settings</Text>
        </View>
        <Icon name="chevron-forward" size={16} color={colors.textTertiary} />
      </Pressable>
    </View>
  );
}

/** Connected Teammate profile sheet keeping the main surface calm and offloading power controls to secondary sheets. */
export function AgentDetailScreen({ route, navigation }: RootScreenProps<"AgentDetail">) {
  const { id } = route.params;
  const { colors, scheme, spacing } = useTheme();
  const insets = useSafeAreaInsets();
  const stateQuery = useOpenSecondState();
  const agentQuery = useAgent(id);
  const agentsQuery = useAgents();
  const spacesQuery = useSpaces();
  const approversQuery = useApprovers();
  const requestersQuery = useTrustedRequesters();
  const updateAgent = useUpdateAgent(id);
  const deleteAgent = useDeleteAgent();
  const updateSupervision = useUpdateAgentSupervision(id);
  const supervisionAction = useAgentSupervisionAction(id);
  const replacePolicies = useReplaceAgentPolicies(id);
  const replaceRequesters = useReplaceTrustedRequesters();
  const createApprover = useCreateApprover();
  const updateApprover = useUpdateApprover();
  const deleteApprover = useDeleteApprover();
  const openAgentDm = useOpenAgentDm();

  const [sheet, setSheet] = useState<"none" | "approvals" | "limit" | "advanced">("none");

  const pull = usePullRefresh(async () => {
    await Promise.all([agentQuery.refetch(), approversQuery.refetch(), requestersQuery.refetch(), spacesQuery.refetch()]);
  });

  const allAgents = useMemo(() => agentsQuery.data ?? stateQuery.data?.agents ?? [], [agentsQuery.data, stateQuery.data?.agents]);
  const chief = useMemo(() => chiefOfStaffOf(stateQuery.data, allAgents), [allAgents, stateQuery.data]);

  if (agentQuery.isPending) return <Loading />;
  if (agentQuery.isError) {
    return <ErrorState message={agentQuery.error.message} onRetry={() => inBackground(agentQuery.refetch(), "AgentDetail: refetch")} />;
  }

  const page = agentQuery.data;
  const rooms = stateQuery.data?.rooms ?? [];
  const spaces = spacesQuery.data?.spaces ?? [];
  const spaceId = resolveAgentSpaceId(page.agent, rooms);
  const spaceName = spaceNameOf(spaceId, spaces);
  const isPersonal = spaceId === PERSONAL_SPACE_ID || spaces.find((s) => s.id === spaceId)?.personal === true;
  const approvers = approversQuery.data ?? [];
  const allRequesters = requestersQuery.data?.requesters ?? [];
  const busy =
    updateAgent.isPending ||
    updateSupervision.isPending ||
    supervisionAction.isPending ||
    replacePolicies.isPending ||
    replaceRequesters.isPending ||
    createApprover.isPending ||
    updateApprover.isPending ||
    deleteApprover.isPending;
  const error =
    updateAgent.error?.message ??
    updateSupervision.error?.message ??
    supervisionAction.error?.message ??
    replacePolicies.error?.message ??
    replaceRequesters.error?.message ??
    createApprover.error?.message ??
    updateApprover.error?.message ??
    deleteApprover.error?.message ??
    null;

  return (
    <View style={[styles.screen, { backgroundColor: colors.background }]}>
      <WarmGlow height={260} />
      {Platform.OS !== "ios" ? <View style={[styles.grabber, { backgroundColor: colors.borderDefault }]} /> : null}
      <Pressable
        testID="teammate-profile-close"
        onPress={() => navigation.goBack()}
        accessibilityRole="button"
        accessibilityLabel="Close"
        hitSlop={8}
        style={({ pressed }) => [
          styles.closeBtn,
          {
            backgroundColor: scheme === "dark" ? colors.surfaceL3 : colors.controlFill,
            opacity: pressed ? 0.7 : 1,
          },
        ]}
      >
        <Icon name="close" size={16} color={colors.textSecondary} />
      </Pressable>

      <ScrollView
        contentContainerStyle={[
          styles.scrollContent,
          { paddingHorizontal: spacing.lg, paddingBottom: Math.max(insets.bottom, 16) + spacing.lg },
        ]}
        refreshControl={<RefreshControl refreshing={pull.refreshing} onRefresh={pull.onRefresh} tintColor={colors.accent} />}
      >
        <TeammateProfileContent
          agent={page.agent}
          spaceName={spaceName}
          isPersonalSpace={isPersonal}
          chief={chief}
          policies={page.policies ?? []}
          busy={busy}
          onToggleEnabled={(enabled) => updateAgent.mutate({ enabled })}
          onMessage={() => {
            const target = page.agent.dmRoomId ?? page.agent.room;
            if (target != null) {
              openChat(navigation, { room: target });
              return;
            }
            openAgentDm
              .mutateAsync({ id: page.agent.id })
              .then((res) => {
                if (res.dmRoomId != null) openChat(navigation, { room: res.dmRoomId });
              })
              .catch((err: unknown) => {
                Alert.alert("Couldn't open chat", err instanceof Error ? err.message : "Try again.");
              });
          }}
          onAskChiefAdjust={(prompt) =>
            openChat(navigation, {
              room: chief.room,
              draft: prompt,
              teammateContext: adjustTeammateContext(page.agent, spaceName),
            })
          }
          onOpenApprovals={() => setSheet("approvals")}
          onOpenLimit={() => setSheet("limit")}
          onOpenAdvanced={() => setSheet("advanced")}
        />
        <Pressable
          testID="teammate-open-agent-info"
          onPress={() => navigation.navigate("AgentInfo", { id: page.agent.id, name: page.agent.name })}
          accessibilityRole="button"
          style={({ pressed }) => [
            {
              marginTop: 12,
              flexDirection: "row",
              alignItems: "center",
              justifyContent: "space-between",
              paddingHorizontal: 16,
              paddingVertical: 14,
              borderRadius: 16,
              backgroundColor: scheme === "dark" ? colors.surfaceL1 : colors.surface,
              borderWidth: StyleSheet.hairlineWidth,
              borderColor: colors.borderDefault,
              opacity: pressed ? 0.75 : 1,
            },
          ]}
        >
          <View style={{ flexDirection: "row", alignItems: "center", gap: 10 }}>
            <Icon name="people-outline" size={18} color={colors.textSecondary} />
            <Text weight="500">Groups in common &amp; full profile</Text>
          </View>
          <Icon name="chevron-forward" size={16} color={colors.textTertiary} />
        </Pressable>
      </ScrollView>

      <ApprovalsSheet
        visible={sheet === "approvals"}
        agent={page.agent}
        policies={page.policies ?? []}
        approvers={approvers}
        busy={replacePolicies.isPending}
        error={replacePolicies.error?.message ?? null}
        onSavePolicies={(next) => replacePolicies.mutate({ policies: next })}
        onOpenPendingApprovals={() => navigation.navigate("Approvals", { agent: page.agent.id })}
        onClose={() => setSheet("none")}
      />

      <MonthlyLimitSheet
        visible={sheet === "limit"}
        agent={page.agent}
        busy={updateSupervision.isPending}
        error={updateSupervision.error?.message ?? null}
        onSaveLimit={(budgetLimitCents) => updateSupervision.mutate({ budgetLimitCents }, { onSuccess: () => setSheet("none") })}
        onClose={() => setSheet("none")}
      />

      <AdvancedTeammateSheet
        visible={sheet === "advanced"}
        agent={page.agent}
        allAgents={allAgents}
        policies={page.policies ?? []}
        approvers={approvers}
        allRequesters={allRequesters}
        spaces={spaces}
        busy={busy}
        error={error}
        onSavePersona={(persona) => updateAgent.mutate({ persona })}
        onSavePolicies={(next) => replacePolicies.mutate({ policies: next })}
        onSaveSupervision={(change) => updateSupervision.mutate(change)}
        onSupervisionAction={(action) => supervisionAction.mutate({ action })}
        onSaveRequesters={(next) => replaceRequesters.mutate({ requesters: next })}
        onCreateApprover={(approver) => createApprover.mutate(approver)}
        onUpdateApprover={(approverId, change) => updateApprover.mutate({ id: approverId, change })}
        onDeleteApprover={(approverId) => deleteApprover.mutate(approverId)}
        onDeleteAgent={() =>
          deleteAgent.mutate(page.agent.id, {
            onSuccess: () => navigation.goBack(),
          })
        }
        onClose={() => setSheet("none")}
      />
    </View>
  );
}

const styles = StyleSheet.create({
  screen: { flex: 1 },
  grabber: { alignSelf: "center", width: 38, height: 4.5, borderRadius: 3, marginTop: 10 },
  closeBtn: {
    position: "absolute",
    top: 16,
    right: 16,
    zIndex: 10,
    width: 34,
    height: 34,
    borderRadius: 17,
    alignItems: "center",
    justifyContent: "center",
  },
  scrollContent: { paddingTop: 38 },
  root: { gap: 22 },
  hero: { alignItems: "center", gap: 10, paddingHorizontal: 12 },
  heroTile: {
    width: 88,
    height: 88,
    borderRadius: 24,
    borderWidth: StyleSheet.hairlineWidth,
    alignItems: "center",
    justifyContent: "center",
  },
  name: { fontSize: 28, lineHeight: 33, fontWeight: "700", letterSpacing: -0.6, marginTop: 4 },
  metaRow: { flexDirection: "row", alignItems: "center", gap: 8 },
  spacePill: {
    flexDirection: "row",
    alignItems: "center",
    gap: 5,
    borderRadius: 999,
    borderWidth: 1,
    paddingHorizontal: 12,
    paddingVertical: 4.5,
  },
  spaceText: { fontSize: 13, lineHeight: 16, fontWeight: "600" },
  mainCaption: { fontSize: 12.5, lineHeight: 16, fontWeight: "500" },
  summary: { fontSize: 15, lineHeight: 21, textAlign: "center", maxWidth: 300, marginTop: 2 },
  statusPill: {
    flexDirection: "row",
    alignItems: "center",
    gap: 8,
    marginTop: 6,
    paddingLeft: 14,
    paddingRight: 10,
    paddingVertical: 6,
    borderRadius: 999,
    borderWidth: 1,
    minHeight: 44,
  },
  dot: { width: 7, height: 7, borderRadius: 3.5 },
  statusLabel: { fontSize: 14.5, lineHeight: 19, fontWeight: "600" },
  actionsWrap: { gap: 10 },
  actionsRow: { flexDirection: "row", alignItems: "center", gap: 10 },
  messageBtn: {
    flex: 0.9,
    height: 48,
    borderRadius: 999,
    flexDirection: "row",
    alignItems: "center",
    justifyContent: "center",
    gap: 8,
    paddingHorizontal: 14,
  },
  messageText: { fontSize: 15, lineHeight: 19, fontWeight: "600" },
  adjustBtn: {
    flex: 1.4,
    height: 48,
    borderRadius: 999,
    borderWidth: 1,
    flexDirection: "row",
    alignItems: "center",
    justifyContent: "center",
    gap: 8,
    paddingHorizontal: 14,
  },
  adjustText: { fontSize: 15, lineHeight: 19, fontWeight: "600", flexShrink: 1 },
  whisper: { fontSize: 13, lineHeight: 18, textAlign: "center" },
  sunDot: { width: 8, height: 8, borderRadius: 4 },
  advancedRow: {
    flexDirection: "row",
    alignItems: "center",
    justifyContent: "space-between",
    minHeight: 50,
    paddingHorizontal: 16,
    borderRadius: 18,
    borderWidth: 1,
  },
  advancedLeft: { flexDirection: "row", alignItems: "center", gap: 11 },
  advancedLabel: { fontSize: 14.5, lineHeight: 19, fontWeight: "500" },
});
