import type { ReactNode } from "react";
import { Pressable, StyleSheet, View } from "react-native";
import { useTheme } from "@/theme";
import { GlassPill } from "./GlassPill";
import { Icon, type IconName } from "./Icon";

export interface GlassCircleProps {
  /** Its glyph (or `children`, a face or a picture, instead). */
  icon?: IconName;
  children?: ReactNode;
  /** What it does, read out (it has no words of its own). */
  label: string;
  onPress?: () => void;
  /** A sun dot at its corner: something behind it waits on you. */
  dot?: boolean;
  /** Its width and height (44 at a bar's edge, 54 in the dock). */
  size?: number;
  testID?: string;
}

/**
 * A floating glass circle at the edge of the screen, as iOS 26 draws its own: back, a menu, new chat, Apps in the dock.
 * A 44pt (or bigger) target, its glyph in ink, and a sun dot at its corner while something behind it waits on you.
 */
export function GlassCircle({ icon, children, label, onPress, dot = false, size, testID }: GlassCircleProps) {
  const { colors, warm } = useTheme();
  const side = size ?? warm.circle;
  return (
    <View style={{ width: side, height: side }}>
      <GlassPill interactive style={{ width: side, height: side }}>
        <Pressable
          testID={testID}
          onPress={onPress}
          hitSlop={4}
          accessibilityRole="button"
          accessibilityLabel={dot ? `${label}, something waits on you` : label}
          style={styles.fill}
        >
          {children ?? (icon ? <Icon name={icon} size={side > 48 ? 22 : 20} color={colors.text} /> : null)}
        </Pressable>
      </GlassPill>
      {dot ? (
        <View
          testID={testID ? `${testID}-dot` : undefined}
          pointerEvents="none"
          style={[styles.dot, { backgroundColor: warm.sun, borderColor: colors.background }]}
        />
      ) : null}
    </View>
  );
}

const styles = StyleSheet.create({
  fill: { flex: 1, alignItems: "center", justifyContent: "center" },
  dot: { position: "absolute", right: 7, top: 7, width: 9, height: 9, borderRadius: 5, borderWidth: 1.5 },
});
