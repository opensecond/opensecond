import * as Haptics from "expo-haptics";
import { useEffect, useState } from "react";
import { Platform, Pressable, StyleSheet, View } from "react-native";
import Animated, {
  Easing,
  FadeIn,
  LinearTransition,
  cancelAnimation,
  useAnimatedStyle,
  useReducedMotion,
  useSharedValue,
  withRepeat,
  withTiming,
} from "react-native-reanimated";
import type { LivePlanItem } from "@/api";
import { inBackground } from "@/log";
import { useTheme } from "@/theme";
import { Icon, Text } from "@/ui";
import { chatCardSurface, chatInk } from "./chatCard";
import { planHeading, planRowMeta, summarizePlanDock } from "./liveSteps";

function feedback() {
  if (Platform.OS === "ios" || Platform.OS === "android") {
    inBackground(Haptics.selectionAsync(), "LivePlanDock: haptics");
  }
}

/**
 * The live turn's plan as the frames draw it, above the composer when a turn emits structured steps (`update_steps`,
 * ACP `plan`, or `TodoWrite`): a card with a chevron and "Plan · 4 of 5 steps", Stop at its right while the turn runs,
 * a blue bar of how far it is, then its steps, ticked when done and with a spinner on the one running now. Folded, it
 * keeps the bar and the step on now.
 */
export function LivePlanDock({ items, onStop }: { items: readonly LivePlanItem[]; onStop?: () => void }) {
  const theme = useTheme();
  const { colors, warm } = theme;
  const ink = chatInk(theme);
  const reduced = useReducedMotion();
  const [expanded, setExpanded] = useState(false);
  const summary = summarizePlanDock(items);
  if (!summary) return null;
  const active = items.find((i) => i.status === "in_progress") ?? items.find((i) => i.status === "pending");
  const shown = expanded ? items : active ? [active] : [];
  const share = summary.total > 0 ? summary.done / summary.total : 0;

  return (
    <Animated.View
      testID="live-plan"
      layout={reduced ? undefined : LinearTransition.duration(160)}
      style={[chatCardSurface(theme, 24), styles.card]}
    >
      <View style={styles.header}>
        <Pressable
          onPress={() => {
            feedback();
            setExpanded((was) => !was);
          }}
          hitSlop={8}
          accessibilityRole="button"
          accessibilityState={{ expanded }}
          accessibilityLabel={`Plan, ${summary.done} of ${summary.total} done, ${summary.activeLabel}`}
          style={styles.toggle}
        >
          <Icon name={expanded ? "chevron-down" : "chevron-forward"} size={16} color={colors.text} weight="bold" />
          <Text numberOfLines={1} style={[styles.heading, { color: colors.text }]}>
            {planHeading(summary)}
          </Text>
        </Pressable>
        {onStop && !summary.allDone ? (
          <Pressable
            testID="live-plan-stop"
            onPress={onStop}
            hitSlop={6}
            accessibilityRole="button"
            accessibilityLabel="Stop OpenSecond"
            style={({ pressed }) => [styles.stop, { backgroundColor: ink.card2, borderColor: ink.line2, opacity: pressed ? 0.7 : 1 }]}
          >
            <View style={[styles.stopMark, { backgroundColor: colors.text }]} />
            <Text style={[styles.stopLabel, { color: colors.text }]}>Stop</Text>
          </Pressable>
        ) : null}
      </View>
      <View
        accessibilityRole="progressbar"
        accessibilityValue={{ min: 0, max: summary.total, now: summary.done }}
        style={[styles.track, { backgroundColor: warm.track }]}
      >
        <View style={[styles.bar, { width: `${Math.round(share * 100)}%`, backgroundColor: warm.work }]} />
      </View>
      {shown.length > 0 ? (
        <Animated.View entering={reduced ? undefined : FadeIn.duration(140)} accessibilityRole="list">
          {shown.map((item) => (
            <PlanRow key={item.id} item={item} reduced={reduced} />
          ))}
        </Animated.View>
      ) : null}
    </Animated.View>
  );
}

