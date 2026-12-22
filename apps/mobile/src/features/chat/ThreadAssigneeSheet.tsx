import { useState } from "react";
import { Pressable, ScrollView, StyleSheet, View } from "react-native";
import { ApiError, errorCodeOf, type AgentRow, type AssignThreadRequest, type AssignThreadResponse, type ThreadAssigneeKind } from "@/api";
import { avatarTileBg } from "@/features/agents/spaceTeammates";
import { useTheme } from "@/theme";
import { Button, Icon, Sheet, TeammateAvatar, Text, TextField, castRoleFor } from "@/ui";

export interface ThreadAssigneeSheetProps {
  visible: boolean;
  spaceId: number;
  assigneeKind?: ThreadAssigneeKind | null;
  assigneeAgentId?: string | null;
  agents: readonly AgentRow[];
  onAssign: (request: AssignThreadRequest) => Promise<AssignThreadResponse>;
  onRefreshThread: () => Promise<unknown>;
  onClose: () => void;
}

/** Calm inline Thread Assignee picker sheet supporting `409 stale_fence` refresh-and-retry recovery. */
export function ThreadAssigneeSheet({
  visible,
  spaceId,
  assigneeKind,
  assigneeAgentId,
  agents,
  onAssign,
  onRefreshThread,
  onClose,
}: ThreadAssigneeSheetProps) {
  const { colors, scheme, warm, radius, spacing } = useTheme();
  const [handoffNote, setHandoffNote] = useState("");
  const [submitting, setSubmitting] = useState(false);
  const [errorText, setErrorText] = useState<string | null>(null);
  const [staleAttempt, setStaleAttempt] = useState<AssignThreadRequest | null>(null);

  const enabled = agents.filter((a) => a.enabled);
  const members = enabled.filter((a) => (a.homeSpace ?? 1) === spaceId);
  const guests = enabled.filter((a) => (a.homeSpace ?? 1) !== spaceId);

  const submit = async (request: AssignThreadRequest) => {
    if (submitting) return;
    setSubmitting(true);
    setErrorText(null);
    setStaleAttempt(null);
    try {
      await onAssign(request);
      setHandoffNote("");
      onClose();
    } catch (err) {
      const code = errorCodeOf(err);
      const isStale =
        err instanceof ApiError && err.status === 409 && (code === "stale_fence" || err.message.toLowerCase().includes("stale"));
      if (isStale) {
        setStaleAttempt(request);
        return;
      }
      if (err instanceof ApiError && err.status === 409 && code === "delegation_cycle") {
        setErrorText("Can't assign here — that teammate is already in this thread's delegation chain.");
        return;
      }
      setErrorText(err instanceof Error ? err.message : "Could not reassign thread.");
    } finally {
      setSubmitting(false);
    }
  };

  const refreshAndRetry = async () => {
    if (!staleAttempt || submitting) return;
    setSubmitting(true);
    try {
      await onRefreshThread();
      setSubmitting(false);
      await submit(staleAttempt);
    } catch (err) {
      setSubmitting(false);
      setErrorText(err instanceof Error ? err.message : "Could not refresh thread.");
    }
  };

  const renderAgentRow = (agent: AgentRow, isGuest: boolean) => {
    const selected = assigneeKind === "agent" && assigneeAgentId === agent.id;
    const role = castRoleFor({ id: agent.id, name: agent.name, lead: agent.id === "main" });
    const active = agent.workSummary?.active;
    const max = agent.maxConcurrentThreads;
    return (
      <Pressable
        key={agent.id}
        testID={`assignee-option-${agent.id}`}
        disabled={submitting}
        onPress={() => {
          submit({
            assigneeKind: "agent",
            assigneeAgentId: agent.id,
            guest: isGuest,
            ...(handoffNote.trim() ? { handoffNote: handoffNote.trim() } : {}),
          }).catch(() => undefined);
        }}
        accessibilityRole="button"
        accessibilityState={{ selected }}
        style={({ pressed }) => [
          styles.row,
          {
            backgroundColor: selected
              ? scheme === "dark"
                ? colors.surfaceL3
                : colors.controlFill
              : pressed
                ? colors.surfaceL2
                : "transparent",
            borderRadius: radius.md,
          },
        ]}
      >
        <View style={[styles.avatarTile, { backgroundColor: avatarTileBg(role, scheme) }]}>
          <TeammateAvatar role={role} name={agent.name} lead={agent.id === "main"} size={24} />
        </View>
        <View style={styles.rowBody}>
          <Text weight={selected ? "600" : "500"} numberOfLines={1} style={{ color: colors.text }}>
            {agent.name}
          </Text>
          {isGuest ? (
            <Text variant="caption" tone="tertiary">
              Guest · this thread only
            </Text>
          ) : null}
        </View>
        {active != null && max != null ? (
          <Text variant="caption" tone="tertiary" style={styles.tabular}>
            {`${active}/${max}`}
          </Text>
        ) : null}
        {selected ? <Icon name="checkmark" size={18} color={colors.text} /> : null}
      </Pressable>
    );
  };

  return (
    <Sheet visible={visible} title="Assignee" onClose={onClose} right={{ label: "Done", onPress: onClose }}>
      <ScrollView contentContainerStyle={{ padding: spacing.lg, gap: spacing.sm }}>
        {staleAttempt ? (
          <View
            testID="assignee-stale-fence-banner"
            style={[
              styles.banner,
              {
                backgroundColor: scheme === "dark" ? colors.surfaceL2 : colors.surface,
                borderColor: colors.statusWarning,
                borderRadius: radius.md,
                padding: spacing.md,
              },
            ]}
          >
            <Text variant="caption" style={{ color: colors.needsYou }}>
              This thread changed elsewhere. Refresh to sync the latest assignee, then retry.
            </Text>
            <View style={styles.bannerActions}>
              <View testID="assignee-stale-fence-retry">
                <Button
                  label="Refresh & retry"
                  loading={submitting}
                  onPress={() => {
                    refreshAndRetry().catch(() => undefined);
                  }}
                />
              </View>
              <Button
                variant="plain"
                label="Refresh only"
                onPress={() => {
                  onRefreshThread()
                    .then(() => setStaleAttempt(null))
                    .catch(() => undefined);
                }}
              />
            </View>
          </View>
        ) : null}

        {errorText ? (
          <Text testID="assignee-error-text" variant="caption" style={{ color: colors.danger }}>
            {errorText}
          </Text>
        ) : null}

        <Pressable
          testID="assignee-option-human"
          disabled={submitting}
          onPress={() => {
            submit({
              assigneeKind: "human",
              assigneeAgentId: null,
              ...(handoffNote.trim() ? { handoffNote: handoffNote.trim() } : {}),
            }).catch(() => undefined);
          }}
          accessibilityRole="button"
          accessibilityState={{ selected: assigneeKind === "human" }}
          style={({ pressed }) => [
            styles.row,
            {
              backgroundColor:
                assigneeKind === "human"
                  ? scheme === "dark"
                    ? colors.surfaceL3
                    : colors.controlFill
                  : pressed
                    ? colors.surfaceL2
                    : "transparent",
              borderRadius: radius.md,
            },
          ]}
        >
          <View style={[styles.avatarTile, { backgroundColor: scheme === "dark" ? colors.surfaceL3 : colors.controlFill }]}>
            <Icon name="person-outline" size={16} color={colors.text} />
          </View>
          <Text weight={assigneeKind === "human" ? "600" : "500"} style={[styles.rowBody, { color: colors.text }]}>
            You
          </Text>
          {assigneeKind === "human" ? <Icon name="checkmark" size={18} color={colors.text} /> : null}
        </Pressable>

        {members.map((a) => renderAgentRow(a, false))}

        {guests.length > 0 ? (
          <View style={{ marginTop: spacing.xs, gap: spacing.xs }}>
            <Text variant="caption" tone="tertiary" style={{ paddingHorizontal: spacing.sm }}>
              Other Spaces (guest)
            </Text>
            {guests.map((a) => renderAgentRow(a, true))}
          </View>
        ) : null}

        <View
          style={{
            marginTop: spacing.sm,
            borderTopWidth: StyleSheet.hairlineWidth,
            borderTopColor: warm.glassEdge,
            paddingTop: spacing.md,
          }}
        >
          <TextField
            testID="assignee-handoff-note"
            value={handoffNote}
            onChangeText={setHandoffNote}
            placeholder="Optional handoff note…"
            accessibilityLabel="Handoff note"
          />
        </View>
      </ScrollView>
    </Sheet>
  );
}

const styles = StyleSheet.create({
  row: {
    flexDirection: "row",
    alignItems: "center",
    gap: 12,
    paddingHorizontal: 10,
    paddingVertical: 10,
  },
  avatarTile: {
    width: 30,
    height: 30,
    borderRadius: 9,
    alignItems: "center",
    justifyContent: "center",
  },
  rowBody: { flex: 1, minWidth: 0 },
  banner: {
    borderWidth: StyleSheet.hairlineWidth,
    gap: 10,
  },
  bannerActions: {
    flexDirection: "row",
    alignItems: "center",
    gap: 8,
  },
  tabular: { fontVariant: ["tabular-nums"] },
});
