import { useEffect } from "react";
import { StyleSheet, View } from "react-native";
import Svg, { Circle, Path } from "react-native-svg";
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
import { useTheme } from "@/theme";
import { Icon, Text } from "@/ui";
import { helperHueColor, type HelperGlyph } from "./agentSurfaces";
import { MAIN_AGENT_ID, agentInitial, liveRowText } from "./liveAgents";

const GRID = [0, 1, 2];
/** The ground-coloured cutout around each stacked face, and how far each face tucks under the one before. */
const CUTOUT = 2;
const STACK_OVERLAP = 6;

function LiveDot({ delay, working, reduced }: { delay: number; working: boolean; reduced: boolean }) {
  const { colors } = useTheme();
  const opacity = useSharedValue(working ? 0.22 : 0.5);
  useEffect(() => {
    if (!working || reduced) {
      cancelAnimation(opacity);
      opacity.value = working ? 0.7 : 0.5;
      return;
    }
    // The desktop's 2s wave: up to 0.92 over 0.7s, back to 0.22 over 1.3s, staggered along the diagonal.
    opacity.value = withDelay(
      delay,
      withRepeat(
        withSequence(
          withTiming(0.92, { duration: 700, easing: Easing.inOut(Easing.sin) }),
          withTiming(0.22, { duration: 1300, easing: Easing.inOut(Easing.sin) }),
        ),
        -1,
        false,
      ),
    );
    return () => cancelAnimation(opacity);
  }, [delay, working, reduced, opacity]);
  const style = useAnimatedStyle(() => ({ opacity: opacity.value }));
  return <Animated.View style={[styles.dot, { backgroundColor: working ? colors.text : colors.textTertiary }, style]} />;
}

/** The quiet dotted live mark: a 3×3 grid, a slow wave while working. */
export function LiveMark({ working = true }: { working?: boolean }) {
  const reduced = useReducedMotion();
  return (
    <View style={styles.grid} accessibilityElementsHidden importantForAccessibility="no-hide-descendants">
      {GRID.map((row) => (
        <View key={row} style={styles.gridRow}>
          {GRID.map((col) => (
            <LiveDot key={col} delay={(row + col) * 160} working={working} reduced={reduced} />
          ))}
        </View>
      ))}
    </View>
  );
}

/**
 * A quiet breathing ring around an Agent's emblem while it runs a live turn: a hairline in the text colour that swells
 * and fades over 2.4s; still (at a steady mid opacity) when motion is reduced.
 */
export function ActivityRing({ size, reduced }: { size: number; reduced: boolean }) {
  const { colors } = useTheme();
  const breath = useSharedValue(0);
  useEffect(() => {
    if (reduced) {
      cancelAnimation(breath);
      breath.value = 0.5;
      return;
    }
    breath.value = withRepeat(
      withSequence(
        withTiming(1, { duration: 1200, easing: Easing.inOut(Easing.sin) }),
        withTiming(0, { duration: 1200, easing: Easing.inOut(Easing.sin) }),
      ),
      -1,
      false,
    );
    return () => cancelAnimation(breath);
  }, [reduced, breath]);
  const style = useAnimatedStyle(() => ({
    opacity: 0.28 + breath.value * 0.5,
    transform: [{ scale: 1 + breath.value * 0.1 }],
  }));
  const ring = size + 6;
  return (
    <Animated.View
      testID="agent-activity-ring"
      pointerEvents="none"
      style={[
        styles.ring,
        { width: ring, height: ring, borderRadius: ring / 2, left: -3, top: -3, borderColor: colors.textSecondary },
        style,
      ]}
    />
  );
}

/** The person's assistant's mark, drawn in the text colour: the eclipse, a disc and its crescent. */
function AssistantMark({ size }: { size: number }) {
  const { colors } = useTheme();
  return (
    <Svg width={size} height={size} viewBox="-54 -54 108 108" accessibilityElementsHidden importantForAccessibility="no-hide-descendants">
      <Circle cx={-14} cy={0} r={35} fill={colors.text} />
      <Path d="M14 -35A35 35 0 0 1 14 35A44.82187 44.82187 0 0 0 14 -35Z" fill={colors.text} />
    </Svg>
  );
}

/**
 * An Agent's compact emblem: the assistant's monochrome mark, or another Agent's initial on a neutral disc; with a
 * breathing ring while it runs a live turn.
 */
