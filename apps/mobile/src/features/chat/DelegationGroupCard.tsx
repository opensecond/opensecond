import { Pressable, StyleSheet, View } from "react-native";
import { isDelegationTerminal, type AgentRow, type DelegationGroupBlock, type DelegationState } from "@/api";
import { avatarTileBg } from "@/features/agents/spaceTeammates";
import { useTheme } from "@/theme";
import { Icon, TeammateAvatar, Text, castRoleFor } from "@/ui";

const STATE_LABEL: Record<DelegationState, string> = {
  queued: "Queued",
  running: "Running",
  waiting_approval: "Needs approval",
  waiting_children: "Waiting",
  blocked: "Blocked",
  completed: "Done",
  failed: "Failed",
  canceled: "Canceled",
};

const fmtUsd = (cents: number): string => `$${(cents / 100).toFixed(2)}`;

export interface DelegationGroupCardProps {
  block: DelegationGroupBlock;
  agents?: readonly AgentRow[];
  onOpenThread?: (threadId: number) => void;
  onCancelGroup?: (parentThreadId: number) => void | Promise<void>;
  canceling?: boolean;
}

/** Calm inline rollup card for parallel delegated child Threads, styled with W11 Morning/Evening tokens. */
export function DelegationGroupCard({ block, agents, onOpenThread, onCancelGroup, canceling = false }: DelegationGroupCardProps) {
  const { colors, scheme, warm, radius, spacing } = useTheme();
  const children = block.children;
  const total = Math.max(block.total, children.length, 1);
  const completed = children.filter((c) => c.state === "completed").length;
  const running = children.filter((c) => c.state === "running").length;
  const failed = children.filter((c) => c.state === "failed").length;
  const canceled = children.filter((c) => c.state === "canceled").length;
  const hasActive = children.some((c) => !isDelegationTerminal(c.state));

  const cappedChildren = children.filter((c) => c.budgetAllocatedCents != null && c.budgetAllocatedCents > 0);
  const totalCap = cappedChildren.reduce((sum, c) => sum + (c.budgetAllocatedCents ?? 0), 0);
  const totalSpent = cappedChildren.reduce((sum, c) => sum + (c.budgetSpentCents ?? 0), 0);

  const summaryParts: string[] = [];
  if (running > 0) summaryParts.push(`${running} running`);
  summaryParts.push(`${completed}/${block.total || children.length} done`);
  if (failed > 0) summaryParts.push(`${failed} failed`);
  if (canceled > 0) summaryParts.push(`${canceled} canceled`);

  const stateColor = (state: DelegationState): string => {
    if (state === "running") return colors.working;
    if (state === "completed") return colors.done;
    if (state === "waiting_approval" || state === "blocked") return colors.statusWarning;
    if (state === "failed") return colors.danger;
    return colors.textTertiary;
  };

  const cardBg = scheme === "dark" ? colors.surfaceL1 : colors.surface;
  const badgeBg = scheme === "dark" ? colors.surfaceL3 : colors.controlFill;
  const progressPct = Math.min(100, Math.round(((completed + failed + canceled) / total) * 100));

  return (
    <View
      testID="delegation-group-card"
      style={[
        styles.card,
        {
          backgroundColor: cardBg,
          borderColor: warm.glassEdge,
          borderRadius: radius.lg,
        },
      ]}
    >
      <View style={[styles.header, { borderBottomColor: warm.glassEdge, paddingHorizontal: spacing.md, paddingVertical: spacing.sm + 2 }]}>
        <View style={styles.headerMeta}>
          <Text variant="caption" weight="600" numberOfLines={1} style={{ color: colors.text }}>
            {block.summaryTitle || "Delegated work"}
          </Text>
          <Text testID="delegation-group-summary" variant="caption" tone="secondary" style={styles.tabular}>
            {`${summaryParts.join(" · ")}${totalCap > 0 ? ` · ${fmtUsd(totalSpent)} / ${fmtUsd(totalCap)}` : ""}`}
          </Text>
        </View>
        <View style={styles.headerRight}>
          <View style={[styles.barTrack, { backgroundColor: badgeBg }]}>
            <View style={[styles.barFill, { backgroundColor: colors.text, width: `${progressPct}%` }]} />
          </View>
          {hasActive && onCancelGroup ? (
            <Pressable
              testID="delegation-group-cancel"
              disabled={canceling}
              onPress={() => {
                Promise.resolve(onCancelGroup(block.parentThreadId)).catch(() => undefined);
              }}
              accessibilityRole="button"
              accessibilityLabel="Cancel delegated work"
              hitSlop={8}
              style={({ pressed }) => ({ opacity: canceling || pressed ? 0.5 : 1 })}
            >
              <Text variant="caption" weight="600" style={{ color: colors.textSecondary }}>
                {canceling ? "Canceling…" : "Cancel"}
              </Text>
            </Pressable>
          ) : null}
        </View>
      </View>

      {children.map((child, idx) => {
        const agent = child.assigneeAgentId ? agents?.find((a) => a.id === child.assigneeAgentId) : undefined;
        const agentName = agent?.name ?? child.assigneeAgentId ?? "Unassigned";
        const role = castRoleFor({ id: child.assigneeAgentId ?? "main", name: agentName, lead: child.assigneeAgentId === "main" });
        const hasCap = child.budgetAllocatedCents != null && child.budgetAllocatedCents > 0;
        const dotColor = stateColor(child.state);
        return (
          <Pressable
            key={child.threadId}
            testID={`delegation-child-${child.threadId}`}
            onPress={onOpenThread ? () => onOpenThread(child.threadId) : undefined}
            accessibilityRole={onOpenThread ? "button" : undefined}
            accessibilityLabel={`${child.title}, ${agentName}, ${STATE_LABEL[child.state]}`}
            style={({ pressed }) => [
              styles.row,
              {
                paddingHorizontal: spacing.md,
                paddingVertical: spacing.sm + 2,
                backgroundColor: pressed && onOpenThread ? colors.surfaceL3 : "transparent",
                borderTopColor: warm.glassEdge,
                borderTopWidth: idx > 0 ? StyleSheet.hairlineWidth : 0,
              },
            ]}
          >
            <View style={[styles.avatarTile, { backgroundColor: avatarTileBg(role, scheme) }]}>
              <TeammateAvatar role={role} name={agentName} size={24} />
            </View>
            <View style={styles.rowBody}>
              <Text variant="caption" weight="600" numberOfLines={1} style={{ color: colors.text }}>
                {child.title}
              </Text>
              <Text variant="caption" tone="tertiary" numberOfLines={1} style={styles.tabular}>
                {hasCap ? `${agentName} · ${fmtUsd(child.budgetSpentCents ?? 0)} / ${fmtUsd(child.budgetAllocatedCents!)}` : agentName}
              </Text>
            </View>
            <View testID={`delegation-child-state-${child.threadId}`} style={[styles.statePill, { backgroundColor: badgeBg }]}>
              <View style={[styles.dot, { backgroundColor: dotColor }]} />
              <Text variant="caption" weight="600" style={{ color: colors.textSecondary }}>
                {STATE_LABEL[child.state]}
              </Text>
            </View>
            {onOpenThread ? <Icon name="chevron-forward" size={14} color={colors.textTertiary} /> : null}
          </Pressable>
        );
      })}
    </View>
  );
}

const styles = StyleSheet.create({
  card: {
    borderWidth: StyleSheet.hairlineWidth,
    overflow: "hidden",
  },
  header: {
    flexDirection: "row",
    alignItems: "center",
    justifyContent: "space-between",
    gap: 10,
    borderBottomWidth: StyleSheet.hairlineWidth,
  },
  headerMeta: { flex: 1, minWidth: 0, gap: 2 },
  headerRight: { flexDirection: "row", alignItems: "center", gap: 10 },
  barTrack: { width: 44, height: 4, borderRadius: 2, overflow: "hidden" },
  barFill: { height: "100%", borderRadius: 2 },
  row: {
    flexDirection: "row",
    alignItems: "center",
    gap: 10,
  },
  avatarTile: {
    width: 30,
    height: 30,
    borderRadius: 9,
    alignItems: "center",
    justifyContent: "center",
  },
  rowBody: { flex: 1, minWidth: 0, gap: 1 },
  statePill: {
    flexDirection: "row",
    alignItems: "center",
    gap: 5,
    borderRadius: 999,
    paddingHorizontal: 8,
    paddingVertical: 3,
  },
  dot: { width: 6, height: 6, borderRadius: 3 },
  tabular: { fontVariant: ["tabular-nums"] },
});
