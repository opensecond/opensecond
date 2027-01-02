import { Suspense, useEffect, useMemo } from "react";
import { Modal, PanResponder, Pressable, ScrollView, StyleSheet, View } from "react-native";
import Animated, {
  Easing,
  cancelAnimation,
  useAnimatedStyle,
  useReducedMotion,
  useSharedValue,
  withRepeat,
  withSequence,
  withTiming,
} from "react-native-reanimated";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import type { ThinkingStepState } from "@/api";
import { usePluginEnabled } from "@/plugins/contributions";
import { LazyAgentsLivingHairBot } from "@/plugins/agents/mentionsBridge";
import { useTheme, type CastRole } from "@/theme";
import { Icon, Text, castRoleFor } from "@/ui";
import { coreRoleTint } from "./turnHelpers";
import { CoreTurnBadge } from "./turnMarks";
import type { WorkingTurn } from "./workingTurns";

export interface ThinkingSheetProps {
  visible: boolean;
  onClose: () => void;
  turns: readonly WorkingTurn[];
}

interface SheetStepRow {
  key: string;
  role: CastRole;
  label: string;
  state: ThinkingStepState;
}

function PulsingStepDot({ color, reduced }: { color: string; reduced: boolean }) {
  const pulse = useSharedValue(0);
  useEffect(() => {
    if (reduced) {
      cancelAnimation(pulse);
      pulse.value = 0;
      return undefined;
    }
    pulse.value = withRepeat(
      withSequence(
        withTiming(1, { duration: 950, easing: Easing.inOut(Easing.sin) }),
        withTiming(0, { duration: 950, easing: Easing.inOut(Easing.sin) }),
      ),
      -1,
      false,
    );
    return () => cancelAnimation(pulse);
  }, [pulse, reduced]);

  const style = useAnimatedStyle(() => ({
    opacity: 1 - pulse.value * 0.25,
    transform: [{ scale: 1 + pulse.value * 0.14 }],
  }));

  return <Animated.View style={[styles.stepDot, { backgroundColor: color }, style]} />;
}

/**
 * Calm Liquid Glass bottom sheet opened when tapping the waiting Hair Bot or shimmer capsule.
 * Displays ONLY the server's plain human `thinkingSteps` (zero raw tool names, filenames, or JSON).
 */
