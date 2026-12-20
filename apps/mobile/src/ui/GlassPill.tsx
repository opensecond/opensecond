import { GlassView, isLiquidGlassAvailable } from "expo-glass-effect";
import type { ReactNode } from "react";
import { Platform, StyleSheet, View, type StyleProp, type ViewStyle } from "react-native";
import { useTheme } from "@/theme";
import { useReduceTransparency } from "./Glass";

export interface GlassPillProps {
  children?: ReactNode;
  style?: StyleProp<ViewStyle>;
  /** Interactive glass (it answers a press with the system's shimmer, where there is one). */
  interactive?: boolean;
  testID?: string;
}

const liquid = isLiquidGlassAvailable();

/**
 * A floating Liquid Glass pill, the dock's and the Waiting pill's surface: iOS 26's own glass tinted warm over what
 * scrolls under it; elsewhere (older iOS, Android, Reduce Transparency) the warm solid stand-in. Either way a hairline
 * edge and a soft lift hold it off the page.
 */
export function GlassPill({ children, style, interactive = false, testID }: GlassPillProps) {
  const { warm, scheme } = useTheme();
  const reduce = useReduceTransparency();
  const shape: ViewStyle = {
    borderRadius: warm.pillRadius,
    borderWidth: StyleSheet.hairlineWidth,
    borderColor: warm.glassEdge,
    shadowColor: warm.glassShadow,
    shadowOpacity: scheme === "dark" ? 0.45 : 0.14,
    shadowRadius: 18,
    shadowOffset: { width: 0, height: 8 },
    elevation: 6,
  };
  if (Platform.OS === "ios" && liquid && !reduce) {
    return (
      <GlassView
        testID={testID}
        glassEffectStyle="regular"
        isInteractive={interactive}
        tintColor={warm.glassTint}
        colorScheme={scheme}
        style={[shape, styles.clip, style]}
      >
        {children}
      </GlassView>
    );
  }
  return (
    <View testID={testID} style={[shape, { backgroundColor: warm.glassSolid }, style]}>
      {children}
    </View>
  );
}

const styles = StyleSheet.create({ clip: { overflow: "hidden" } });
