import { Pressable, ScrollView, StyleSheet, View } from "react-native";
import Animated, { FadeIn, useReducedMotion } from "react-native-reanimated";
import { MOTION, useTheme } from "@/theme";
import {
  Icon,
  MENTION_CHIP_PALETTE,
  MentionAvatar,
  Text,
  castRoleFor,
  mentionTagColor,
  type MentionChipRole,
  type MentionPresence,
} from "@/ui";
import { modeBadgeLabel } from "./groupEvents";
import type { MentionCandidate } from "./mentions";

const MAX_LIST_HEIGHT = 264;

function presenceFromAvailability(status: MentionCandidate["availabilityStatus"]): MentionPresence | undefined {
  if (!status) return undefined;
  if (status === "busy") return "busy";
  if (status === "idle") return "waiting";
  return "online";
}

/**
 * The `@` typeahead above the message box: grouped into `In this group` and `Add to group` (1-tap add with canonical
 * v1 defaults: Smart mode, history ON for same-Space agents, OFF for cross-Space Guests). Scrollable across 60+ bots
 * with crisp 44px rows and a pinned `+ New bot` footer.
 */
export function MentionList({
  items,
  onPick,
  onInviteOutside,
  onNewBot,
}: {
  items: readonly MentionCandidate[];
  onPick: (candidate: MentionCandidate) => void;
  onInviteOutside?: () => void;
  onNewBot?: () => void;
}) {
  const theme = useTheme();
  const { colors, radius, scheme, spacing, warm } = theme;
  const resolvedScheme: "light" | "dark" = scheme === "dark" ? "dark" : "light";
  const reduced = useReducedMotion();

  if (items.length === 0 && !onInviteOutside && !onNewBot) return null;
  const inGroup = items.filter((c) => c.here);
  const canAdd = items.filter((c) => !c.here);
  const hasFooter = Boolean(onNewBot || onInviteOutside);
  const entering = !reduced && typeof FadeIn?.duration === "function" ? FadeIn.duration(MOTION.fast) : undefined;

  const renderRow = (c: MentionCandidate, index: number) => {
    const role: MentionChipRole = c.kind === "person" ? "human" : castRoleFor({ id: c.id, name: c.name });
    const tone = resolvedScheme === "dark" ? MENTION_CHIP_PALETTE[role].dark : MENTION_CHIP_PALETTE[role].light;
    const tagColor = mentionTagColor(role, resolvedScheme);
    const subtitle = [c.role, c.isGuest && c.homeSpaceName ? c.homeSpaceName : null].filter(Boolean).join(" · ");
    return (
      <Pressable
        key={`${c.kind}:${c.id}`}
        testID={`mention-candidate-${c.id}`}
        onPress={() => onPick(c)}
        accessibilityRole="menuitem"
        accessibilityLabel={c.here ? `Mention ${c.name}` : `Add ${c.name} to group and mention them`}
        style={({ pressed }) => [
          styles.row,
          { gap: spacing.sm + 2, paddingHorizontal: spacing.md, minHeight: 44 },
          index > 0 && { borderTopWidth: StyleSheet.hairlineWidth, borderTopColor: colors.borderLight },
          pressed && { backgroundColor: c.here ? tone.fill : colors.surfaceL3 },
        ]}
      >
        <MentionAvatar role={role} name={c.name} size={24} presence={presenceFromAvailability(c.availabilityStatus)} />
        <View style={styles.fill}>
          <View style={styles.nameRow}>
            <Text numberOfLines={1} weight="500" style={[styles.shrink, { color: tagColor }]}>
              {`@${c.name}`}
            </Text>
            {c.isGuest ? (
              <View style={[styles.guestBadge, { backgroundColor: colors.statusErrorBg, borderColor: colors.statusError }]}>
                <Text style={[styles.badgeText, { color: colors.statusErrorText }]}>Guest</Text>
              </View>
            ) : null}
          </View>
          {subtitle ? (
            <Text variant="caption" tone="tertiary" numberOfLines={1}>
              {subtitle}
            </Text>
          ) : null}
        </View>
        {c.here ? (
          <View style={styles.metaRow}>
            {c.isLead ? (
              <View style={[styles.leadBadge, { backgroundColor: colors.statusWarningBg, borderColor: colors.statusWarning }]}>
                <Text style={[styles.badgeText, { color: colors.statusWarningText }]}>Lead</Text>
              </View>
            ) : null}
            {c.kind === "agent" && c.mode ? (
              <View style={[styles.modeBadge, { backgroundColor: colors.surfaceL2, borderColor: colors.borderDefault }]}>
                <Text style={[styles.badgeText, { color: colors.textSecondary }]}>{modeBadgeLabel(c.mode)}</Text>
              </View>
            ) : null}
          </View>
        ) : (
          <View style={[styles.addPill, { backgroundColor: warm.sun }]}>
            <Text style={[styles.addPillText, { color: warm.sunInk }]}>+ Add</Text>
          </View>
        )}
      </Pressable>
    );
  };

  return (
    <Animated.View
      entering={entering}
      testID="mention-typeahead"
      accessibilityRole="menu"
      style={{
        borderRadius: radius.md,
        borderWidth: StyleSheet.hairlineWidth,
        borderColor: colors.borderDefault,
        backgroundColor: colors.surface,
        overflow: "hidden",
      }}
    >
      {items.length > 0 ? (
        <ScrollView testID="mention-list-scroll" keyboardShouldPersistTaps="always" nestedScrollEnabled style={styles.scroll}>
          {inGroup.length > 0 ? (
            <View testID="mention-group-in">
              <View style={[styles.sectionHead, { paddingHorizontal: spacing.md }]}>
                <Text style={[styles.sectionTitle, { color: colors.textTertiary }]}>IN THIS GROUP</Text>
              </View>
              {inGroup.map(renderRow)}
            </View>
          ) : null}
          {canAdd.length > 0 ? (
            <View
              testID="mention-group-add"
              style={inGroup.length > 0 ? { borderTopWidth: StyleSheet.hairlineWidth, borderTopColor: colors.borderDefault } : undefined}
            >
              <View style={[styles.sectionHead, { paddingHorizontal: spacing.md }]}>
                <Text style={[styles.sectionTitle, { color: colors.textTertiary }]}>ADD TO GROUP</Text>
                <Text style={[styles.sectionHint, { color: colors.textTertiary }]}>1-tap add</Text>
              </View>
              {canAdd.map(renderRow)}
            </View>
          ) : null}
        </ScrollView>
      ) : null}
      {hasFooter ? (
        <View
          testID="mention-list-footer"
          style={items.length > 0 ? { borderTopWidth: StyleSheet.hairlineWidth, borderTopColor: colors.borderDefault } : undefined}
        >
          {onNewBot ? (
            <Pressable
              testID="mobile-mention-new-bot-btn"
              onPress={onNewBot}
              accessibilityRole="menuitem"
              accessibilityLabel="New bot"
              style={({ pressed }) => [
                styles.row,
                { gap: spacing.sm + 2, paddingHorizontal: spacing.md, minHeight: 44 },
                pressed && { backgroundColor: colors.surfaceRaised },
              ]}
            >
              <Icon name="add-circle-outline" size={20} color={colors.accent} />
              <Text tone="accent" weight="600">
                + New bot
              </Text>
            </Pressable>
          ) : null}
          {onInviteOutside ? (
            <Pressable
              onPress={onInviteOutside}
              accessibilityRole="menuitem"
              accessibilityLabel="Invite someone outside"
              style={({ pressed }) => [
                styles.row,
                { gap: spacing.md, paddingHorizontal: spacing.md, minHeight: 44 },
                onNewBot && { borderTopWidth: StyleSheet.hairlineWidth, borderTopColor: colors.borderLight },
                pressed && { backgroundColor: colors.surfaceRaised },
              ]}
            >
              <Icon name="add" size={20} color={colors.accent} />
              <Text tone="accent">Invite someone outside…</Text>
            </Pressable>
          ) : null}
        </View>
      ) : null}
    </Animated.View>
  );
}