export function ThinkingSheet({ visible, onClose, turns }: ThinkingSheetProps) {
  const { scheme } = useTheme();
  const agentsEnabled = usePluginEnabled("agents");
  const reduced = useReducedMotion();
  const insets = useSafeAreaInsets();
  const dark = scheme === "dark";

  const panResponder = useMemo(
    () =>
      PanResponder.create({
        onStartShouldSetPanResponder: () => false,
        onMoveShouldSetPanResponder: (_evt, gs) => gs.dy > 6 && Math.abs(gs.dy) > Math.abs(gs.dx),
        onPanResponderRelease: (_evt, gs) => {
          if (gs.dy > 48) onClose();
        },
      }),
    [onClose],
  );

  const isMulti = turns.length > 1;
  const cast = turns.slice(0, 3).map((turn) => ({
    key: turn.key,
    name: turn.agent.name,
    role: castRoleFor({ id: turn.agent.id, name: turn.agent.name, lead: turn.agent.id === "main" }),
  }));

  const rows: SheetStepRow[] = useMemo(() => {
    const out: SheetStepRow[] = [];
    for (const turn of turns) {
      const role = castRoleFor({ id: turn.agent.id, name: turn.agent.name, lead: turn.agent.id === "main" });
      for (const step of turn.thinkingSteps) {
        const clean = step.label.trim();
        if (!clean) continue;
        const prefixed = clean.toLowerCase().startsWith(`${turn.agent.name.toLowerCase()} ·`);
        out.push({
          key: `${turn.key}:${step.id}`,
          role,
          state: step.state,
          label: isMulti && !prefixed ? `${turn.agent.name} · ${clean}` : clean,
        });
      }
    }
    if (out.length > 0) return out;
    if (turns.length <= 1) {
      const only = turns[0];
      const role = only ? castRoleFor({ id: only.agent.id, name: only.agent.name, lead: only.agent.id === "main" }) : "lead";
      return [{ key: "fallback-single", role, state: "doing", label: "Thinking through your request" }];
    }
    return turns.map((turn) => ({
      key: `${turn.key}:fallback`,
      role: castRoleFor({ id: turn.agent.id, name: turn.agent.name, lead: turn.agent.id === "main" }),
      state: "doing",
      label: `${turn.agent.name} · Working on a reply`,
    }));
  }, [isMulti, turns]);

  const scrimBg = dark ? "rgba(0, 0, 0, 0.34)" : "rgba(27, 23, 18, 0.13)";
  const sheetBg = dark ? "rgba(32, 29, 26, 0.94)" : "rgba(255, 253, 249, 0.94)";
  const sheetBorder = dark ? "rgba(255, 248, 238, 0.12)" : "rgba(40, 28, 12, 0.10)";
  const card2 = dark ? "#282522" : "#F4F0E9";
  const line = dark ? "rgba(255, 248, 238, 0.10)" : "rgba(40, 28, 12, 0.09)";
  const grabColor = dark ? "rgba(255, 248, 238, 0.18)" : "rgba(40, 28, 12, 0.16)";
  const ink = dark ? "#F5F2EC" : "#1B1712";
  const muted = dark ? "#B2ABA1" : "#645B50";
  const faint = dark ? "#8F887E" : "#7A7065";
  const ok = dark ? "#6DC698" : "#2E7D55";
  const okSoft = dark ? "rgba(109, 198, 152, 0.15)" : "rgba(46, 125, 85, 0.12)";

  return (
    <Modal visible={visible} transparent animationType="fade" onRequestClose={onClose} statusBarTranslucent navigationBarTranslucent>
      <View style={styles.root}>
        <Pressable
          testID="thinking-sheet-scrim"
          style={[StyleSheet.absoluteFill, { backgroundColor: scrimBg }]}
          onPress={onClose}
          accessibilityRole="button"
          accessibilityLabel="Close thinking sheet"
        />
        <View
          testID="thinking-sheet"
          accessibilityViewIsModal
          {...panResponder.panHandlers}
          style={[
            styles.sheet,
            {
              backgroundColor: sheetBg,
              borderTopColor: sheetBorder,
              paddingBottom: 30 + insets.bottom,
            },
          ]}
        >
          <Pressable onPress={onClose} accessibilityRole="button" accessibilityLabel="Dismiss thinking sheet" hitSlop={10}>
            <View style={[styles.grabber, { backgroundColor: grabColor }]} />
          </Pressable>

          <View style={styles.header}>
            <View style={styles.avatarStack}>
              {cast.map((member) => {
                const palette = coreRoleTint(member.role, scheme);
                const badgeFallback = <CoreTurnBadge id={member.key} name={member.name} size={24} />;
                return (
                  <View key={member.key} style={[styles.avatarTile, { backgroundColor: palette.badgeBg, borderColor: palette.badgeLine }]}>
                    {agentsEnabled ? (
                      <Suspense fallback={badgeFallback}>
                        <LazyAgentsLivingHairBot role={member.role} name={member.name} size={29} orbSize={29} showAura={false} still />
                      </Suspense>
                    ) : (
                      badgeFallback
                    )}
                  </View>
                );
              })}
            </View>
            <Text accessibilityRole="header" style={[styles.title, { color: ink }]}>
              Thinking
            </Text>
            <Pressable
              testID="thinking-sheet-close"
              onPress={onClose}
              accessibilityRole="button"
              accessibilityLabel="Close thinking"
              hitSlop={8}
              style={({ pressed }) => [styles.closeBtn, { backgroundColor: card2, borderColor: line, opacity: pressed ? 0.65 : 1 }]}
            >
              <Icon name="close" size={14} color={muted} />
            </Pressable>
          </View>

          <ScrollView testID="thinking-sheet-steps" contentContainerStyle={styles.steps} bounces={false}>
            {rows.map((row) => {
              const palette = coreRoleTint(row.role, scheme);
              const isDone = row.state === "done";
              const isDoing = row.state === "doing";
              return (
                <View key={row.key} testID={`thinking-step-${row.state}`} style={styles.stepRow}>
                  {isDone ? (
                    <View style={[styles.badge, { backgroundColor: okSoft }]}>
                      <Icon name="checkmark" size={12} color={ok} />
                    </View>
                  ) : isDoing ? (
                    <View style={[styles.badge, { backgroundColor: palette.badgeBg, borderColor: palette.badgeLine, borderWidth: 1 }]}>
                      <PulsingStepDot color={palette.dot} reduced={reduced} />
                    </View>
                  ) : (
                    <View style={[styles.badge, styles.todoBadge, { borderColor: grabColor }]} />
                  )}
                  <Text
                    style={[
                      styles.stepLabel,
                      {
                        color: isDoing ? ink : muted,
                        fontWeight: isDoing ? "600" : "500",
                      },
                    ]}
                  >
                    {row.label}
                  </Text>
                </View>
              );
            })}
          </ScrollView>

          <Text style={[styles.footer, { color: faint }]}>Swipe down to return to chat</Text>
        </View>
      </View>
    </Modal>
  );
}

const styles = StyleSheet.create({
  root: {
    flex: 1,
    justifyContent: "flex-end",
  },
  sheet: {
    minHeight: 296,
    maxHeight: "62%",
    borderTopLeftRadius: 28,
    borderTopRightRadius: 28,
    borderTopWidth: 1,
    paddingTop: 10,
    paddingHorizontal: 22,
  },
  grabber: {
    alignSelf: "center",
    width: 36,
    height: 4.5,
    borderRadius: 99,
    marginBottom: 18,
  },
  header: {
    flexDirection: "row",
    alignItems: "center",
    gap: 11,
    marginBottom: 20,
  },
  avatarStack: {
    flexDirection: "row",
    alignItems: "center",
    gap: 6,
  },
  avatarTile: {
    width: 34,
    height: 34,
    borderRadius: 11,
    borderWidth: 1,
    alignItems: "center",
    justifyContent: "center",
  },
  title: {
    fontSize: 16.5,
    lineHeight: 21,
    fontWeight: "700",
    letterSpacing: -0.33,
  },
  closeBtn: {
    marginLeft: "auto",
    width: 28,
    height: 28,
    borderRadius: 14,
    borderWidth: 1,
    alignItems: "center",
    justifyContent: "center",
  },
  steps: {
    gap: 15,
    paddingBottom: 6,
  },
  stepRow: {
    flexDirection: "row",
    alignItems: "center",
    gap: 12,
  },
  badge: {
    width: 20,
    height: 20,
    borderRadius: 10,
    alignItems: "center",
    justifyContent: "center",
    flexShrink: 0,
  },
  todoBadge: {
    borderWidth: 1.5,
  },
  stepDot: {
    width: 7.5,
    height: 7.5,
    borderRadius: 3.75,
  },
  stepLabel: {
    flex: 1,
    fontSize: 14.5,
    lineHeight: 20,
  },
  footer: {
    marginTop: "auto",
    paddingTop: 22,
    textAlign: "center",
    fontSize: 12,
    lineHeight: 16,
    fontWeight: "500",
  },
});
