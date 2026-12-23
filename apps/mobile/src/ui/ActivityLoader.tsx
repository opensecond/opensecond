import { useEffect } from "react";
import { StyleSheet, View, type StyleProp, type ViewStyle } from "react-native";
import Animated, {
  Easing,
  cancelAnimation,
  useAnimatedStyle,
  useReducedMotion,
  useSharedValue,
  withDelay,
  withRepeat,
  withSequence,
  withTiming,
} from "react-native-reanimated";
import { MOTION, useTheme } from "@/theme";
import { Text } from "./Text";

export type ActivityLoaderSize = "sm" | "md";
export type ActivityLoaderTone = "ember" | "accent";

export interface ActivityPalette {
  core: string;
  highlight: string;
  facet: string;
  halo: string;
}

const DOT_PX: Record<ActivityLoaderSize, number> = {
  sm: 4,
  md: 6,
};

const EMBER_PALETTES: Readonly<Record<string, { dark: ActivityPalette; light: ActivityPalette }>> = {
  ember: {
    dark: { core: "#B0ACA6", highlight: "#F5F2EC", facet: "#94908A", halo: "transparent" },
    light: { core: "#645B50", highlight: "#1B1712", facet: "#706659", halo: "transparent" },
  },
  amber: {
    dark: { core: "#F5A623", highlight: "#FFF0B3", facet: "#FBBF24", halo: "rgba(245, 166, 35, 0.24)" },
    light: { core: "#C97510", highlight: "#FFD166", facet: "#E8922D", halo: "rgba(224, 138, 30, 0.18)" },
  },
  coral: {
    dark: { core: "#F47267", highlight: "#FFD4CC", facet: "#FB8B80", halo: "rgba(244, 114, 103, 0.24)" },
    light: { core: "#D64541", highlight: "#FFA69E", facet: "#EC645B", halo: "rgba(232, 85, 80, 0.18)" },
  },
  blue: {
    dark: { core: "#7CC4F8", highlight: "#DBEAFE", facet: "#93C5FD", halo: "rgba(96, 165, 250, 0.24)" },
    light: { core: "#2F7FCB", highlight: "#93C5FD", facet: "#3B82F6", halo: "rgba(59, 130, 246, 0.18)" },
  },
};

function isColorLiteral(value: string): boolean {
  const trimmed = value.trim();
  return (
    trimmed.startsWith("#") ||
    trimmed.startsWith("rgb(") ||
    trimmed.startsWith("rgba(") ||
    trimmed.startsWith("hsl(") ||
    trimmed.startsWith("hsla(")
  );
}

/** Resolves a symbolic tint or literal color into concrete palette values. */
export function resolveActivityPalette(
  tint: string | null | undefined,
  scheme: "light" | "dark",
  fallbackAccent = "#645B50",
  tone: ActivityLoaderTone = "ember",
): ActivityPalette {
  const clean = tint?.trim() ?? "";
  if (tone === "accent" || (clean !== "" && isColorLiteral(clean))) {
    const base =
      clean !== "" && isColorLiteral(clean)
        ? clean
        : isColorLiteral(fallbackAccent)
          ? fallbackAccent.trim()
          : EMBER_PALETTES.ember![scheme].core;
    return {
      core: base,
      highlight: base,
      facet: base,
      halo: "transparent",
    };
  }
  const entry = EMBER_PALETTES[clean.toLowerCase()] ?? EMBER_PALETTES.ember!;
  return scheme === "light" ? entry.light : entry.dark;
}

const STATIC_OPACITIES = [0.4, 0.7, 1] as const;

