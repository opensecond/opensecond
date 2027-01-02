import { ActivityIndicator, Pressable, StyleSheet, View } from "react-native";
import { useTheme } from "@/theme";
import { Icon, type IconName } from "./Icon";
import { Text } from "./Text";

export interface PillButtonProps {
  label: string;
  onPress: () => void;
  variant?: "sun" | "outline";
  icon?: IconName;
  disabled?: boolean;
  loading?: boolean;
  height?: number;
  accessibilityLabel?: string;
  testID?: string;
}

/**
 * A full-width pill of the warm look, 52pt and fully round: `sun` is the primary warm highlight,
 * `outline` is the secondary action on the card's own fill with a hairline border.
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
}: PillButtonProps) {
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

const styles = StyleSheet.create({
  pill: {
    alignSelf: "stretch",
    borderRadius: 999,
    borderWidth: 1,
    alignItems: "center",
    justifyContent: "center",
    paddingHorizontal: 18,
  },
  pillRow: { flexDirection: "row", alignItems: "center", gap: 8 },
  pillLabel: { fontWeight: "600", letterSpacing: -0.3 },
});
