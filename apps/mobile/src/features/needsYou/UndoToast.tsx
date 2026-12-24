import { useEffect, useId, useState } from "react";
import { ActivityIndicator, Animated, Easing, Pressable, StyleSheet, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { useStore } from "zustand";
import { createStore } from "zustand/vanilla";
import { actionsStore } from "@/services";
import { selectActionToast } from "@/state/actions";
import { useActions } from "@/state/hooks";
import { useTheme } from "@/theme";
import { Icon, Text } from "@/ui";
import { computeUndoToastBottom } from "./deckLayout";

/** Bars pinned at the bottom of a page (a task's answers), by who pinned them: the toast sits above the tallest. */
const pinned = createStore<{ bars: ReadonlyMap<string, number> }>(() => ({ bars: new Map() }));

/** Stable primitive selector returning the tallest pinned bar height. */
export function selectPinnedBarHeight(s: { bars: ReadonlyMap<string, number> }): number {
  return Math.max(0, ...s.bars.values());
}

/** For a bar pinned at a page's bottom: keeps the toast above it; returns the bar's onLayout. */
export function useLiftToast(): (height: number) => void {
  const id = useId();
  useEffect(
    () => () =>
      pinned.setState((s) => {
        const bars = new Map(s.bars);
        bars.delete(id);
        return { bars };
      }),
    [id],
  );
  return (height) => {
    if (pinned.getState().bars.get(id) !== height) pinned.setState((s) => ({ bars: new Map(s.bars).set(id, height) }));
  };
}

/**
 * Tier 1 reversible feedback toast, a warm card floating over the page: shows what a tap did immediately, drains a live
 * countdown bar for the undo window before sending, and lets one tap revert cleanly. A refusal says why and restores the task.
 */
export function UndoToast() {
  const { colors, radius, spacing, warm } = useTheme();
  const insets = useSafeAreaInsets();
  const toast = useActions(selectActionToast);
  const bar = useStore(pinned, selectPinnedBarHeight);
  const [drain] = useState(() => new Animated.Value(1));

  const toastId = toast?.id;
  const sending = toast?.sending ?? false;
  const failed = toast?.failed ?? false;
  const startedAt = toast?.startedAt ?? 0;
  const durationMs = toast?.durationMs ?? 0;

  useEffect(() => {
    if (toastId === undefined || sending || failed || durationMs <= 0) return;
    const elapsed = Math.max(0, Date.now() - startedAt);
    const remaining = Math.max(0, durationMs - elapsed);
    drain.setValue(Math.max(0, Math.min(1, remaining / durationMs)));
    const anim = Animated.timing(drain, {
      toValue: 0,
      duration: remaining,
      easing: Easing.linear,
      useNativeDriver: false,
    });
    anim.start();
    return () => anim.stop();
  }, [toastId, sending, failed, startedAt, durationMs, drain]);

  if (!toast) return null;
  // A pinned bar already has the bottom inset in its height.
  const bottom = computeUndoToastBottom({ pinnedBarHeight: bar, safeAreaBottom: insets.bottom, spacingSm: spacing.sm });
  const tone = toast.failed ? colors.danger : toast.warn ? colors.warning : warm.mintInk;
  const isMint = !toast.failed && !toast.warn;
  const showDrain = !toast.sending && !toast.failed && toast.durationMs > 0;
  const barWidth = drain.interpolate({ inputRange: [0, 1], outputRange: ["0%", "100%"] });

  return (
    <View
      pointerEvents="box-none"
      style={[StyleSheet.absoluteFill, { justifyContent: "flex-end", padding: spacing.md, paddingBottom: bottom }]}
    >
      <View
        testID="undo-toast"
        accessibilityLiveRegion="polite"
        style={[
          styles.toastOuter,
          {
            borderRadius: 22,
            backgroundColor: isMint ? warm.mintBg : colors.surfaceL2,
            borderColor: toast.failed ? `${colors.danger}66` : isMint ? warm.mintLine : colors.borderDefault,
          },
        ]}
      >
        <View
          style={[
            styles.toastBody,
            {
              gap: spacing.md,
              padding: spacing.md,
              paddingLeft: spacing.lg,
            },
          ]}
        >
          <Icon name={toast.failed ? "alert-circle" : toast.warn ? "close-circle" : "checkmark-circle"} size={20} color={tone} />
          <View style={styles.textWrap}>
            <Text variant="callout" weight="600" numberOfLines={2}>
              {toast.text}
            </Text>
            {showDrain ? (
              <Text variant="caption" tone="tertiary" numberOfLines={1}>
                Reversible · Tap Undo to cancel
              </Text>
            ) : null}
          </View>
          {toast.sending ? <ActivityIndicator color={colors.accent} /> : null}
          {toast.failed ? (
            <Pressable
              onPress={() => actionsStore.getState().dismiss()}
              hitSlop={10}
              accessibilityRole="button"
              accessibilityLabel="Dismiss"
            >
              <Icon name="close" size={20} color={colors.textSecondary} />
            </Pressable>
          ) : !toast.sending ? (
            <Pressable
              testID="undo-toast-btn"
              onPress={() => actionsStore.getState().undo()}
              hitSlop={10}
              accessibilityRole="button"
              accessibilityLabel={`Undo: ${toast.text}`}
              style={({ pressed }) => [
                styles.undoPill,
                {
                  borderRadius: radius.pill,
                  paddingHorizontal: spacing.md,
                  paddingVertical: spacing.xs + 2,
                  backgroundColor: colors.controlFill,
                  borderColor: colors.borderDefault,
                  opacity: pressed ? 0.75 : 1,
                },
              ]}
            >
              <Text variant="footnote" weight="600">
                Undo
              </Text>
            </Pressable>
          ) : null}
        </View>
        {showDrain ? (
          <View style={[styles.drainTrack, { backgroundColor: warm.track }]}>
            <Animated.View style={[styles.drainFill, { width: barWidth, backgroundColor: tone }]} />
          </View>
        ) : null}
      </View>
    </View>
  );
}

const styles = StyleSheet.create({
  toastOuter: {
    borderWidth: 1,
    elevation: 6,
    overflow: "hidden",
  },
  toastBody: {
    flexDirection: "row",
    alignItems: "center",
  },
  textWrap: { flex: 1, gap: 1 },
  undoPill: { borderWidth: StyleSheet.hairlineWidth },
  drainTrack: { height: 3, width: "100%" },
  drainFill: { height: "100%" },
});
