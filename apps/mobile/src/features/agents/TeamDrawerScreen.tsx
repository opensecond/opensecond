import { useState } from "react";
import { View } from "react-native";
import type { AgentEscalationPolicy, AgentRow, AgentVisibilityMode } from "@/api";
import { budgetGauge, buildOrgTree, type OrgTreeNode } from "@/features/team/model";
import { inBackground } from "@/log";
import { openChat } from "@/navigation/openChat";
import type { RootScreenProps } from "@/navigation/types";
import { useAgentSupervisionAction, useOpenSecondState, useUpdateAgentSupervision } from "@/state/queries";
import { useTheme } from "@/theme";
import {
  ActionSheet,
  Button,
  Chip,
  EmptyState,
  PickChip,
  Screen,
  Section,
  TeammateAvatar,
  Text,
  TextField,
  castRoleFor,
  usePullRefresh,
} from "@/ui";

const VISIBILITY_OPTIONS: readonly { mode: AgentVisibilityMode; label: string }[] = [
  { mode: "auto", label: "Auto" },
  { mode: "home_direct", label: "Home" },
  { mode: "team_drawer", label: "Drawer" },
];

const ESCALATION_OPTIONS: readonly { policy: AgentEscalationPolicy; label: string }[] = [
  { policy: "one_hop", label: "1-hop" },
  { policy: "direct_owner", label: "Owner" },
  { policy: "manager_only", label: "Manager" },
];

function roleLabel(agent: AgentRow): string {
  if (agent.roleTier === "chief" || agent.id === "main") return "Chief";
  if (agent.roleTier === "lead" || !agent.reportsTo) return "Lead";
  return "Specialist";
}

function statusChip(agent: AgentRow): { label: string; tone?: "danger" | "warning" | "success" } {
  if (!agent.enabled) return { label: "Paused" };
  if (agent.budget?.brake === "hard_brake") return { label: "Budget brake", tone: "danger" };
  if (agent.escalationNote || agent.surface === "needs_you" || agent.pendingApprovals > 0) {
    return { label: "Needs you", tone: "warning" };
  }
  if ((agent.workSummary?.active ?? 0) > 0) return { label: "Active", tone: "success" };
  if (agent.budget?.brake === "soft_warn") return { label: "Budget ≥80%", tone: "warning" };
  return { label: "Quiet" };
}

