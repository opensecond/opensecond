import { useMemo, useState } from "react";
import { Alert, Pressable, ScrollView, StyleSheet, Switch, View } from "react-native";
import type { AgentMode, RoomMentionCandidate } from "@/api";
import { useMentionCandidates, useAddGroupMembers } from "@/state/queries";
import { useTheme } from "@/theme";
import { Icon, Segmented, Sheet, TeammateAvatar, Text, TextField, castRoleFor } from "@/ui";
import { modeBadgeLabel } from "./groupEvents";

export interface AddMembersSheetProps {
  visible: boolean;
  room: number;
  spaceName: string;
  onClose: () => void;
}

const MODE_OPTIONS: readonly { value: AgentMode; label: string }[] = [
  { value: "active", label: modeBadgeLabel("active") },
  { value: "listen", label: modeBadgeLabel("listen") },
  { value: "mention", label: modeBadgeLabel("mention") },
];

/**
 * W13.2L/D: Mobile Add Members Sheet.
 * Separates same-Space teammates from cross-Space Guests (isolated badge + home Space name),
 * defaults join mode to Smart (`listen`), and defaults `sharePastMessages` ON for same-Space
 * teammates and OFF for cross-Space Guests with explicit isolation hint.
 */
export function AddMembersSheet({ visible, room, spaceName, onClose }: AddMembersSheetProps) {
  const { colors, radius, scheme, spacing, warm } = useTheme();
  const [query, setQuery] = useState("");
  const [selectedIds, setSelectedIds] = useState<string[]>([]);
  const [joinMode, setJoinMode] = useState<AgentMode>("listen");
  const [shareOverrides, setShareOverrides] = useState<Record<string, boolean>>({});
  const [wasVisible, setWasVisible] = useState(visible);

  if (wasVisible !== visible) {
    setWasVisible(visible);
    if (visible) {
      setQuery("");
      setSelectedIds([]);
      setJoinMode("listen");
      setShareOverrides({});
    }
  }

  const candidatesQuery = useMentionCandidates(room, query, visible);
  const addMembers = useAddGroupMembers(room);

  const inGroup = useMemo(() => candidatesQuery.data?.inGroup ?? [], [candidatesQuery.data?.inGroup]);
  const canAdd = useMemo(() => candidatesQuery.data?.canAdd ?? [], [candidatesQuery.data?.canAdd]);
  const resolvedSpace = candidatesQuery.data?.spaceName || spaceName;
  const sameSpace = useMemo(() => canAdd.filter((c) => !c.isCrossSpaceGuest), [canAdd]);
  const guests = useMemo(() => canAdd.filter((c) => c.isCrossSpaceGuest), [canAdd]);
  const inGroupSameSpace = useMemo(
    () => inGroup.filter((c) => !c.homeSpaceName || c.homeSpaceName === resolvedSpace),
    [inGroup, resolvedSpace],
  );

  const byId = useMemo(() => {
    const map = new Map<string, RoomMentionCandidate>();
    for (const c of canAdd) map.set(c.agentId, c);
    return map;
  }, [canAdd]);

  const selected = useMemo(
    () => selectedIds.map((id) => byId.get(id)).filter((c): c is RoomMentionCandidate => c !== undefined),
    [byId, selectedIds],
  );
  const selectedGuests = selected.filter((c) => c.isCrossSpaceGuest);
  const selectedSameSpace = selected.filter((c) => !c.isCrossSpaceGuest);

  const toggle = (id: string) => {
    setSelectedIds((prev) => (prev.includes(id) ? prev.filter((x) => x !== id) : [...prev, id]));
  };

  const shareFor = (c: RoomMentionCandidate): boolean =>
    shareOverrides[c.agentId] ?? (c.isCrossSpaceGuest ? false : c.defaultSharePastMessages);

  const submit = () => {
    if (selected.length === 0 || addMembers.isPending) return;
    addMembers.mutate(
      {
        members: selected.map((c) => ({
          agentId: c.agentId,
          mode: joinMode,
          sharePastMessages: shareFor(c),
        })),
      },
      {
        onSuccess: () => onClose(),
        onError: (err) => Alert.alert("Couldn't add members", err instanceof Error ? err.message : "Try again."),
      },
    );
  };

  const cardBg = scheme === "dark" ? colors.surfaceL1 : colors.surface;

  const renderCandidateRow = (c: RoomMentionCandidate, opts: { disabled?: boolean; index: number }) => {
    const isSelected = selectedIds.includes(c.agentId);
    const subtitle = c.isCrossSpaceGuest ? [c.role, c.homeSpaceName].filter(Boolean).join(" · ") : c.role || "Teammate";
    return (
      <Pressable
        key={c.agentId}
        testID={`add-member-row-${c.agentId}`}
        disabled={opts.disabled}
        onPress={() => toggle(c.agentId)}
        accessibilityRole="checkbox"
        accessibilityState={{ checked: opts.disabled ? true : isSelected, disabled: opts.disabled }}
        accessibilityLabel={`${c.name}${c.isCrossSpaceGuest ? `, Guest from ${c.homeSpaceName}` : ""}`}
        style={({ pressed }) => [
          styles.row,
          opts.index > 0 && { borderTopWidth: StyleSheet.hairlineWidth, borderTopColor: colors.borderLight },
          { backgroundColor: pressed && !opts.disabled ? colors.surfaceL3 : "transparent" },
          opts.disabled && { opacity: 0.6 },
        ]}
      >
        <TeammateAvatar role={castRoleFor({ id: c.agentId, name: c.name })} name={c.name} size={36} />
        <View style={styles.fill}>
          <View style={styles.nameLine}>
            <Text weight="500" numberOfLines={1} style={styles.shrink}>
              {c.name}
            </Text>
            {c.isCrossSpaceGuest ? (
              <View style={[styles.guestChip, { backgroundColor: colors.statusErrorBg, borderColor: colors.statusError }]}>
                <Text style={[styles.chipText, { color: colors.statusErrorText }]}>Guest</Text>
              </View>
            ) : null}
          </View>
          <Text variant="footnote" tone="secondary" numberOfLines={1}>
            {subtitle}
          </Text>
        </View>
        {opts.disabled ? (
          <View style={[styles.inGroupPill, { backgroundColor: colors.surfaceL2, borderColor: colors.borderDefault }]}>
            <Text style={[styles.chipText, { color: colors.textTertiary }]}>In group</Text>
          </View>
        ) : (
          <View
            style={[
              styles.check,
              isSelected
                ? { backgroundColor: warm.sun, borderColor: warm.sun }
                : { backgroundColor: "transparent", borderColor: colors.borderHeavy },
            ]}
          >
            {isSelected ? <Icon name="checkmark" size={14} color={warm.sunInk} /> : null}
          </View>
        )}
      </Pressable>
    );
  };

  return (
    <Sheet
      visible={visible}
      title={selected.length > 0 ? `Add members · ${selected.length} selected` : "Add members"}
      onClose={onClose}
      left={{ label: "Cancel", onPress: onClose }}
      right={{
        label: addMembers.isPending ? "Adding…" : "Add",
        strong: true,
        disabled: selected.length === 0 || addMembers.isPending,
        onPress: submit,
      }}
    >
      <ScrollView
        keyboardShouldPersistTaps="handled"
        contentContainerStyle={{ paddingHorizontal: spacing.lg, paddingBottom: spacing.xl, gap: spacing.md }}
      >
        <TextField
          testID="add-members-search"
          value={query}
          onChangeText={setQuery}
          placeholder="Search teammates, roles, or spaces"
          accessibilityLabel="Search teammates, roles, or spaces"
          autoCapitalize="none"
          autoCorrect={false}
        />

        {selected.length > 0 ? (
          <View testID="add-members-selected-chips" style={styles.chipRow}>
            {selected.map((c) => (
              <Pressable
                key={c.agentId}
                onPress={() => toggle(c.agentId)}
                accessibilityRole="button"
                accessibilityLabel={`Remove ${c.name} from selection`}
                style={[
                  styles.selChip,
                  c.isCrossSpaceGuest
                    ? { backgroundColor: colors.statusErrorBg, borderColor: colors.statusError }
                    : { backgroundColor: colors.statusInfoBg, borderColor: colors.statusInfo },
                ]}
              >
                <TeammateAvatar role={castRoleFor({ id: c.agentId, name: c.name })} name={c.name} size={18} />
                <Text style={[styles.selChipText, { color: c.isCrossSpaceGuest ? colors.statusErrorText : colors.statusInfoText }]}>
                  {c.isCrossSpaceGuest ? `${c.name} · Guest` : c.name}
                </Text>
                <Icon name="close" size={12} color={c.isCrossSpaceGuest ? colors.statusErrorText : colors.statusInfoText} />
              </Pressable>
            ))}
          </View>
        ) : null}

        {selected.length > 0 ? (
          <View style={[styles.card, { backgroundColor: cardBg, borderColor: colors.borderDefault, borderRadius: radius.lg }]}>
            <View style={styles.configBlock}>
              <Text variant="footnote" weight="600" tone="secondary">
                Default mode on join
              </Text>
              <Segmented accessibilityLabel="Default participation mode" value={joinMode} onChange={setJoinMode} options={MODE_OPTIONS} />
            </View>
            {selectedSameSpace.length > 0 ? (
              <View style={[styles.toggleRow, { borderTopWidth: StyleSheet.hairlineWidth, borderTopColor: colors.borderLight }]}>
                <View style={styles.fill}>
                  <Text variant="footnote" weight="600">
                    Share past messages ({resolvedSpace})
                  </Text>
                  <Text variant="caption" tone="tertiary">
                    ON by default for teammates in {resolvedSpace}.
                  </Text>
                </View>
                <Switch
                  value={selectedSameSpace.every((c) => shareFor(c))}
                  onValueChange={(next) =>
                    setShareOverrides((prev) => {
                      const copy = { ...prev };
                      for (const c of selectedSameSpace) copy[c.agentId] = next;
                      return copy;
                    })
                  }
                  accessibilityLabel="Share past messages for same-space teammates"
                />
              </View>
            ) : null}
            {selectedGuests.length > 0 ? (
              <View style={[styles.toggleRow, { borderTopWidth: StyleSheet.hairlineWidth, borderTopColor: colors.borderLight }]}>
                <View style={styles.fill}>
                  <Text variant="footnote" weight="600">
                    Share past messages (Guests)
                  </Text>
                  <Text variant="caption" tone="tertiary">
                    Guest — isolated to this group
                  </Text>
                </View>
                <Switch
                  value={selectedGuests.every((c) => shareFor(c))}
                  onValueChange={(next) =>
                    setShareOverrides((prev) => {
                      const copy = { ...prev };
                      for (const c of selectedGuests) copy[c.agentId] = next;
                      return copy;
                    })
                  }
                  accessibilityLabel="Share past messages for cross-space guests"
                />
              </View>
            ) : null}
          </View>
        ) : null}

        <View style={styles.section}>
          <View style={styles.sectionHead}>
            <Text variant="footnote" weight="600" tone="secondary">
              In this space
            </Text>
            <Text variant="caption" tone="tertiary">
              {resolvedSpace}
            </Text>
          </View>
          <View style={[styles.card, { backgroundColor: cardBg, borderColor: colors.borderDefault, borderRadius: radius.lg }]}>
            {inGroupSameSpace.map((c, i) => renderCandidateRow(c, { disabled: true, index: i }))}
            {sameSpace.map((c, i) => renderCandidateRow(c, { index: i + inGroupSameSpace.length }))}
            {inGroupSameSpace.length === 0 && sameSpace.length === 0 ? (
              <Text variant="footnote" tone="tertiary" style={styles.emptyText}>
                {candidatesQuery.isPending ? "Loading teammates…" : `No matching teammates in ${resolvedSpace}.`}
              </Text>
            ) : null}
          </View>
        </View>

        {guests.length > 0 ? (
          <View testID="add-members-guests-section" style={styles.section}>
            <View style={styles.sectionHead}>
              <Text variant="footnote" weight="600" tone="secondary">
                Other spaces · joins as Guest
              </Text>
              <Text variant="caption" tone="tertiary">
                Isolated
              </Text>
            </View>
            <View style={[styles.card, { backgroundColor: cardBg, borderColor: colors.borderDefault, borderRadius: radius.lg }]}>
              {guests.map((c, i) => renderCandidateRow(c, { index: i }))}
            </View>
          </View>
        ) : null}

        {selectedGuests.length > 0 ? (
          <View
            testID="add-members-guest-notice"
            style={[
              styles.notice,
              {
                backgroundColor: colors.statusWarningBg,
                borderColor: colors.statusWarning,
                borderRadius: radius.md,
              },
            ]}
          >
            <Icon name="shield-outline" size={16} color={colors.statusWarningText} />
            <Text style={[styles.noticeText, { color: colors.statusWarningText }]}>
              {selectedGuests.length === 1
                ? `${selectedGuests[0]!.name} joins as a Guest from ${selectedGuests[0]!.homeSpaceName} — Guest — isolated to this group, not ${resolvedSpace}'s memory.`
                : `${selectedGuests.length} Guests join from other spaces — Guest — isolated to this group, not ${resolvedSpace}'s memory.`}
            </Text>
          </View>
        ) : null}
      </ScrollView>
    </Sheet>
  );
}

