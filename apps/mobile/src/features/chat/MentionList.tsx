import { Pressable, StyleSheet, View } from "react-native";
import { useTheme } from "@/theme";
import { Icon, Text } from "@/ui";
import type { MentionCandidate } from "./mentions";

/**
 * The `@` typeahead above the message box: the Scope's Agents and people first, then the Space's other Agents (picking one
 * asks to add it), and in a Thread, `Invite someone outside…`.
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
  const { colors, radius, spacing } = useTheme();
  if (items.length === 0 && !onInviteOutside) return null;
  const firstElsewhere = items.findIndex((c) => !c.here);
  return (
    <View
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
      {items.slice(0, 6).map((c, i) => (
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
              pressed && { backgroundColor: colors.surfaceRaised },
            ]}
          >
            <Icon
              name={c.kind === "agent" ? "person-circle-outline" : "person-outline"}
              size={22}
              color={c.here ? colors.accent : colors.textTertiary}
              weight={c.kind === "agent" ? "duotone" : "regular"}
            />
            <Text numberOfLines={1} style={styles.shrink}>
              {c.name}
            </Text>
            <Text variant="footnote" tone="tertiary" numberOfLines={1} style={styles.fill}>
              {`@${c.handle}`}
            </Text>
          </Pressable>
        </View>
      ))}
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
    </View>
  );
}

const styles = StyleSheet.create({
  row: { flexDirection: "row", alignItems: "center" },
  fill: { flex: 1 },
  shrink: { flexShrink: 1 },
});
