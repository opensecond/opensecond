import * as Haptics from "expo-haptics";
import { useEffect, useRef, useState } from "react";
import { ActivityIndicator, Animated, Easing, Pressable, StyleSheet, View } from "react-native";
import { inBackground } from "@/log";
import { useTheme } from "@/theme";
import { Icon } from "./Icon";
import { Text } from "./Text";
import { HOLD_CONFIRM_MS, holdRemainingLabel, isHoldComplete, shortHoldMessage } from "./holdConfirm";

export interface HoldToConfirmButtonProps {
  label: string;
  onConfirm: () => void;
  disabled?: boolean;
  loading?: boolean;
  durationMs?: number;
  /** The line under it at rest, after a lock: what the hold does ("Press and hold to pay $248"). */
  hint?: string;
  /** The line under it while you hold. */
  holdingNote?: string;
  testID?: string;
}

/** How often the seconds left are redrawn while you hold. */
const TICK_MS = 100;

/**
 * Tier 3 safety gate: the sun "yes" pill that takes no single tap. Pressed and held, it turns into a progress capsule the
 * sun fills from left to right over 1.2s, "Keep holding…" at its left and the seconds left at its right, and only a full
 * hold calls `onConfirm`. Letting go early empties it and says why a tap did nothing.
 */
export function HoldToConfirmButton({
  label,
  onConfirm,
  disabled = false,
  loading = false,
  durationMs = HOLD_CONFIRM_MS,
  hint,
  holdingNote = "Let go to cancel. Nothing is sent yet.",
  testID,
}: HoldToConfirmButtonProps) {
  const { colors, warm } = useTheme();
  const [holding, setHolding] = useState(false);
  const [elapsed, setElapsed] = useState(0);
  const [shortHint, setShortHint] = useState<string | null>(null);
  const [progress] = useState(() => new Animated.Value(0));
  const startedAtRef = useRef<number | null>(null);
  const timerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const tickRef = useRef<ReturnType<typeof setInterval> | null>(null);
  const animRef = useRef<Animated.CompositeAnimation | null>(null);
  const firedRef = useRef(false);
  const inactive = disabled || loading;

  const clearHold = () => {
    if (timerRef.current !== null) {
      clearTimeout(timerRef.current);
      timerRef.current = null;
    }
    if (tickRef.current !== null) {
      clearInterval(tickRef.current);
      tickRef.current = null;
    }
    if (animRef.current) {
      animRef.current.stop();
      animRef.current = null;
    }
    setHolding(false);
  };

  useEffect(() => () => clearHold(), []);

  const startHold = () => {
    if (inactive) return;
    clearHold();
    firedRef.current = false;
    setShortHint(null);
    setHolding(true);
    setElapsed(0);
    const now = Date.now();
    startedAtRef.current = now;
    progress.setValue(0);
    inBackground(Haptics.impactAsync(Haptics.ImpactFeedbackStyle.Light), "HoldToConfirm: impact");
    const anim = Animated.timing(progress, {
      toValue: 1,
      duration: durationMs,
      easing: Easing.linear,
      useNativeDriver: false,
    });
    animRef.current = anim;
    anim.start();
    tickRef.current = setInterval(() => setElapsed(Date.now() - now), TICK_MS);
    timerRef.current = setTimeout(() => {
      timerRef.current = null;
      animRef.current = null;
      if (tickRef.current !== null) {
        clearInterval(tickRef.current);
        tickRef.current = null;
      }
      firedRef.current = true;
      startedAtRef.current = null;
      setHolding(false);
      setShortHint(null);
      inBackground(Haptics.notificationAsync(Haptics.NotificationFeedbackType.Success), "HoldToConfirm: confirm");
      onConfirm();
    }, durationMs);
  };

  const endHold = () => {
    const startedAt = startedAtRef.current;
    startedAtRef.current = null;
    if (firedRef.current) return;
    clearHold();
    progress.setValue(0);
    if (startedAt !== null) {
      const held = Date.now() - startedAt;
      if (!isHoldComplete(held, durationMs)) {
        setShortHint(shortHoldMessage(held, durationMs));
      }
    }
  };

  const fillWidth = progress.interpolate({ inputRange: [0, 1], outputRange: ["0%", "100%"] });
  const durationLabel = `${(durationMs / 1000).toFixed(1)}s`;

  return (
    <View style={styles.wrap}>
      <Pressable
        testID={testID}
        onPressIn={startHold}
        onPressOut={endHold}
        disabled={inactive}
        accessibilityRole="button"
        accessibilityLabel={`${label}. Hold for ${durationLabel} to confirm`}
        accessibilityHint="Single taps are blocked on high-stakes actions"
        accessibilityState={{ disabled: inactive, busy: loading }}
        style={[
          styles.button,
          {
            backgroundColor: holding ? colors.background : warm.sun,
            borderColor: holding ? warm.sunLine : warm.sun,
            opacity: inactive ? 0.5 : 1,
          },
        ]}
      >
        <Animated.View
          pointerEvents="none"
          style={[styles.fill, { width: fillWidth, backgroundColor: warm.sun, opacity: holding ? 1 : 0 }]}
        />
        {loading ? (
          <ActivityIndicator color={warm.sunInk} />
        ) : holding ? (
          <View style={styles.holdRow}>
            <View style={styles.holdLabel}>
              <Icon name="hand-left-outline" size={19} color={warm.sunInk} />
              <Text numberOfLines={1} style={[styles.labelText, { color: warm.sunInk }]}>
                Keep holding…
              </Text>
            </View>
            <Text testID={testID ? `${testID}-left` : undefined} style={[styles.left, { color: colors.textSecondary }]}>
              {holdRemainingLabel(elapsed, durationMs)}
            </Text>
          </View>
        ) : (
          <Text numberOfLines={1} align="center" style={[styles.labelText, { color: warm.sunInk }]}>
            {label}
          </Text>
        )}
      </Pressable>
      {shortHint ? (
        <View accessibilityRole="alert" style={styles.note}>
          <Icon name="alert-circle-outline" size={14} color={colors.danger} />
          <Text variant="footnote" tone="danger" style={styles.shrink}>
            {shortHint}
          </Text>
        </View>
      ) : holding ? (
        <Text variant="footnote" align="center" style={[styles.noteText, { color: colors.textSecondary }]}>
          {holdingNote}
        </Text>
      ) : hint ? (
        <View style={styles.note}>
          <Icon name="lock-closed-outline" size={14} color={colors.textTertiary} />
          <Text variant="footnote" style={[styles.noteText, { color: colors.textTertiary }]}>
            {hint}
          </Text>
        </View>
      ) : null}
    </View>
  );
}

const styles = StyleSheet.create({
  wrap: { gap: 9 },
  button: { height: 56, borderRadius: 999, borderWidth: 1, justifyContent: "center", overflow: "hidden", paddingHorizontal: 22 },
  fill: { position: "absolute", top: 0, bottom: 0, left: 0, borderTopLeftRadius: 999, borderBottomLeftRadius: 999 },
  holdRow: { flexDirection: "row", alignItems: "center", justifyContent: "space-between", gap: 12 },
  holdLabel: { flexDirection: "row", alignItems: "center", gap: 9, flexShrink: 1 },
  labelText: { fontSize: 17, fontWeight: "600", letterSpacing: -0.34 },
  left: { fontSize: 13, fontVariant: ["tabular-nums"] },
  note: { flexDirection: "row", alignItems: "center", justifyContent: "center", gap: 6 },
  noteText: { fontSize: 13.5 },
  shrink: { flexShrink: 1 },
});
