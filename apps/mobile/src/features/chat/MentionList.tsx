import { Pressable, StyleSheet, View } from "react-native";
import Animated, { FadeIn, useReducedMotion } from "react-native-reanimated";
import { MOTION, useTheme } from "@/theme";
import { Icon, MENTION_CHIP_PALETTE, MentionAvatar, Text, castRoleFor, type MentionChipRole } from "@/ui";
import type { MentionCandidate } from "./mentions";

/**
 * The `@` typeahead above the message box: the Scope's Agents and people first, then the Space's other Agents (picking one
 * asks to add it), and in a Thread, `Invite someone outside…`. Uses Eclipse-Cut cast avatars / human monograms and a
 * calm 140ms fade-in.
 */
export function MentionList({
  items,
  onPick,
  onInviteOutside,
}: {
  items: readonly MentionCandidate[];
  onPick: (candidate: MentionCandidate) => void;
  onInviteOutside?: () => void;
}) {
  const theme = useTheme();
  const { colors, radius, spacing } = theme;
  const scheme: "light" | "dark" = theme.scheme === "dark" ? "dark" : "light";
  const reduced = useReducedMotion();

  if (items.length === 0 && !onInviteOutside) return null;
  const firstElsewhere = items.findIndex((c) => !c.here);
  const entering = !reduced && typeof FadeIn?.duration === "function" ? FadeIn.duration(MOTION.fast) : undefined;

  return (
    <Animated.View
      entering={entering}
      testID="mention-typeahead"
      accessibilityRole="menu"
      style={{
        borderRadius: radius.md,
        borderWidth: StyleSheet.hairlineWidth,
        borderColor: colors.border,
        backgroundColor: colors.surface,
        overflow: "hidden",
      }}
    >
      {items.slice(0, 6).map((c, i) => {
        const role: MentionChipRole = c.kind === "person" ? "human" : castRoleFor({ id: c.id, name: c.name });
        const tone = scheme === "dark" ? MENTION_CHIP_PALETTE[role].dark : MENTION_CHIP_PALETTE[role].light;
        return (
          <View key={`${c.kind}:${c.id}`}>
            {i === firstElsewhere && i > 0 ? (
              <Text variant="caption" tone="tertiary" style={{ paddingHorizontal: spacing.md, paddingTop: spacing.sm }}>
                Not in this channel
              </Text>
            ) : null}
            <Pressable
              onPress={() => onPick(c)}
              accessibilityRole="menuitem"
              accessibilityLabel={c.here ? `Mention ${c.name}` : `Add ${c.name} and mention them`}
              style={({ pressed }) => [
                styles.row,
                { gap: spacing.md, paddingHorizontal: spacing.md, minHeight: 42 },
                i > 0 && i !== firstElsewhere && { borderTopWidth: StyleSheet.hairlineWidth, borderTopColor: colors.border },
                pressed && { backgroundColor: tone.fill },
              ]}
            >
              <MentionAvatar role={role} name={c.name} size={20} />
              <Text numberOfLines={1} style={styles.shrink}>
                {c.name}
              </Text>
              <Text variant="footnote" tone="tertiary" numberOfLines={1} style={styles.fill}>
                {`@${c.handle}`}
              </Text>
            </Pressable>
          </View>
        );
      })}
      {onInviteOutside ? (
        <Pressable
          onPress={onInviteOutside}
          accessibilityRole="menuitem"
          accessibilityLabel="Invite someone outside"
          style={({ pressed }) => [
            styles.row,
            { gap: spacing.md, paddingHorizontal: spacing.md, minHeight: 42 },
            items.length > 0 && { borderTopWidth: StyleSheet.hairlineWidth, borderTopColor: colors.border },
            pressed && { backgroundColor: colors.surfaceRaised },
          ]}
        >
          <Icon name="add" size={20} color={colors.accent} />
          <Text tone="accent">Invite someone outside…</Text>
        </Pressable>
      ) : null}
    </Animated.View>
  );
}

const styles = StyleSheet.create({
  row: { flexDirection: "row", alignItems: "center" },
  fill: { flex: 1 },
  shrink: { flexShrink: 1 },
});