function OrgTreeCard({
  node,
  expandedId,
  onToggleExpand,
  onOpenChat,
  onOpenDetail,
  onPickManager,
}: {
  node: OrgTreeNode;
  expandedId: string | null;
  onToggleExpand: (id: string) => void;
  onOpenChat: (room: number) => void;
  onOpenDetail: (agent: AgentRow) => void;
  onPickManager: (node: OrgTreeNode) => void;
}) {
  const { agent, depth, children } = node;
  const { colors, spacing, radius } = useTheme();
  const update = useUpdateAgentSupervision(agent.id);
  const act = useAgentSupervisionAction(agent.id);
  const [budgetDraft, setBudgetDraft] = useState(agent.budgetLimitCents != null ? (agent.budgetLimitCents / 100).toFixed(2) : "");
  const isMain = agent.id === "main";
  const expanded = expandedId === agent.id;
  const busy = update.isPending || act.isPending;
  const error = update.error ?? act.error;
  const gauge = budgetGauge(agent);
  const chip = statusChip(agent);
  const vis: AgentVisibilityMode = agent.visibilityMode ?? "auto";
  const policy: AgentEscalationPolicy = agent.escalationPolicy ?? "one_hop";

  const saveBudget = () => {
    const clean = budgetDraft.trim();
    if (!clean) {
      update.mutate({ budgetLimitCents: null });
      return;
    }
    const parsed = Number(clean);
    if (!Number.isFinite(parsed) || parsed < 0) return;
    update.mutate({ budgetLimitCents: Math.round(parsed * 100) });
  };

  return (
    <View style={{ gap: spacing.sm }}>
      <View
        testID={`mobile-org-node-${agent.id}`}
        style={{
          marginLeft: depth > 0 ? Math.min(depth, 3) * 14 : 0,
          padding: spacing.md,
          borderRadius: radius.md,
          backgroundColor: colors.surface,
          borderWidth: 1,
          borderColor:
            agent.budget?.brake === "hard_brake"
              ? colors.danger
              : agent.budget?.brake === "soft_warn"
                ? colors.warning
                : colors.borderDefault,
          gap: spacing.sm,
        }}
      >
        <View style={{ flexDirection: "row", alignItems: "center", gap: spacing.sm }}>
          <TeammateAvatar role={castRoleFor({ id: agent.id, name: agent.name, lead: isMain })} name={agent.name} lead={isMain} size={36} />
          <View style={{ flex: 1, minWidth: 0 }}>
            <View style={{ flexDirection: "row", alignItems: "center", flexWrap: "wrap", gap: spacing.xs }}>
              <Text weight="600" numberOfLines={1}>
                {agent.name}
              </Text>
              <Chip label={roleLabel(agent)} />
              <Chip label={chip.label} />
            </View>
            <Text variant="footnote" tone="secondary" numberOfLines={1}>
              {agent.reportsTo ? `Reports to ${agent.reportsTo}` : "Reports to Owner (Home)"}
              {agent.surface === "team_drawer" ? " · In drawer" : ""}
            </Text>
          </View>
        </View>

        {agent.escalationNote ? (
          <Text variant="footnote" tone="warning">
            {agent.escalationNote}
          </Text>
        ) : null}

        {gauge ? (
          <View testID={`mobile-org-budget-${agent.id}`} style={{ gap: 4 }}>
            <View style={{ flexDirection: "row", justifyContent: "space-between" }}>
              <Text variant="footnote" tone="secondary">
                Budget
              </Text>
              <Text variant="footnote" tone={gauge.tone === "brake" ? "danger" : gauge.tone === "warn" ? "warning" : "secondary"}>
                {gauge.label}
              </Text>
            </View>
            <View style={{ height: 6, borderRadius: 3, backgroundColor: colors.surfaceL3, overflow: "hidden" }}>
              <View
                style={{
                  height: "100%",
                  width: `${gauge.pct}%`,
                  backgroundColor: gauge.tone === "brake" ? colors.danger : gauge.tone === "warn" ? colors.warning : colors.done,
                }}
              />
            </View>
          </View>
        ) : null}

        <View style={{ flexDirection: "row", flexWrap: "wrap", gap: spacing.xs }}>
          <Button label="Chat" variant="secondary" onPress={() => onOpenChat(agent.room)} />
          <Button label={expanded ? "Close" : "Manage"} variant="secondary" onPress={() => onToggleExpand(agent.id)} />
          <Button label="Details" variant="plain" onPress={() => onOpenDetail(agent)} />
        </View>

        {expanded ? (
          <View style={{ gap: spacing.sm, paddingTop: spacing.sm, borderTopWidth: 1, borderTopColor: colors.borderDefault }}>
            {!isMain ? (
              <Button
                label={agent.reportsTo ? `Manager: ${agent.reportsTo} (change)` : "Manager: Owner (change)"}
                variant="secondary"
                disabled={busy}
                onPress={() => onPickManager(node)}
              />
            ) : null}

            <View style={{ gap: 4 }}>
              <Text variant="footnote" tone="secondary">
                Budget cap (USD)
              </Text>
              <View style={{ flexDirection: "row", gap: spacing.xs, alignItems: "center" }}>
                <View style={{ flex: 1 }}>
                  <TextField
                    value={budgetDraft}
                    onChangeText={setBudgetDraft}
                    placeholder="Uncapped"
                    keyboardType="decimal-pad"
                    accessibilityLabel={`Budget cap for ${agent.name}`}
                  />
                </View>
                <Button label="Save" loading={update.isPending} onPress={saveBudget} />
              </View>
            </View>

            <View style={{ flexDirection: "row", flexWrap: "wrap", gap: spacing.xs }}>
              {VISIBILITY_OPTIONS.map((opt) => {
                const blocked = busy || (isMain && opt.mode === "team_drawer");
                return (
                  <PickChip
                    key={opt.mode}
                    label={opt.label}
                    selected={vis === opt.mode}
                    check
                    dim={blocked}
                    accessibilityLabel={`Show ${agent.name} as ${opt.label}`}
                    onPress={() => {
                      if (!blocked) update.mutate({ visibilityMode: opt.mode });
                    }}
                  />
                );
              })}
            </View>

            <View style={{ flexDirection: "row", flexWrap: "wrap", gap: spacing.xs }}>
              {ESCALATION_OPTIONS.map((opt) => (
                <PickChip
                  key={opt.policy}
                  label={opt.label}
                  selected={policy === opt.policy}
                  check
                  dim={busy}
                  accessibilityLabel={`Escalation ${opt.label} for ${agent.name}`}
                  onPress={() => {
                    if (!busy) update.mutate({ escalationPolicy: opt.policy });
                  }}
                />
              ))}
            </View>

            <View style={{ flexDirection: "row", flexWrap: "wrap", gap: spacing.xs }}>
              {!isMain ? (
                <Button
                  label={agent.enabled ? "Pause" : "Resume"}
                  variant="secondary"
                  loading={act.isPending}
                  onPress={() => act.mutate({ action: agent.enabled ? "pause" : "resume" })}
                />
              ) : null}
              {agent.reportsTo ? (
                <Button label="Take over" variant="secondary" loading={act.isPending} onPress={() => act.mutate({ action: "takeover" })} />
              ) : null}
              {agent.escalationNote ? (
                <Button label="Resolve" variant="secondary" loading={act.isPending} onPress={() => act.mutate({ action: "resolve" })} />
              ) : null}
            </View>

            {error ? (
              <Text variant="footnote" tone="danger">
                {error.message}
              </Text>
            ) : null}
          </View>
        ) : null}
      </View>

      {children.map((child) => (
        <OrgTreeCard
          key={child.agent.id}
          node={child}
          expandedId={expandedId}
          onToggleExpand={onToggleExpand}
          onOpenChat={onOpenChat}
          onOpenDetail={onOpenDetail}
          onPickManager={onPickManager}
        />
      ))}
    </View>
  );
}

