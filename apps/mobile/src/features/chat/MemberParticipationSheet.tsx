import { Alert, Pressable, ScrollView, StyleSheet, Switch, View } from "react-native";
import type { AgentMode, GroupMemberView } from "@/api";
import { useRemoveGroupMember, useUpdateGroupMember } from "@/state/queries";
import { useTheme } from "@/theme";
import { Icon, Segmented, Sheet, TeammateAvatar, Text, castRoleFor } from "@/ui";
import { availabilityLabel, modeBadgeLabel, modeDescription } from "./groupEvents";

export interface MemberParticipationSheetProps {
  visible: boolean;
  room: number;
  groupSpaceName: string;
  member: GroupMemberView | null;
  onClose: () => void;
  onMessageDirect?: (member: GroupMemberView) => void;
  onViewAgentInfo: (member: GroupMemberView) => void;
}

const MODE_OPTIONS: readonly { value: AgentMode; label: string }[] = [
  { value: "active", label: modeBadgeLabel("active") },
  { value: "listen", label: modeBadgeLabel("listen") },
  { value: "mention", label: modeBadgeLabel("mention") },
];

/**
 * W13.3L/D: Member Participation & History Half-Sheet.
 * Uses canonical modes (`active`, `listen` -> Smart, `mention` -> @only) plus a separate
 * Group Lead switch (never a `"lead"` mode enum), `sharePastMessages` toggle, and remove action.
 */
