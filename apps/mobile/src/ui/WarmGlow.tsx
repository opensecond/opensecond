import { StyleSheet, View } from "react-native";
import Svg, { Defs, RadialGradient, Rect, Stop } from "react-native-svg";
import { useTheme } from "@/theme";

/**
 * The light wash at the top right of a warm page: sunrise gold in the Morning, a faint violet dusk in the Evening. It sits
 * behind everything and takes no touches.
 */
export function WarmGlow({ height = 330 }: { height?: number }) {
  const { warm } = useTheme();
  const [inner, mid] = warm.glow;
  return (
    <View testID="warm-glow" pointerEvents="none" style={[styles.glow, { height }]}>
      <Svg width="100%" height="100%">
        <Defs>
          <RadialGradient id="warm-glow" cx="78%" cy="0%" rx="120%" ry="100%" fx="78%" fy="0%">
            <Stop offset="0" stopColor={inner} />
            <Stop offset="0.42" stopColor={mid} />
            <Stop offset="0.74" stopColor={mid} stopOpacity={0} />
          </RadialGradient>
        </Defs>
        <Rect width="100%" height="100%" fill="url(#warm-glow)" />
      </Svg>
    </View>
  );
}

const styles = StyleSheet.create({ glow: { position: "absolute", top: 0, left: 0, right: 0 } });
