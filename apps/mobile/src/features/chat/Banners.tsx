import { Pressable, StyleSheet, View } from "react-native";
import { minTap, useTheme } from "@/theme";
import { Button, Icon, Text, type IconName } from "@/ui";

/** A quiet card over the page: an icon, a title and a line, and what to do about it. */
export function Banner({
  icon,
  color,
  title,
  detail,
  action,
}: {
  icon: IconName;
  color: string;
  title: string;
  detail?: string;
  action?: React.ReactNode;
}) {
  const { colors, radius, spacing } = useTheme();
  return (
    <View
      style={[
        styles.row,
        { gap: spacing.md, padding: spacing.md, borderRadius: radius.lg, backgroundColor: colors.surface, borderColor: colors.border },
      ]}
    >
      <Icon name={icon} color={color} weight="duotone" />
      <View style={styles.fill}>
        <Text variant="callout" weight="600">
          {title}
        </Text>
        {detail ? (
          <Text variant="footnote" tone="secondary">
            {detail}
          </Text>
        ) : null}
      </View>
      {action}
    </View>
  );
}

/** Paused: said where you type, with the one button that undoes it. */
export function PausedBanner({ onResume, resuming }: { onResume: () => void; resuming: boolean }) {
  const { colors } = useTheme();
  return (
    <Banner
      icon="pause-circle"
      color={colors.textSecondary}
      title="OpenSecond is paused"
      detail="It wakes for nothing until you resume it. It still answers you here."
      action={<Button label="Resume" onPress={onResume} loading={resuming} />}
    />
  );
}

/**
 * OpenSecond handed you the browser: one tap opens it, where you do the step and hands it back; the × gives it back from
 * here, for a handoff you don't want or that has gone stale.
 */
export function HandoffBanner({
  line,
  onOpen,
  onDismiss,
  dismissing = false,
}: {
  line: string;
  onOpen: () => void;
  onDismiss: () => void;
  dismissing?: boolean;
}) {
  const { colors, radius, spacing } = useTheme();
  return (
    <View
      testID="handoff-banner"
      style={[styles.row, { borderRadius: radius.lg, backgroundColor: colors.surface, borderColor: colors.needsYou }]}
    >
      <Pressable
        testID="handoff-open"
        onPress={onOpen}
        accessibilityRole="button"
        accessibilityLabel={`${line}. Opens the browser`}
        style={({ pressed }) => [
          styles.open,
          { gap: spacing.md, paddingVertical: spacing.md, paddingLeft: spacing.md, opacity: pressed ? 0.8 : 1 },
        ]}
      >
        <Icon name="hand-left" color={colors.needsYou} weight="duotone" />
        <Text variant="callout" weight="600" numberOfLines={2} style={styles.fill}>
          {line}
        </Text>
        <Icon name="chevron-forward" size={16} color={colors.textTertiary} />
      </Pressable>
      <Pressable
        testID="handoff-dismiss"
        onPress={onDismiss}
        disabled={dismissing}
        accessibilityRole="button"
        accessibilityLabel="Dismiss: gives the browser back"
        accessibilityState={{ disabled: dismissing, busy: dismissing }}
        style={({ pressed }) => [styles.dismiss, { opacity: dismissing ? 0.4 : pressed ? 0.6 : 1 }]}
      >
        <Icon name="close" size={18} color={colors.textSecondary} />
      </Pressable>
    </View>
  );
}

const styles = StyleSheet.create({
  row: { flexDirection: "row", alignItems: "center", borderWidth: StyleSheet.hairlineWidth },
  fill: { flex: 1 },
  open: { flex: 1, flexDirection: "row", alignItems: "center" },
  dismiss: { width: minTap, height: minTap, alignItems: "center", justifyContent: "center" },
});