const styles = StyleSheet.create({
  section: { gap: 6 },
  sectionHead: { flexDirection: "row", alignItems: "center", justifyContent: "space-between", paddingHorizontal: 4 },
  card: { borderWidth: StyleSheet.hairlineWidth, overflow: "hidden" },
  row: { flexDirection: "row", alignItems: "center", gap: 12, paddingHorizontal: 14, paddingVertical: 10 },
  nameLine: { flexDirection: "row", alignItems: "center", gap: 6 },
  fill: { flex: 1, minWidth: 0 },
  shrink: { flexShrink: 1 },
  check: { width: 22, height: 22, borderRadius: 11, borderWidth: 1.5, alignItems: "center", justifyContent: "center" },
  inGroupPill: { paddingHorizontal: 9, paddingVertical: 3, borderRadius: 999, borderWidth: StyleSheet.hairlineWidth },
  guestChip: { paddingHorizontal: 6, paddingVertical: 1.5, borderRadius: 999, borderWidth: StyleSheet.hairlineWidth },
  chipText: { fontSize: 11, lineHeight: 13, fontWeight: "600" },
  chipRow: { flexDirection: "row", flexWrap: "wrap", gap: 6 },
  selChip: {
    flexDirection: "row",
    alignItems: "center",
    gap: 5,
    paddingLeft: 4,
    paddingRight: 8,
    paddingVertical: 4,
    borderRadius: 999,
    borderWidth: StyleSheet.hairlineWidth,
  },
  selChipText: { fontSize: 12.5, lineHeight: 16, fontWeight: "600" },
  configBlock: { padding: 12, gap: 8 },
  toggleRow: { flexDirection: "row", alignItems: "center", gap: 12, paddingHorizontal: 12, paddingVertical: 10 },
  emptyText: { padding: 14 },
  notice: { flexDirection: "row", alignItems: "flex-start", gap: 8, padding: 12, borderWidth: StyleSheet.hairlineWidth },
  noticeText: { flex: 1, fontSize: 12.5, lineHeight: 17, fontWeight: "500" },
});