export function MemberParticipationSheet({
  visible,
  room,
  groupSpaceName,
  member,
  onClose,
  onMessageDirect,
  onViewAgentInfo,
}: MemberParticipationSheetProps) {
  const { colors, radius, scheme, spacing } = useTheme();
  const updateMember = useUpdateGroupMember(room);
  const removeMember = useRemoveGroupMember(room);

  if (!member) return null;
  const busy = updateMember.isPending || removeMember.isPending;
  const cardBg = scheme === "dark" ? colors.surfaceL1 : colors.surface;
  const roleSubtitle = member.isGuest
    ? `Guest from ${member.homeSpaceName} — isolated to this group`
    : [member.role, `${member.homeSpaceName} space`].filter(Boolean).join(" · ");

  const patch = (request: { mode?: AgentMode; isLead?: boolean; sharePastMessages?: boolean }) => {
    updateMember.mutate(
      { agentId: member.agentId, request },
      {
        onError: (err) => Alert.alert("Couldn't update member", err instanceof Error ? err.message : "Try again."),
      },
    );
  };

  const confirmRemove = () => {
    Alert.alert(`Remove ${member.name}?`, `${member.name} will stop participating in this group.`, [
      { text: "Cancel", style: "cancel" },
      {
        text: "Remove",
        style: "destructive",
        onPress: () => {
          removeMember.mutate(member.agentId, {
            onSuccess: () => onClose(),
            onError: (err) => Alert.alert("Couldn't remove member", err instanceof Error ? err.message : "Try again."),
          });
        },
      },
    ]);
  };

  return (
    <Sheet visible={visible} title={member.name} onClose={onClose} right={{ label: "Done", strong: true, onPress: onClose }}>
      <ScrollView contentContainerStyle={{ paddingHorizontal: spacing.lg, paddingBottom: spacing.xl, gap: spacing.md }}>
        <View style={styles.hero}>
          <TeammateAvatar
            role={castRoleFor({ id: member.agentId, name: member.name, lead: member.isLead })}
            name={member.name}
            lead={member.isLead}
            size={56}
          />
          <Text variant="title" style={styles.center}>
            {member.name}
          </Text>
          <Text variant="footnote" tone="secondary" style={styles.center}>
            {roleSubtitle}
          </Text>
          <View style={[styles.availPill, { backgroundColor: colors.surfaceL2, borderColor: colors.borderDefault }]}>
            <View
              style={[
                styles.dot,
                {
                  backgroundColor:
                    member.availabilityStatus === "active"
                      ? colors.statusSuccess
                      : member.availabilityStatus === "busy"
                        ? colors.statusInfo
                        : member.availabilityStatus === "idle"
                          ? colors.statusWarning
                          : colors.textTertiary,
                },
              ]}
            />
            <Text style={[styles.availText, { color: colors.textSecondary }]}>{availabilityLabel(member.availabilityStatus)}</Text>
          </View>
        </View>

        <View style={[styles.card, { backgroundColor: cardBg, borderColor: colors.borderDefault, borderRadius: radius.lg }]}>
          <View style={styles.pad}>
            <Text variant="footnote" weight="600" tone="secondary">
              {`How ${member.name} participates here`}
            </Text>
            <Segmented
              accessibilityLabel={`${member.name} participation mode`}
              value={member.mode}
              onChange={(mode) => {
                if (!busy && mode !== member.mode) patch({ mode });
              }}
              options={MODE_OPTIONS}
            />
            <Text variant="caption" tone="tertiary">
              {modeDescription(member.mode)}
            </Text>
          </View>
          <View style={[styles.switchRow, { borderTopWidth: StyleSheet.hairlineWidth, borderTopColor: colors.borderLight }]}>
            <View style={styles.fill}>
              <Text weight="500">Group Lead</Text>
              <Text variant="caption" tone="tertiary">
                Coordinates handoffs inside this group.
              </Text>
            </View>
            <Switch
              testID="member-lead-switch"
              value={Boolean(member.isLead)}
              disabled={busy}
              onValueChange={(isLead) => patch({ isLead })}
              accessibilityLabel={`${member.name} group lead`}
            />
          </View>
        </View>

        <View style={[styles.card, { backgroundColor: cardBg, borderColor: colors.borderDefault, borderRadius: radius.lg }]}>
          <View style={styles.switchRow}>
            <View style={styles.fill}>
              <Text weight="500">Share past messages</Text>
              <Text variant="caption" tone="tertiary">
                {member.isGuest
                  ? "Guest — isolated to this group"
                  : member.sharePastMessages
                    ? `ON by default for teammates in ${groupSpaceName}.`
                    : "Only sees messages from join onward."}
              </Text>
            </View>
            <Switch
              testID="member-history-switch"
              value={member.sharePastMessages}
              disabled={busy}
              onValueChange={(sharePastMessages) => patch({ sharePastMessages })}
              accessibilityLabel={`Share past messages with ${member.name}`}
            />
          </View>
        </View>

        <View style={[styles.card, { backgroundColor: cardBg, borderColor: colors.borderDefault, borderRadius: radius.lg }]}>
          {onMessageDirect ? (
            <Pressable
              onPress={() => {
                onClose();
                onMessageDirect(member);
              }}
              style={({ pressed }) => [styles.actionRow, pressed && { backgroundColor: colors.surfaceL3 }]}
              accessibilityRole="button"
            >
              <Icon name="chatbubble-outline" size={18} color={colors.textSecondary} />
              <Text style={styles.fill}>{`Message ${member.name} directly`}</Text>
              <Icon name="chevron-forward" size={16} color={colors.textTertiary} />
            </Pressable>
          ) : null}
          <Pressable
            testID="member-view-agent-info"
            onPress={() => {
              onClose();
              onViewAgentInfo(member);
            }}
            style={({ pressed }) => [
              styles.actionRow,
              onMessageDirect && { borderTopWidth: StyleSheet.hairlineWidth, borderTopColor: colors.borderLight },
              pressed && { backgroundColor: colors.surfaceL3 },
            ]}
            accessibilityRole="button"
          >
            <Icon name="person-outline" size={18} color={colors.textSecondary} />
            <Text style={styles.fill}>View agent info</Text>
            <Icon name="chevron-forward" size={16} color={colors.textTertiary} />
          </Pressable>
        </View>

        <Pressable
          testID="member-remove-btn"
          disabled={busy}
          onPress={confirmRemove}
          accessibilityRole="button"
          style={({ pressed }) => [
            styles.removeBtn,
            {
              backgroundColor: cardBg,
              borderColor: colors.borderDefault,
              borderRadius: radius.lg,
              opacity: pressed ? 0.75 : busy ? 0.5 : 1,
            },
          ]}
        >
          <Icon name="remove-circle-outline" size={18} color={colors.statusErrorText} />
          <Text weight="600" style={{ color: colors.statusErrorText }}>
            Remove from group
          </Text>
        </Pressable>
      </ScrollView>
    </Sheet>
  );
}

const styles = StyleSheet.create({
  hero: { alignItems: "center", gap: 6, paddingTop: 4 },
  center: { textAlign: "center" },
  availPill: {
    flexDirection: "row",
    alignItems: "center",
    gap: 6,
    paddingHorizontal: 10,
    paddingVertical: 4,
    borderRadius: 999,
    borderWidth: StyleSheet.hairlineWidth,
  },
  dot: { width: 7, height: 7, borderRadius: 4 },
  availText: { fontSize: 12, lineHeight: 15, fontWeight: "600" },
  card: { borderWidth: StyleSheet.hairlineWidth, overflow: "hidden" },
  pad: { padding: 14, gap: 10 },
  switchRow: { flexDirection: "row", alignItems: "center", gap: 12, paddingHorizontal: 14, paddingVertical: 12 },
  fill: { flex: 1, minWidth: 0 },
  actionRow: { flexDirection: "row", alignItems: "center", gap: 12, paddingHorizontal: 14, paddingVertical: 13 },
  removeBtn: {
    flexDirection: "row",
    alignItems: "center",
    justifyContent: "center",
    gap: 8,
    paddingVertical: 13,
    borderWidth: StyleSheet.hairlineWidth,
  },
});
