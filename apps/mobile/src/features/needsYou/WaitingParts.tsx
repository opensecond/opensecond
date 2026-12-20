import { ActivityIndicator, Pressable, StyleSheet, View } from "react-native";
import { useTheme } from "@/theme";
import { Icon, TeammateAvatar, Text, type IconName } from "@/ui";
import { visibleDotWindow } from "./deckLayout";
import type { NeedsItem } from "./model";
import { askerOf, nextCardLines } from "./waiting";

/** How far the asker's face rises above the front card, and how big it is: its lower part tucks under the card's edge. */
export const PEEK_RISE = 100;
export const PEEK_FACE = 130;

/** The compact row of the next card, peeking under the front one. */
export const NEXT_ROW_HEIGHT = 78;

/**
 * A full-width pill of the warm look, 52pt and fully round: `sun` is the yes (#FFB84D, ink text), `outline` the
 * secondary (the card's own fill and a hairline).
 */
export function PillButton({
  label,
  onPress,
  variant = "sun",
  icon,
  disabled = false,
  loading = false,
  height = 52,
  accessibilityLabel,
  testID,
}: {
  label: string;
  onPress: () => void;
  variant?: "sun" | "outline";
  icon?: IconName;
  disabled?: boolean;
  loading?: boolean;
  height?: number;
  accessibilityLabel?: string;
  testID?: string;
}) {
  const { colors, warm } = useTheme();
  const sun = variant === "sun";
  const ink = sun ? warm.sunInk : colors.text;
  const inactive = disabled || loading;
  return (
    <Pressable
      testID={testID}
      onPress={onPress}
      disabled={inactive}
      accessibilityRole="button"
      accessibilityLabel={accessibilityLabel ?? label}
      accessibilityState={{ disabled: inactive, busy: loading }}
      style={({ pressed }) => [
        styles.pill,
        {
          height,
          backgroundColor: sun ? (pressed ? warm.sunPressed : warm.sun) : pressed ? colors.surfaceL3 : colors.surfaceL2,
          borderColor: sun ? "transparent" : colors.borderHeavy,
          opacity: inactive ? 0.5 : 1,
        },
      ]}
    >
      {loading ? (
        <ActivityIndicator color={ink} />
      ) : (
        <View style={styles.pillRow}>
          {icon ? <Icon name={icon} size={18} color={ink} /> : null}
          <Text numberOfLines={1} style={[styles.pillLabel, { color: ink, fontSize: height >= 54 ? 17 : 15.5 }]}>
            {label}
          </Text>
        </View>
      )}
    </Pressable>
  );
}

/** A quiet text action under a card's yes ("Not now", "Full details ›"): 44pt tall, ink or muted, no fill. */
export function TextAction({
  label,
  onPress,
  muted = false,
  chevron = false,
  disabled = false,
  small = false,
  expanded,
  accessibilityLabel,
  testID,
}: {
  label: string;
  onPress: () => void;
  muted?: boolean;
  chevron?: boolean;
  disabled?: boolean;
  small?: boolean;
  expanded?: boolean;
  accessibilityLabel?: string;
  testID?: string;
}) {
  const { colors } = useTheme();
  const tint = muted ? colors.textSecondary : colors.text;
  return (
    <Pressable
      testID={testID}
      onPress={onPress}
      disabled={disabled}
      hitSlop={4}
      accessibilityRole="button"
      accessibilityLabel={accessibilityLabel ?? label}
      accessibilityState={{ disabled, ...(expanded !== undefined ? { expanded } : {}) }}
      style={({ pressed }) => [styles.textAction, { opacity: disabled ? 0.45 : pressed ? 0.6 : 1 }]}
    >
      <Text numberOfLines={1} style={[small ? styles.smallActionLabel : styles.actionLabel, { color: tint }]}>
        {label}
      </Text>
      {chevron ? <Icon name="chevron-forward" size={16} color={colors.textTertiary} /> : null}
    </Pressable>
  );
}

/**
 * The next card, peeking under the front one as a compact row: the asker's face, its question and why it waits, a
 * chevron. A tap brings it to the front (as a swipe up does).
 */
export function NextCardRow({ item, agentName, onPress }: { item: NeedsItem; agentName: string; onPress: () => void }) {
  const { colors, warm } = useTheme();
  const asker = askerOf(item, agentName);
  const { title, subtitle } = nextCardLines(item);
  return (
    <Pressable
      testID={`deck-next-${item.itemKey}`}
      onPress={onPress}
      accessibilityRole="button"
      accessibilityLabel={`Next: ${title}`}
      accessibilityHint="Brings it to the front"
      style={({ pressed }) => [
        styles.nextRow,
        {
          borderRadius: warm.cardRadius,
          backgroundColor: pressed ? colors.surfaceL3 : colors.surfaceL2,
          borderColor: colors.borderDefault,
        },
      ]}
    >
      <TeammateAvatar role={asker.role} name={asker.name} size={48} />
      <View style={styles.nextText}>
        <Text numberOfLines={1} style={[styles.nextTitle, { color: colors.text }]}>
          {title}
        </Text>
        <Text numberOfLines={1} style={[styles.nextSub, { color: colors.textSecondary }]}>
          {subtitle}
        </Text>
      </View>
      <Icon name="chevron-forward" size={16} color={colors.textTertiary} />
    </Pressable>
  );
}

/** Where you are in the deck, as dots under it: the card in front is a sun capsule, the rest small hairline dots. */
export function DeckPageDots({ currentIndex, total }: { currentIndex: number; total: number }) {
  const { colors, warm } = useTheme();
  if (total <= 1) return null;
  const win = visibleDotWindow(currentIndex, total, 7);
  const count = win.end - win.start;
  return (
    <View
      testID="deck-page-dots"
      accessible
      accessibilityRole="image"
      accessibilityLabel={`${win.start + win.activeOffset + 1} of ${total}`}
      pointerEvents="none"
      style={styles.dots}
    >
      {Array.from({ length: count }, (_, idx) => (
        <View
          key={win.start + idx}
          style={[
            styles.dot,
            idx === win.activeOffset ? { width: 20, backgroundColor: warm.sun } : { backgroundColor: colors.borderHeavy },
          ]}
        />
      ))}
    </View>
  );
}

const styles = StyleSheet.create({
  pill: { alignSelf: "stretch", borderRadius: 999, borderWidth: 1, alignItems: "center", justifyContent: "center", paddingHorizontal: 18 },
  pillRow: { flexDirection: "row", alignItems: "center", gap: 8 },
  pillLabel: { fontWeight: "600", letterSpacing: -0.3 },
  textAction: { minHeight: 44, flexDirection: "row", alignItems: "center", gap: 4, paddingHorizontal: 4 },
  actionLabel: { fontSize: 15.5, fontWeight: "500", letterSpacing: -0.17 },
  smallActionLabel: { fontSize: 13.5, fontWeight: "500" },
  nextRow: { height: NEXT_ROW_HEIGHT, flexDirection: "row", alignItems: "center", gap: 12, paddingHorizontal: 14, borderWidth: 1 },
  nextText: { flex: 1, minWidth: 0, gap: 1 },
  nextTitle: { fontSize: 16, fontWeight: "600", letterSpacing: -0.32 },
  nextSub: { fontSize: 14 },
  dots: { flexDirection: "row", justifyContent: "center", alignItems: "center", gap: 6 },
  dot: { width: 7, height: 7, borderRadius: 4 },
});