function ActivityDot({ index, size, color, reduced }: { index: number; size: number; color: string; reduced: boolean }) {
  const wave = useSharedValue(0);
  useEffect(() => {
    if (reduced || typeof withRepeat !== "function") {
      if (typeof cancelAnimation === "function") cancelAnimation(wave);
      wave.value = 0;
      return;
    }
    const quarter = Math.round(MOTION.ambientTyping / 4);
    wave.value = withDelay(
      index * 140,
      withRepeat(
        withSequence(
          withTiming(1, { duration: quarter, easing: Easing.inOut(Easing.sin) }),
          withTiming(0, { duration: quarter, easing: Easing.inOut(Easing.sin) }),
          withTiming(0, { duration: quarter * 2 }),
        ),
        -1,
        false,
      ),
    );
    return () => {
      if (typeof cancelAnimation === "function") cancelAnimation(wave);
    };
  }, [index, reduced, wave]);

  const animStyle = useAnimatedStyle(() => {
    if (reduced) {
      return { opacity: STATIC_OPACITIES[index] ?? 0.7 };
    }
    return {
      opacity: 0.35 + wave.value * 0.6,
      transform: [{ translateY: -wave.value * 2.5 }],
    };
  }, [reduced, index]);

  return <Animated.View style={[{ width: size, height: size, borderRadius: size / 2, backgroundColor: color }, animStyle]} />;
}

export interface ActivityGlyphProps {
  size?: ActivityLoaderSize | number;
  tone?: ActivityLoaderTone;
  tint?: string | null;
  accentColor?: string;
  reducedMotion?: boolean;
  testID?: string;
}

/** Quiet 3-dot wave glyph (1200ms wave, 140ms stagger, -2.5px rise; static 0.4/0.7/1.0 under Reduce Motion). */
export function ActivityGlyph({ size = "md", tone = "ember", tint, accentColor, reducedMotion: reducedProp, testID }: ActivityGlyphProps) {
  const { colors, scheme } = useTheme();
  const systemReduced = useReducedMotion();
  const reduced = reducedProp ?? systemReduced;
  const palette = resolveActivityPalette(tint, scheme, accentColor ?? colors.textSecondary, tone);
  const dotSize = typeof size === "number" ? Math.max(3, Math.round(size * 0.34)) : DOT_PX[size];

  return (
    <View testID={testID} accessibilityElementsHidden importantForAccessibility="no-hide-descendants" style={styles.glyphRow}>
      {[0, 1, 2].map((idx) => (
        <ActivityDot key={idx} index={idx} size={dotSize} color={palette.core} reduced={reduced} />
      ))}
    </View>
  );
}

export interface ActivityLoaderProps {
  label?: string;
  elapsed?: string | null;
  size?: ActivityLoaderSize;
  tone?: ActivityLoaderTone;
  tint?: string | null;
  accentColor?: string;
  reducedMotion?: boolean;
  accessible?: boolean;
  accessibilityLabel?: string;
  style?: StyleProp<ViewStyle>;
  testID?: string;
}

/** Calm 3-dot activity indicator with static secondary text (no shimmer) and tabular elapsed time. */
export function ActivityLoader({
  label,
  elapsed,
  size = "md",
  tone = "ember",
  tint,
  accentColor,
  reducedMotion: reducedProp,
  accessible = true,
  accessibilityLabel,
  style,
  testID,
}: ActivityLoaderProps) {
  const { spacing } = useTheme();
  const systemReduced = useReducedMotion();
  const reduced = reducedProp ?? systemReduced;
  const textVariant = size === "sm" ? "caption" : "callout";
  const rowGap = size === "sm" ? spacing.xs + 2 : spacing.sm;
  const spoken = accessibilityLabel ?? ([label, elapsed].filter(Boolean).join(", ") || "Working");

  return (
    <View
      testID={testID ?? "activity-loader"}
      accessible={accessible}
      accessibilityLiveRegion="polite"
      accessibilityLabel={spoken}
      style={[styles.row, { gap: rowGap }, style]}
    >
      <ActivityGlyph size={size} tone={tone} tint={tint} accentColor={accentColor} reducedMotion={reduced} />
      {label ? (
        <Text variant={textVariant} tone="secondary" weight="500" numberOfLines={1} style={styles.label}>
          {label}
        </Text>
      ) : null}
      {elapsed ? (
        <Text variant="caption" tone="tertiary" style={styles.timer}>
          {elapsed}
        </Text>
      ) : null}
    </View>
  );
}

const styles = StyleSheet.create({
  row: { flexDirection: "row", alignItems: "center", minWidth: 0 },
  glyphRow: { flexDirection: "row", alignItems: "center", gap: 3, flexShrink: 0 },
  label: { flexShrink: 1, minWidth: 0 },
  timer: { fontVariant: ["tabular-nums"], flexShrink: 0 },
});
