import { Pressable, StyleSheet, View } from "react-native";
import type { AgentRow } from "@/api";
import { buildOrgTree, type OrgTreeNode } from "@/features/team/model";
import { openChat } from "@/navigation/openChat";
import type { RootScreenProps } from "@/navigation/types";
import { useOpenSecondState } from "@/state/queries";
import { useTheme } from "@/theme";
import { Button, Chip, EmptyState, Icon, Screen, TeammateAvatar, Text, castRoleFor, usePullRefresh } from "@/ui";
import { friendlyBudgetLine, friendlyStatus, friendlyWorksWithLine } from "./friendly";

export interface TeamListContentProps {
  agents: readonly AgentRow[];
  onOpenChat: (room: number) => void;
  onOpenDetail: (agent: AgentRow) => void;
  onAddTeammate: () => void;
}

function TeammateCard({
  node,
  allAgents,
  onOpenChat,
  onOpenDetail,
}: {
  node: OrgTreeNode;
  allAgents: readonly AgentRow[];
  onOpenChat: (room: number) => void;
  onOpenDetail: (agent: AgentRow) => void;
}) {
  const { agent, depth, children } = node;
  const { colors, spacing, radius, warm } = useTheme();
  const isMain = agent.id === "main";
  const status = friendlyStatus(agent);
  const worksWith = friendlyWorksWithLine(agent, allAgents);
  const budget = friendlyBudgetLine(agent);
  const borderColor =
    agent.budget?.brake === "hard_brake" ? colors.danger : agent.budget?.brake === "soft_warn" ? colors.warning : warm.glassEdge;

  return (
    <View style={{ gap: spacing.sm }}>
      <View
        testID={`team-card-${agent.id}`}
        style={[
          styles.card,
          {
            marginLeft: depth > 0 ? Math.min(depth, 3) * 16 : 0,
            padding: spacing.md,
            borderRadius: radius.lg,
            backgroundColor: colors.surface,
            borderColor,
            gap: spacing.sm,
          },
        ]}
      >
        <View style={[styles.topRow, { gap: spacing.sm }]}>
          <Pressable
            testID={`team-card-open-${agent.id}`}
            onPress={() => onOpenDetail(agent)}
            accessibilityRole="button"
            accessibilityLabel={`${agent.name}, ${status.label}. ${worksWith}. Open teammate settings.`}
            style={({ pressed }) => [
              styles.openArea,
              {
                gap: spacing.sm + 2,
                borderRadius: radius.md,
                backgroundColor: pressed ? colors.surfaceL3 : "transparent",
              },
            ]}
          >
            <TeammateAvatar
              role={castRoleFor({ id: agent.id, name: agent.name, lead: isMain })}
              name={agent.name}
              lead={isMain}
              size={42}
            />
            <View style={styles.copy}>
              <View style={[styles.nameRow, { gap: spacing.xs + 2 }]}>
                <Text weight="600" numberOfLines={1} style={styles.name}>
                  {agent.name}
                </Text>
                <Chip label={status.label} tone={status.tone} />
              </View>
              <Text variant="footnote" tone="secondary" numberOfLines={1}>
                {worksWith}
              </Text>
            </View>
            <Icon name="chevron-forward" size={16} color={colors.textTertiary} />
          </Pressable>

          <Button label="Chat" variant="secondary" accessibilityLabel={`Chat with ${agent.name}`} onPress={() => onOpenChat(agent.room)} />
        </View>

        {status.note ? (
          <Text variant="footnote" tone={status.tone === "danger" ? "danger" : "warning"}>
            {status.note}
          </Text>
        ) : null}

        {budget ? (
          <View testID={`mobile-org-budget-${agent.id}`} style={styles.budgetWrap}>
            <View style={styles.budgetHeader}>
              <Text variant="footnote" tone="secondary">
                Monthly limit
              </Text>
              <Text variant="footnote" tone={budget.tone === "brake" ? "danger" : budget.tone === "warn" ? "warning" : "secondary"}>
                {budget.label}
              </Text>
            </View>
            <View style={[styles.budgetTrack, { backgroundColor: colors.surfaceL3 }]}>
              <View
                style={[
                  styles.budgetFill,
                  {
                    width: `${budget.pct}%`,
                    backgroundColor: budget.tone === "brake" ? colors.danger : budget.tone === "warn" ? colors.warning : colors.done,
                  },
                ]}
              />
            </View>
          </View>
        ) : null}
      </View>

      {children.map((child) => (
        <TeammateCard key={child.agent.id} node={child} allAgents={allAgents} onOpenChat={onOpenChat} onOpenDetail={onOpenDetail} />
      ))}
    </View>
  );
}