const styles = StyleSheet.create({
  scroll: { maxHeight: MAX_LIST_HEIGHT },
  row: { flexDirection: "row", alignItems: "center", paddingVertical: 6 },
  nameRow: { flexDirection: "row", alignItems: "center", gap: 6 },
  metaRow: { flexDirection: "row", alignItems: "center", gap: 4 },
  fill: { flex: 1, minWidth: 0 },
  shrink: { flexShrink: 1 },
  sectionHead: { flexDirection: "row", alignItems: "center", justifyContent: "space-between", paddingTop: 8, paddingBottom: 4 },
  sectionTitle: { fontSize: 11, lineHeight: 14, fontWeight: "600", letterSpacing: 0.4 },
  sectionHint: { fontSize: 11, lineHeight: 14, fontWeight: "500" },
  modeBadge: { paddingHorizontal: 8, paddingVertical: 3, borderRadius: 999, borderWidth: StyleSheet.hairlineWidth },
  leadBadge: { paddingHorizontal: 8, paddingVertical: 3, borderRadius: 999, borderWidth: StyleSheet.hairlineWidth },
  guestBadge: { paddingHorizontal: 6, paddingVertical: 1.5, borderRadius: 999, borderWidth: StyleSheet.hairlineWidth },
  badgeText: { fontSize: 11, lineHeight: 13, fontWeight: "600" },
  addPill: { paddingHorizontal: 10, paddingVertical: 5, borderRadius: 999 },
  addPillText: { fontSize: 12, lineHeight: 14, fontWeight: "700" },
});
