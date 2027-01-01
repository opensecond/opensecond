import { Pressable, StyleSheet, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { actionsStore } from "@/services";
import { useActions } from "@/state/hooks";
import { useTheme } from "@/theme";
import { Text } from "./Text";

/**
 * Floating toast at the bottom of the app for `actionsStore` undoable actions and failure notices.
 */
export function UndoToast() {
  const { colors, radius, spacing } = useTheme();
  const insets = useSafeAreaInsets();
  const toast = useActions((s) => s.toast);

  if (!toast) return null;

  const bg = toast.failed ? colors.danger : colors.text;
  const fg = toast.failed ? colors.onAccent : colors.background;

  return (
    <View
      pointerEvents="box-none"
      style={[styles.wrap, { bottom: Math.max(insets.bottom, spacing.md) + spacing.md, paddingHorizontal: spacing.lg }]}
    >
      <View
        testID="undo-toast"
        accessibilityLiveRegion="polite"
        style={[
          styles.bar,
          {
            backgroundColor: bg,
            borderRadius: radius.lg,
            paddingHorizontal: spacing.md,
            paddingVertical: spacing.sm + 2,
          },
        ]}
      >
        <Text numberOfLines={2} style={[styles.text, { color: fg }]}>
          {toast.text}
        </Text>
        {!toast.failed && !toast.sending ? (
          <Pressable
            testID="undo-toast-action"
            onPress={() => actionsStore.getState().undo()}
            accessibilityRole="button"
            accessibilityLabel="Undo"
            hitSlop={8}
            style={({ pressed }) => [styles.action, { opacity: pressed ? 0.65 : 1 }]}
          >
            <Text weight="700" style={[styles.actionText, { color: fg }]}>
              Undo
            </Text>
          </Pressable>
        ) : (
          <Pressable
            testID="undo-toast-dismiss"
            onPress={() => actionsStore.getState().dismiss()}
            accessibilityRole="button"
            accessibilityLabel="Dismiss"
            hitSlop={8}
            style={({ pressed }) => [styles.action, { opacity: pressed ? 0.65 : 1 }]}
          >
            <Text weight="600" style={[styles.actionText, { color: fg }]}>
              Dismiss
            </Text>
          </Pressable>
        )}
      </View>
    </View>
  );
}

const styles = StyleSheet.create({
  wrap: {
    position: "absolute",
    left: 0,
    right: 0,
    zIndex: 60,
    alignItems: "center",
  },
  bar: {
    width: "100%",
    maxWidth: 460,
    flexDirection: "row",
    alignItems: "center",
    gap: 12,
    shadowColor: "#000000",
    shadowOpacity: 0.2,
    shadowRadius: 12,
    shadowOffset: { width: 0, height: 4 },
    elevation: 6,
  },
  text: {
    flex: 1,
    fontSize: 14,
    lineHeight: 19,
    fontWeight: "500",
  },
  action: {
    minHeight: 32,
    justifyContent: "center",
    paddingHorizontal: 6,
  },
  actionText: {
    fontSize: 14,
    lineHeight: 18,
  },
});
