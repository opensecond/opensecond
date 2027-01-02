import { useEffect } from "react";
import { Pressable, StyleSheet, View } from "react-native";
import Animated, { SlideInUp, SlideOutUp, useReducedMotion } from "react-native-reanimated";
import type { AnswerPeekEvent } from "@opensecond/client-sync/chatMotions";
import { clearAnswerPeekHistory, recordAnswerPeek, shouldSuppressForegroundPushForRoom } from "@/push/native";
import { MOTION, useTheme } from "@/theme";
import { Icon, Text } from "@/ui";

export { clearAnswerPeekHistory, recordAnswerPeek, shouldSuppressForegroundPushForRoom, type AnswerPeekEvent };

const DEFAULT_AUTO_DISMISS_MS = 5_000;

export interface AnswerPeekBannerProps {
  /** In-app answer peek event for a room other than the active chat, or null when hidden. */
  event: AnswerPeekEvent | null;
  /** Called when the user taps the banner to open the answered room. */
  onOpenRoom: (roomId: number) => void;
  /** Called when the user dismisses the banner or auto-dismiss fires. */
  onDismiss: () => void;
  /** Duration in milliseconds before automatically dismissing (default: 5000). */
  autoDismissMs?: number;
  /** Top inset offset so the banner clears the header or status bar. */
  topOffset?: number;
}

/**
 * Top peek banner shown when another chat receives an answer while the user is in a different room.
 * Records the peek in the shared push-dedup registry so foreground OS notifications never double-notify.
 */
export function AnswerPeekBanner({
  event,
  onOpenRoom,
  onDismiss,
  autoDismissMs = DEFAULT_AUTO_DISMISS_MS,
  topOffset = 0,
}: AnswerPeekBannerProps) {
  const { colors, radius, spacing } = useTheme();
  const reduced = useReducedMotion();

  useEffect(() => {
    if (!event) return undefined;
    recordAnswerPeek(event);
    const timer = setTimeout(onDismiss, autoDismissMs);
    return () => clearTimeout(timer);
  }, [event, autoDismissMs, onDismiss]);

  if (!event) return null;

  const heading = event.authorName ? `${event.roomTitle} · ${event.authorName}` : event.roomTitle;

  return (
    <Animated.View
      testID="mobile-answer-peek-banner"
      entering={reduced ? undefined : SlideInUp.duration(MOTION.base)}
      exiting={reduced ? undefined : SlideOutUp.duration(MOTION.fast)}
      accessibilityRole="alert"
      accessibilityLiveRegion="polite"
      style={[
        styles.wrapper,
        {
          top: topOffset + spacing.sm,
          paddingHorizontal: spacing.lg,
        },
      ]}
    >
      <View
        style={[
          styles.card,
          {
            backgroundColor: colors.surface,
            borderColor: colors.border,
            borderRadius: radius.lg,
            paddingVertical: spacing.sm,
            paddingLeft: spacing.md,
            paddingRight: spacing.xs,
            gap: spacing.xs,
          },
        ]}
      >
        <Pressable
          testID="mobile-answer-peek-open"
          onPress={() => {
            onOpenRoom(event.roomId);
            onDismiss();
          }}
          accessibilityRole="button"
          accessibilityLabel={`Open ${heading}: ${event.preview}`}
          style={({ pressed }) => [styles.body, pressed && styles.pressed]}
        >
          <Text variant="footnote" weight="600" numberOfLines={1}>
            {heading}
          </Text>
          <Text variant="caption" tone="secondary" numberOfLines={1}>
            {event.preview}
          </Text>
        </Pressable>
        <Pressable
          testID="mobile-answer-peek-dismiss"
          onPress={onDismiss}
          accessibilityRole="button"
          accessibilityLabel="Dismiss notification"
          hitSlop={8}
          style={({ pressed }) => [styles.dismiss, pressed && styles.pressed]}
        >
          <Icon name="close" size={16} color={colors.textSecondary} />
        </Pressable>
      </View>
    </Animated.View>
  );
}

const styles = StyleSheet.create({
  wrapper: {
    position: "absolute",
    left: 0,
    right: 0,
    zIndex: 40,
  },
  card: {
    flexDirection: "row",
    alignItems: "center",
    borderWidth: StyleSheet.hairlineWidth,
    elevation: 4,
    shadowColor: "#000000",
    shadowOpacity: 0.14,
    shadowRadius: 10,
    shadowOffset: { width: 0, height: 4 },
  },
  body: {
    flex: 1,
    minWidth: 0,
    gap: 2,
    paddingVertical: 2,
  },
  dismiss: {
    width: 32,
    height: 32,
    alignItems: "center",
    justifyContent: "center",
  },
  pressed: {
    opacity: 0.7,
  },
});