export function AgentEmblem({ id, name, size = 18, active = false }: { id: string; name: string; size?: number; active?: boolean }) {
  const { colors } = useTheme();
  const reduced = useReducedMotion();
  return (
    <View testID={`agent-emblem-${id}`} style={{ width: size, height: size }} importantForAccessibility="no-hide-descendants">
      {active ? <ActivityRing size={size} reduced={reduced} /> : null}
      {id === MAIN_AGENT_ID ? (
        <View style={[styles.emblem, { width: size, height: size, borderRadius: size / 2 }]}>
          <AssistantMark size={Math.round(size * 0.86)} />
        </View>
      ) : (
        <View
          style={[
            styles.emblem,
            {
              width: size,
              height: size,
              borderRadius: size / 2,
              backgroundColor: colors.controlFill,
              borderColor: colors.border,
              borderWidth: StyleSheet.hairlineWidth,
            },
          ]}
        >
          <Text tone="secondary" weight="600" style={initialsStyle(agentInitial(name), size)}>
            {agentInitial(name)}
          </Text>
        </View>
      )}
    </View>
  );
}

/** Initials sized to sit crisply inside a disc: two letters a touch smaller and tighter than one. */
export function initialsStyle(initials: string, size: number): { fontSize: number; lineHeight: number; letterSpacing: number } {
  const pair = [...initials].length > 1;
  return {
    fontSize: pair ? Math.max(8, Math.round(size * 0.4)) : Math.max(9, Math.round(size * 0.5)),
    lineHeight: size,
    letterSpacing: pair ? -0.3 : 0,
  };
}

/**
 * An Agent's face in an overlapping stack: its emblem inside a 2pt cutout in the ground's colour, so neighbours part
 * cleanly. Deliberately no breathing ring: rings would cross inside the overlap.
 */
export function StackedFace({ id, name, size = 24, first = false }: { id: string; name: string; size?: number; first?: boolean }) {
  const { colors } = useTheme();
  const outer = size + CUTOUT * 2;
  return (
    <View
      testID={`stacked-face-${id}`}
      style={[
        styles.face,
        { width: outer, height: outer, borderRadius: outer / 2, borderColor: colors.background, marginLeft: first ? 0 : -STACK_OVERLAP },
      ]}
    >
      <AgentEmblem id={id} name={name} size={size} />
    </View>
  );
}

/** The quiet `+N` disc that ends a stack of more faces than it shows. */
export function OverflowFace({ count, size = 24 }: { count: number; size?: number }) {
  const { colors } = useTheme();
  const outer = size + CUTOUT * 2;
  const label = `+${count}`;
  return (
    <View
      testID="stacked-face-overflow"
      style={[
        styles.face,
        { width: outer, height: outer, borderRadius: outer / 2, borderColor: colors.background, marginLeft: -STACK_OVERLAP },
      ]}
    >
      <View style={[styles.emblem, { width: size, height: size, borderRadius: size / 2, backgroundColor: colors.controlFill }]}>
        <Text tone="secondary" weight="600" style={initialsStyle(label, size)}>
          {label}
        </Text>
      </View>
    </View>
  );
}

function TypingDot({ index, reduced }: { index: number; reduced: boolean }) {
  const { colors } = useTheme();
  const wave = useSharedValue(0);
  useEffect(() => {
    if (reduced) {
      cancelAnimation(wave);
      wave.value = 0.5;
      return;
    }
    // A 1.2s wave: each dot lifts and brightens in turn, 150ms behind the one before.
    wave.value = withDelay(
      index * 150,
      withRepeat(
        withSequence(
          withTiming(1, { duration: 300, easing: Easing.inOut(Easing.sin) }),
          withTiming(0, { duration: 300, easing: Easing.inOut(Easing.sin) }),
          withTiming(0, { duration: 600 }),
        ),
        -1,
        false,
      ),
    );
    return () => cancelAnimation(wave);
  }, [index, reduced, wave]);
  const style = useAnimatedStyle(() => ({ opacity: 0.35 + wave.value * 0.55, transform: [{ translateY: -wave.value * 2 }] }));
  return <Animated.View style={[styles.typingDot, { backgroundColor: colors.textSecondary }, style]} />;
}

/** Three monochrome typing dots in a staggered float; still when motion is reduced. */
export function TypingDots() {
  const reduced = useReducedMotion();
  return (
    <View testID="typing-dots" style={styles.typing} accessibilityElementsHidden importantForAccessibility="no-hide-descendants">
      {GRID.map((i) => (
        <TypingDot key={i} index={i} reduced={reduced} />
      ))}
    </View>
  );
}

