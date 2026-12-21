import type { ReactNode } from "react";
import { Pressable, StyleSheet, View } from "react-native";
import { useTheme } from "@/theme";
import { GlassPill } from "./GlassPill";
import { Icon } from "./Icon";
import { Text } from "./Text";

export interface TitleCapsuleProps {
  title: string;
  /** A face or a dot before the title. */
  leading?: ReactNode;
  /** A sun dot before the title: the page is about what waits on you ("Waiting · 3"). */
  sunDot?: boolean;
  /** A chevron after it: a tap picks something (a Space). */
  picker?: boolean;
  onPress?: () => void;
  accessibilityLabel?: string;
  testID?: string;
}

/** The title capsule of a floating top bar: a glass capsule with the page's name, a face or a sun dot before it. */
export function TitleCapsule({ title, leading, sunDot, picker, onPress, accessibilityLabel, testID }: TitleCapsuleProps) {
  const { colors, warm } = useTheme();
  const body = (
    <View style={[styles.row, { paddingLeft: leading || sunDot ? 12 : 18, paddingRight: picker ? 13 : 18 }]}>
      {sunDot ? <View style={[styles.dot, { backgroundColor: warm.sun }]} /> : null}
      {leading}
      <Text numberOfLines={1} style={[styles.title, { color: colors.text }]}>
        {title}
      </Text>
      {picker ? <Icon name="chevron-down" size={14} color={colors.text} /> : null}
    </View>
  );
  return (
    <GlassPill interactive={!!onPress} style={{ height: warm.capsule, maxWidth: 230 }}>
      {onPress ? (
        <Pressable
          testID={testID}
          onPress={onPress}
          accessibilityRole="button"
          accessibilityLabel={accessibilityLabel ?? title}
          style={styles.fill}
        >
          {body}
        </Pressable>
      ) : (
        <View testID={testID} accessible accessibilityRole="header" accessibilityLabel={accessibilityLabel ?? title} style={styles.fill}>
          {body}
        </View>
      )}
    </GlassPill>
  );
}

const styles = StyleSheet.create({
  fill: { flex: 1, justifyContent: "center" },
  row: { flexDirection: "row", alignItems: "center", gap: 7 },
  title: { flexShrink: 1, fontSize: 16, fontWeight: "600", letterSpacing: -0.29 },
  dot: { width: 8, height: 8, borderRadius: 4 },
});
