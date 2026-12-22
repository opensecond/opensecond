import { useMemo, useState } from "react";
import { Pressable, StyleSheet, View } from "react-native";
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
import { Button, ErrorState, Loading, Screen, TeammateAvatar, Text, castRoleFor, usePullRefresh } from "@/ui";
import { SettingsCard, SettingsRow, SettingsSwitch } from "@/ui/SettingsCard";
import {
  adjustTeammatePrompt,
  approvalsSummary,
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
 * Pure calm, minimal Teammate profile view: Hero Header (avatar, name, Space pill, 1-line summary,
 * Active/Paused switch), two human actions (`Message` + `Ask [Chief] to adjust`), compact 2-row
 * summary card (`Approvals` + `Monthly limit`), and one quiet `Manual & advanced settings` row.
 */
export function TeammateProfileContent({
  agent,
  spaceName,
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
  const { colors, warm } = useTheme();
  const isMain = agent.id === "main";
  const summary = humanRoleSummary(agent, spaceName);
  const avatarRole = castRoleFor({ id: agent.id, name: agent.name, lead: isMain });
  const approvalsLine = approvalsSummary(agent, policies);
  const limitLine = monthlyLimitSummary(agent);

  return (
    <View testID="teammate-profile-clean" style={styles.root}>
      {/* Hero Header */}
      <View style={styles.hero}>
        <TeammateAvatar
          role={avatarRole}
          name={agent.name}
          lead={isMain}
          state={!agent.enabled ? "sleep" : agent.pendingApprovals > 0 ? "waiting" : "idle"}
          size={76}
        />

        <Text style={[styles.name, { color: colors.text }]} accessibilityRole="header">
          {agent.name}
        </Text>

        <View style={styles.metaRow}>
          <View testID="teammate-space-pill" style={[styles.spacePill, { backgroundColor: colors.surfaceL2, borderColor: warm.glassEdge }]}>
            <Text style={[styles.spaceText, { color: colors.textSecondary }]}>{spaceName}</Text>
          </View>
          {isMain ? <Text style={[styles.mainCaption, { color: colors.textTertiary }]}>Main assistant</Text> : null}
        </View>

        <Text numberOfLines={2} style={[styles.summary, { color: colors.textSecondary }]}>
          {summary}
        </Text>

        <View testID="teammate-active-toggle" style={[styles.statusPill, { backgroundColor: colors.surface, borderColor: warm.glassEdge }]}>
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

      {/* Primary Human Actions */}
      <View style={styles.actions}>
        <View testID="teammate-message-btn">
          <Button label="Message" icon="chatbubble-outline" block onPress={onMessage} />
        </View>
        <View testID="teammate-adjust-btn">
          <Button
            label={`Ask ${chief.name} to adjust`}
            icon="sparkles-outline"
            variant="secondary"
            block
            onPress={() => onAskChiefAdjust(adjustTeammatePrompt(agent))}
          />
        </View>
      </View>

      {/* Compact 2-Row Human Summary Card (zero toggles on main surface) */}
      <SettingsCard testID="teammate-summary-card" inset={16}>
        <SettingsRow
          testID="teammate-row-approvals"
          title="Approvals"
          subtitle={approvalsLine}
          meta={agent.pendingApprovals > 0 ? <View style={[styles.sunDot, { backgroundColor: warm.sun }]} /> : undefined}
          onPress={onOpenApprovals}
        />
        <SettingsRow testID="teammate-row-limit" title="Monthly limit" subtitle={limitLine} onPress={onOpenLimit} />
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
            backgroundColor: pressed ? colors.surfaceL3 : colors.surface,
            borderColor: colors.borderDefault,
          },
        ]}
      >
        <Text style={[styles.advancedLabel, { color: colors.textSecondary }]}>Manual &amp; advanced settings</Text>
        <Text style={[styles.chevron, { color: colors.textTertiary }]}>›</Text>
      </Pressable>
    </View>
  );
}

/** Connected Teammate profile screen keeping the main surface calm and offloading power controls to secondary sheets. */
export function AgentDetailScreen({ route, navigation }: RootScreenProps<"AgentDetail">) {
  const { id } = route.params;
  const { spacing } = useTheme();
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
    <Screen scroll {...pull}>
      <View style={{ paddingBottom: spacing.xl }}>
        <TeammateProfileContent
          agent={page.agent}
          spaceName={spaceName}
          chief={chief}
          policies={page.policies}
          busy={busy}
          onToggleEnabled={(enabled) => updateAgent.mutate({ enabled })}
          onMessage={() => openChat(navigation, { room: page.agent.room })}
          onAskChiefAdjust={(prompt) => openChat(navigation, { room: chief.room, draft: prompt })}
          onOpenApprovals={() => setSheet("approvals")}
          onOpenLimit={() => setSheet("limit")}
          onOpenAdvanced={() => setSheet("advanced")}
        />
      </View>

      <ApprovalsSheet
        visible={sheet === "approvals"}
        agent={page.agent}
        policies={page.policies}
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
        policies={page.policies}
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
    </Screen>
  );
}

const styles = StyleSheet.create({
  root: { gap: 22, paddingTop: 10 },
  hero: { alignItems: "center", gap: 10, paddingHorizontal: 12 },
  name: { fontSize: 26, lineHeight: 31, fontWeight: "700", letterSpacing: -0.55, marginTop: 4 },
  metaRow: { flexDirection: "row", alignItems: "center", gap: 8 },
  spacePill: { borderRadius: 999, borderWidth: 1, paddingHorizontal: 11, paddingVertical: 3.5 },
  spaceText: { fontSize: 12.5, lineHeight: 16, fontWeight: "600" },
  mainCaption: { fontSize: 12.5, lineHeight: 16, fontWeight: "500" },
  summary: { fontSize: 15, lineHeight: 21, textAlign: "center", maxWidth: 310 },
  statusPill: {
    flexDirection: "row",
    alignItems: "center",
    gap: 8,
    marginTop: 4,
    paddingLeft: 14,
    paddingRight: 10,
    paddingVertical: 6,
    borderRadius: 999,
    borderWidth: 1,
    minHeight: 42,
  },
  dot: { width: 7, height: 7, borderRadius: 3.5 },
  statusLabel: { fontSize: 14, lineHeight: 18, fontWeight: "600" },
  actions: { gap: 10 },
  sunDot: { width: 8, height: 8, borderRadius: 4 },
  advancedRow: {
    flexDirection: "row",
    alignItems: "center",
    justifyContent: "space-between",
    minHeight: 48,
    paddingHorizontal: 16,
    borderRadius: 16,
    borderWidth: 1,
  },
  advancedLabel: { fontSize: 14.5, lineHeight: 19, fontWeight: "500" },
  chevron: { fontSize: 22, lineHeight: 22, fontWeight: "400", marginTop: -1 },
});