/** One phase word with a 2.2s linear breath beside the live mark, or beside the working Agent's emblem and name. */
export function PhaseWord({ label, agent }: { label: string; agent?: { id: string; name: string } | null }) {
  const reduced = useReducedMotion();
  const glow = useSharedValue(1);
  useEffect(() => {
    if (reduced) {
      cancelAnimation(glow);
      glow.value = 1;
      return;
    }
    glow.value = withRepeat(
      withSequence(withTiming(0.55, { duration: 1100, easing: Easing.linear }), withTiming(1, { duration: 1100, easing: Easing.linear })),
      -1,
      false,
    );
    return () => cancelAnimation(glow);
  }, [reduced, glow]);
  const style = useAnimatedStyle(() => ({ opacity: glow.value }));
  if (agent) {
    return (
      <View
        testID="phase-word"
        style={styles.row}
        accessibilityRole="text"
        accessibilityLabel={`Working: ${liveRowText(agent.name, label)}`}
        accessibilityLiveRegion="polite"
      >
        <AgentEmblem id={agent.id} name={agent.name} active />
        <View style={[styles.row, styles.shrink, { gap: 0 }]}>
          <Text testID="phase-agent" variant="chat" weight="600" numberOfLines={1} style={styles.name}>
            {agent.name}
          </Text>
          <Text variant="chat" tone="tertiary">
            {" · "}
          </Text>
          <Animated.View style={[styles.shrink, style]}>
            <Text variant="chat" tone="secondary" numberOfLines={1}>
              {label}
            </Text>
          </Animated.View>
        </View>
      </View>
    );
  }
  return (
    <View
      testID="phase-word"
      style={styles.row}
      accessibilityRole="text"
      accessibilityLabel={`Working: ${label}`}
      accessibilityLiveRegion="polite"
    >
      <LiveMark />
      <Animated.View style={[styles.shrink, style]}>
        <Text variant="chat" tone="secondary" numberOfLines={1}>
          {label}
        </Text>
      </Animated.View>
    </View>
  );
}

/** A helper: a 28pt pill with its hue disc and glyph, then a plain status word. */
export function HelperChip({ name, hue, glyph, status }: { name: string; hue: number; glyph: HelperGlyph; status: string }) {
  const { colors } = useTheme();
  return (
    <View testID="helper-chip" style={styles.row} accessibilityLabel={`Helper ${name}, ${status}`}>
      <View style={[styles.chip, { backgroundColor: colors.surfaceL3, borderColor: colors.border }]}>
        <View style={[styles.disc, { backgroundColor: helperHueColor(colors, hue) }]}>
          <Icon name={glyph} size={10} color={colors.background} />
        </View>
        <Text variant="footnote" tone="secondary" numberOfLines={1} style={styles.shrink}>
          {name}
        </Text>
      </View>
      <Text variant="footnote" tone="tertiary">
        {status}
      </Text>
    </View>
  );
}

const styles = StyleSheet.create({
  row: { flexDirection: "row", alignItems: "center", gap: 8 },
  shrink: { flexShrink: 1, minWidth: 0 },
  grid: { width: 18, height: 18, justifyContent: "space-between", padding: 2 },
  gridRow: { flexDirection: "row", justifyContent: "space-between" },
  dot: { width: 3, height: 3, borderRadius: 1.5 },
  chip: {
    flexDirection: "row",
    alignItems: "center",
    gap: 6,
    height: 28,
    maxWidth: 192,
    borderRadius: 999,
    borderWidth: StyleSheet.hairlineWidth,
    paddingLeft: 6,
    paddingRight: 8,
  },
  disc: { width: 16, height: 16, borderRadius: 8, alignItems: "center", justifyContent: "center" },
  emblem: { alignItems: "center", justifyContent: "center", overflow: "hidden" },
  ring: { position: "absolute", borderWidth: 1.25 },
  face: { borderWidth: CUTOUT, alignItems: "center", justifyContent: "center", overflow: "hidden" },
  typing: { flexDirection: "row", alignItems: "center", gap: 3, height: 10 },
  typingDot: { width: 5, height: 5, borderRadius: 2.5 },
  name: { flexShrink: 0, maxWidth: "60%" },
});
