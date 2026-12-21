import { ActivityIndicator, Pressable, StyleSheet, View } from "react-native";
import { minTap, useTheme } from "@/theme";
import { Icon, type IconName } from "./Icon";
import { Text } from "./Text";

/** `yes`: the sun, for Yes and a primary approval only (warm.ts). */
export type ButtonVariant = "primary" | "secondary" | "plain" | "destructive" | "yes";

export interface ButtonProps {
  label: string;
  onPress: () => void;
  /** As the finger lands, before a text field it takes the focus from hears of it. */
  onPressIn?: () => void;
  variant?: ButtonVariant;
  icon?: IconName;
  disabled?: boolean;
  /** Shows a spinner and takes no taps. */
  loading?: boolean;
  /** As wide as its container. */
  block?: boolean;
  accessibilityLabel?: string;
}

export function Button({
  label,
  onPress,
  onPressIn,
  variant = "primary",
  icon,
  disabled = false,
  loading = false,
  block = false,
  accessibilityLabel,
}: ButtonProps) {
  const { colors, radius, spacing, warm } = useTheme();
  // Shadowless pills: primary is the one loud action (the brand trio), secondary the resting control fill, yes the sun.
  const fill =
    variant === "yes" ? warm.sun : variant === "primary" ? colors.brand : variant === "plain" ? "transparent" : colors.controlFill;
  const pressedFill =
    variant === "yes"
      ? warm.sunPressed
      : variant === "primary"
        ? colors.brandPressed
        : variant === "plain"
          ? colors.controlFill
          : colors.surfaceL4;
  const inactive = disabled || loading;
  const toneColor =
    variant === "yes"
      ? warm.sunInk
      : { primary: colors.onBrand, secondary: colors.text, plain: colors.text, destructive: colors.statusErrorText }[variant];
  return (
    <Pressable
      onPress={onPress}
      onPressIn={onPressIn}
      disabled={inactive}
      accessibilityRole="button"
      accessibilityLabel={accessibilityLabel ?? label}
      accessibilityState={{ disabled: inactive, busy: loading }}
      style={({ pressed }) => [
        styles.base,
        {
          backgroundColor: pressed && !inactive ? pressedFill : fill,
          borderRadius: radius.pill,
          paddingHorizontal: spacing.xl,
          paddingVertical: spacing.sm,
          gap: spacing.sm,
        },
        block && styles.block,
        inactive && { opacity: 0.5 },
      ]}
    >
      {loading ? (
        <ActivityIndicator color={toneColor} />
      ) : (
        <View style={[styles.row, { gap: spacing.sm }]}>
          {icon && <Icon name={icon} size={18} color={toneColor} />}
          <Text variant="headline" align="center" style={[styles.label, { color: toneColor }]}>
            {label}
          </Text>
        </View>
      )}
    </Pressable>
  );
}

const styles = StyleSheet.create({
  base: { minHeight: minTap, alignItems: "center", justifyContent: "center" },
  block: { alignSelf: "stretch" },
  row: { flexDirection: "row", alignItems: "center" },
  // A label too long for one line wraps inside the pill instead of running out of it.
  label: { flexShrink: 1 },
});
