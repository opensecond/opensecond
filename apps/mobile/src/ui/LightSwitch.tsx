import * as Haptics from "expo-haptics";
import { Pressable, StyleSheet, View } from "react-native";
import { inBackground } from "@/log";
import { useTheme } from "@/theme";
import { Icon } from "./Icon";

export interface LightSwitchProps {
  /** Pick Morning (`light`) or Evening (`dark`). */
  onPick: (light: "light" | "dark") => void;
  /** Smaller, inline in a settings row. */
  compact?: boolean;
  testID?: string;
}

/**
 * The sun-and-moon switch: a small capsule with the sun and the moon, the one showing now in a sun-filled circle. A tap
 * on either picks that light; it is a radio pair to a screen reader.
 */
export function LightSwitch({ onPick, compact = false, testID }: LightSwitchProps) {
  const { colors, scheme, warm } = useTheme();
  const knob = compact ? 26 : 30;
  const options = [
    { light: "light" as const, icon: "sunny-outline" as const, label: "Morning" },
    { light: "dark" as const, icon: "moon-outline" as const, label: "Evening" },
  ];
  return (
    <View
      testID={testID}
      accessibilityRole="radiogroup"
      style={[styles.wrap, { padding: 3, gap: 2, backgroundColor: warm.glassSolid, borderColor: warm.glassEdge }]}
    >
      {options.map((o) => {
        const on = scheme === o.light;
        return (
          <Pressable
            key={o.light}
            testID={testID ? `${testID}-${o.light === "light" ? "morning" : "evening"}` : undefined}
            onPress={() => {
              if (on) return;
              inBackground(Haptics.selectionAsync(), "Light switch");
              onPick(o.light);
            }}
            hitSlop={6}
            accessibilityRole="radio"
            accessibilityState={{ checked: on }}
            accessibilityLabel={o.label}
            style={[styles.knob, { width: knob, height: knob, borderRadius: knob / 2, backgroundColor: on ? warm.sun : "transparent" }]}
          >
            <Icon name={o.icon} size={compact ? 14 : 16} color={on ? warm.sunInk : colors.textSecondary} />
          </Pressable>
        );
      })}
    </View>
  );
}

const styles = StyleSheet.create({
  wrap: { flexDirection: "row", alignItems: "center", borderRadius: 999, borderWidth: StyleSheet.hairlineWidth },
  knob: { alignItems: "center", justifyContent: "center" },
});