/** Calm Team Drawer screen displaying the persisted org tree, rolled-up budgets, and quick supervision controls. */
export function TeamDrawerScreen({ navigation }: RootScreenProps<"TeamDrawer">) {
  const { spacing } = useTheme();
  const state = useOpenSecondState();
  const agents = state.data?.agents ?? [];
  const tree = buildOrgTree(agents);
  const [expandedId, setExpandedId] = useState<string | null>(null);
  const [pickingFor, setPickingFor] = useState<OrgTreeNode | null>(null);
  const reparent = useUpdateAgentSupervision(pickingFor?.agent.id ?? "main");

  const pull = usePullRefresh(async () => {
    await state.refetch();
  });

  return (
    <Screen scroll {...pull}>
      <View style={{ gap: spacing.lg }}>
        <Section
          title="Team hierarchy"
          count={agents.length}
          subtitle="Direct reports appear on Home. Nested agents stay calmly here unless escalated or over budget."
        >
          {tree.length === 0 ? (
            <EmptyState
              icon="people-outline"
              title="No teammates yet"
              message="Add teammates in Settings to organize reporting lines and budgets."
            />
          ) : (
            <View style={{ padding: spacing.sm, gap: spacing.sm }}>
              {tree.map((node) => (
                <OrgTreeCard
                  key={node.agent.id}
                  node={node}
                  expandedId={expandedId}
                  onToggleExpand={(id) => setExpandedId((cur) => (cur === id ? null : id))}
                  onOpenChat={(room) => openChat(navigation, { room })}
                  onOpenDetail={(agent) => navigation.navigate("AgentDetail", { id: agent.id, name: agent.name })}
                  onPickManager={(nodeToEdit) => setPickingFor(nodeToEdit)}
                />
              ))}
            </View>
          )}
        </Section>
      </View>

      <ActionSheet
        visible={pickingFor !== null}
        title={pickingFor ? `Reports to (${pickingFor.agent.name})` : "Reports to"}
        onClose={() => setPickingFor(null)}
        actions={
          pickingFor
            ? [
                {
                  label: "Owner (Home)",
                  icon: pickingFor.agent.reportsTo == null ? "checkmark-circle" : undefined,
                  onPress: () => {
                    inBackground(reparent.mutateAsync({ reportsTo: null }), "TeamDrawerScreen: reparent owner");
                    setPickingFor(null);
                  },
                },
                ...pickingFor.managerCandidates.map((cand) => ({
                  label: cand.name,
                  icon: pickingFor.agent.reportsTo === cand.id ? ("checkmark-circle" as const) : undefined,
                  onPress: () => {
                    inBackground(reparent.mutateAsync({ reportsTo: cand.id }), "TeamDrawerScreen: reparent agent");
                    setPickingFor(null);
                  },
                })),
              ]
            : []
        }
      />
    </Screen>
  );
}
