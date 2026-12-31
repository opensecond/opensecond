import { canPullBackMessage, type PullBackCheckMessage } from "@opensecond/client-sync/scheduledAndGestures";
import { Pressable, StyleSheet } from "react-native";
import { useTheme } from "@/theme";
import { Icon, Text } from "@/ui";

export interface PullBackActionProps {
  messageId?: number;
  allMessages?: readonly PullBackCheckMessage[];
  onPullBack?: (messageId: number) => void | Promise<void>;
}

/**
 * Subtle "Pull back" recall pill shown beneath an own message while no assistant reply has landed
 * after it. Supports tap and long-press recall to restore the text into the composer draft.
 */
export function PullBackAction({ messageId, allMessages, onPullBack }: PullBackActionProps) {
  const { colors, radius } = useTheme();
  if (messageId === undefined || !allMessages || !onPullBack) return null;
  if (!canPullBackMessage(allMessages, messageId)) return null;

  const trigger = () => {
    void Promise.resolve(onPullBack(messageId)).catch(() => undefined);
  };

  return (
    <Pressable
      testID="mobile-pull-back-btn"
      onPress={trigger}
      onLongPress={trigger}
      delayLongPress={280}
      accessibilityRole="button"
      accessibilityLabel="Pull back message"
      accessibilityHint="Recalls this message and restores its text to the composer"
      hitSlop={6}
      style={({ pressed }) => [
        styles.pill,
        {
          backgroundColor: colors.surfaceRaised,
          borderColor: colors.border,
          borderRadius: radius.pill,
        },
        pressed && styles.pressed,
      ]}
    >
      <Icon name="arrow-undo-outline" size={12} color={colors.textSecondary} />
      <Text variant="caption" tone="secondary" weight="500">
        Pull back
      </Text>
    </Pressable>
  );
}

const styles = StyleSheet.create({
  pill: {
    flexDirection: "row",
    alignItems: "center",
    alignSelf: "flex-end",
    gap: 4,
    borderWidth: StyleSheet.hairlineWidth,
    paddingHorizontal: 8,
    paddingVertical: 3,
  },
  pressed: { opacity: 0.65 },
});