/** Pure calm Team list view: each card opens one unified teammate screen and has a single Chat button. */
export function TeamListContent({ agents, onOpenChat, onOpenDetail, onAddTeammate }: TeamListContentProps) {
  const { spacing } = useTheme();
  const tree = buildOrgTree(agents);

  return (
    <View style={{ gap: spacing.md }}>
      <View style={[styles.header, { gap: spacing.sm }]}>
        <View style={styles.headerText}>
          <View style={[styles.titleRow, { gap: spacing.xs + 2 }]}>
            <Text variant="headline" accessibilityRole="header">
              Your team
            </Text>
            <Chip label={String(agents.length)} accessibilityLabel={`${agents.length} teammates`} />
          </View>
          <Text variant="footnote" tone="secondary">
            Teammates who work for you. Direct teammates appear on Home.
          </Text>
        </View>
      </View>

      {tree.length === 0 ? (
        <EmptyState
          icon="people-outline"
          title="No teammates yet"
          message="Add a teammate to start delegating work and setting calm limits."
          action={<Button label="Add teammate" icon="add-outline" onPress={onAddTeammate} />}
        />
      ) : (
        <View style={{ gap: spacing.sm }}>
          {tree.map((node) => (
            <TeammateCard key={node.agent.id} node={node} allAgents={agents} onOpenChat={onOpenChat} onOpenDetail={onOpenDetail} />
          ))}
          <View testID="team-add-teammate" style={{ paddingTop: spacing.xs }}>
            <Button label="Add teammate" icon="add-outline" variant="secondary" block onPress={onAddTeammate} />
          </View>
        </View>
      )}
    </View>
  );
}

/** Calm "Your team" screen listing teammates, direct/nested relationships, monthly limits, and unified navigation. */
export function TeamDrawerScreen({ navigation }: RootScreenProps<"TeamDrawer">) {
  const state = useOpenSecondState();
  const agents = state.data?.agents ?? [];

  const pull = usePullRefresh(async () => {
    await state.refetch();
  });

  return (
    <Screen scroll {...pull}>
      <TeamListContent
        agents={agents}
        onOpenChat={(room) => openChat(navigation, { room })}
        onOpenDetail={(agent) => navigation.navigate("AgentDetail", { id: agent.id, name: agent.name })}
        onAddTeammate={() => navigation.navigate("ImportTeammate")}
      />
    </Screen>
  );
}

const styles = StyleSheet.create({
  header: { flexDirection: "row", alignItems: "flex-start", justifyContent: "space-between", paddingHorizontal: 4 },
  headerText: { flex: 1, gap: 4 },
  titleRow: { flexDirection: "row", alignItems: "center" },
  card: { borderWidth: 1 },
  topRow: { flexDirection: "row", alignItems: "center" },
  openArea: { flex: 1, minWidth: 0, flexDirection: "row", alignItems: "center", paddingVertical: 4, paddingRight: 4 },
  copy: { flex: 1, minWidth: 0, gap: 3 },
  nameRow: { flexDirection: "row", alignItems: "center", flexWrap: "wrap" },
  name: { flexShrink: 1 },
  budgetWrap: { gap: 4, paddingTop: 2 },
  budgetHeader: { flexDirection: "row", justifyContent: "space-between" },
  budgetTrack: { height: 6, borderRadius: 3, overflow: "hidden" },
  budgetFill: { height: "100%", borderRadius: 3 },
});