/** One step: a ticked disc when done, a spinner on the one running, a ring for one still to do; what it is beside it. */
function PlanRow({ item, reduced }: { item: LivePlanItem; reduced: boolean }) {
  const theme = useTheme();
  const { colors } = theme;
  const ink = chatInk(theme);
  const done = item.status === "done";
  const active = item.status === "in_progress";
  const failed = item.status === "failed";
  const skipped = item.status === "skipped";
  const meta = planRowMeta(item);
  return (
    <View style={styles.row}>
      {done ? (
        <View style={[styles.disc, { backgroundColor: ink.card2 }]}>
          <Icon name="checkmark" size={12} color={colors.statusSuccess} weight="bold" />
        </View>
      ) : active ? (
        <Spinner reduced={reduced} />
      ) : failed ? (
        <View style={[styles.disc, { backgroundColor: colors.statusErrorBg }]}>
          <Text style={[styles.bang, { color: colors.danger }]}>!</Text>
        </View>
      ) : (
        <View style={[styles.ring, { borderColor: ink.line2 }]} />
      )}
      <Text
        numberOfLines={1}
        style={[styles.step, { color: active ? colors.text : colors.textSecondary }, active && styles.stepOn, skipped && styles.struck]}
      >
        {active ? (item.activeLabel ?? item.title) : item.title}
      </Text>
      {meta ? <Text style={[styles.meta, { color: failed ? colors.danger : colors.textTertiary }]}>{meta}</Text> : null}
    </View>
  );
}

/** The running step's ring: the track all round with its top in live blue, turning (still when motion is reduced). */
function Spinner({ reduced }: { reduced: boolean }) {
  const { warm } = useTheme();
  const turn = useSharedValue(0);
  useEffect(() => {
    if (reduced) {
      cancelAnimation(turn);
      turn.value = 0;
      return;
    }
    turn.value = withRepeat(withTiming(360, { duration: 1000, easing: Easing.linear }), -1, false);
    return () => cancelAnimation(turn);
  }, [reduced, turn]);
  const spin = useAnimatedStyle(() => ({ transform: [{ rotate: `${turn.value}deg` }] }));
  return <Animated.View style={[styles.spinner, { borderColor: warm.track, borderTopColor: warm.work }, spin]} />;
}

const styles = StyleSheet.create({
  card: { paddingTop: 13, paddingBottom: 6, paddingHorizontal: 16 },
  header: { flexDirection: "row", alignItems: "center", gap: 8 },
  toggle: { flex: 1, flexDirection: "row", alignItems: "center", gap: 7, minHeight: 34 },
  heading: { flexShrink: 1, fontSize: 16, lineHeight: 21, fontWeight: "600", letterSpacing: -0.29 },
  stop: {
    height: 34,
    paddingLeft: 12,
    paddingRight: 14,
    borderRadius: 999,
    borderWidth: 1,
    flexDirection: "row",
    alignItems: "center",
    gap: 7,
  },
  stopMark: { width: 9, height: 9, borderRadius: 2.5 },
  stopLabel: { fontSize: 14, lineHeight: 18, fontWeight: "600" },
  track: { height: 4, borderRadius: 9, marginTop: 10, marginBottom: 8, overflow: "hidden" },
  bar: { height: "100%", borderRadius: 9 },
  row: { flexDirection: "row", alignItems: "center", gap: 11, minHeight: 34 },
  disc: { width: 20, height: 20, borderRadius: 10, alignItems: "center", justifyContent: "center" },
  ring: { width: 20, height: 20, borderRadius: 10, borderWidth: 2 },
  spinner: { width: 20, height: 20, borderRadius: 10, borderWidth: 2.5 },
  bang: { fontSize: 12, lineHeight: 14, fontWeight: "700" },
  step: { flex: 1, fontSize: 15.5, lineHeight: 20 },
  stepOn: { fontWeight: "600" },
  struck: { textDecorationLine: "line-through" },
  meta: { fontSize: 13.5, lineHeight: 18 },
});
