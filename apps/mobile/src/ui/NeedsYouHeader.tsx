import { useEffect, useState, type ReactNode } from "react";
import { StyleSheet, View } from "react-native";
import { useTheme } from "@/theme";
import { AgentMentionChip, type MentionChipRole } from "./AgentMentionChip";
import { Text } from "./Text";

/** Formats elapsed waiting time in whole minutes; marks items waiting 15+ min as aged. */
export function formatWaitingMinutes(iso: string | null | undefined, nowMs = Date.now()): { label: string; aged: boolean } | null {
  if (!iso) return null;
  const t = Date.parse(iso);
  if (!Number.isFinite(t)) return null;
  const minutes = Math.floor(Math.max(0, nowMs - t) / 60_000);
  if (minutes < 1) return { label: "Waiting <1 min", aged: false };
  return { label: `Waiting ${minutes} min`, aged: minutes >= 15 };
}

export interface NeedsYouHeaderProps {
  agentName: string;
  role?: MentionChipRole;
  /** Blocker or project context beside the mention chip. */
  context?: string | null;
  /** ISO timestamp when this ask started waiting. */
  askedAt?: string | null;
  /** Optional custom right element (e.g. a DeadlineChip). */
  trailing?: ReactNode;
}

/**
 * Unified mobile Needs You card header: 28pt Eclipse-Cut agent mention chip (presence="waiting"),
 * blocker/project context, and live 30s-ticking tabular-nums "Waiting N min" badge.
 */
export function NeedsYouHeader({ agentName, role = "lead", context, askedAt, trailing }: NeedsYouHeaderProps) {
  const { colors, warm } = useTheme();
  const [nowMs, setNowMs] = useState(() => Date.now());
  const hasValidAskedAt = Boolean(askedAt && Number.isFinite(Date.parse(askedAt)));

  useEffect(() => {
    if (!hasValidAskedAt) return undefined;
    const id = setInterval(() => setNowMs(Date.now()), 30_000);
    return () => clearInterval(id);
  }, [hasValidAskedAt]);

  const waiting = hasValidAskedAt ? formatWaitingMinutes(askedAt, nowMs) : null;

  return (
    <View testID="needs-you-card-header" style={styles.row}>
      <View style={styles.left}>
        <AgentMentionChip name={agentName} role={role} size="header" presence="waiting" testID="needs-you-agent-chip" />
        {context ? (
          <Text numberOfLines={1} style={[styles.context, { color: colors.textSecondary }]}>
            {context}
          </Text>
        ) : null}
      </View>
      <View style={styles.right}>
        {trailing}
        {!trailing && waiting ? (
          <View
            testID="needs-you-waiting-badge"
            style={[
              styles.badge,
              waiting.aged
                ? { backgroundColor: warm.sunFill, borderColor: warm.sunLine, borderWidth: 1 }
                : { backgroundColor: colors.surfaceRaised },
            ]}
          >
            <Text style={[styles.badgeText, { color: waiting.aged ? warm.waitingInk : colors.textTertiary }]}>{waiting.label}</Text>
          </View>
        ) : null}
      </View>
    </View>
  );
}

const styles = StyleSheet.create({
  row: {
    flexDirection: "row",
    alignItems: "center",
    justifyContent: "space-between",
    gap: 8,
    flexWrap: "wrap",
  },
  left: {
    flexDirection: "row",
    alignItems: "center",
    gap: 8,
    flexShrink: 1,
    minWidth: 0,
  },
  context: {
    fontSize: 13,
    lineHeight: 18,
    flexShrink: 1,
  },
  right: {
    flexDirection: "row",
    alignItems: "center",
    gap: 6,
    flexShrink: 0,
  },
  badge: {
    height: 22,
    borderRadius: 999,
    paddingHorizontal: 8,
    alignItems: "center",
    justifyContent: "center",
  },
  badgeText: {
    fontSize: 11,
    lineHeight: 14,
    fontWeight: "500",
    fontVariant: ["tabular-nums"],
  },
});
