import { useEffect, useState } from "react";
import { Modal, Platform, Pressable, StyleSheet, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { minTap, useTheme } from "@/theme";
import { Icon, type IconName } from "./Icon";
import { sheetChoice } from "./sheetChoice";
import { Text } from "./Text";

export interface SheetAction {
  label: string;
  subtitle?: string;
  icon?: IconName;
  destructive?: boolean;
  disabled?: boolean;
  dividerBefore?: boolean;
  onPress: () => void;
}

export interface ActionSheetProps {
  visible: boolean;
  title?: string;
  actions: SheetAction[];
  onClose: () => void;
}

/**
 * What a long press offers, from the bottom of the screen; a tap outside closes it. A tapped action runs once the sheet
 * is gone (sheetChoice.ts). Close it with `visible` where the action presents something (a picker): a sheet unmounted on
 * close runs its action as it unmounts, while its modal may still be going away.
 */
export function ActionSheet({ visible, title, actions, onClose }: ActionSheetProps) {
  const { colors, radius, spacing } = useTheme();
  const insets = useSafeAreaInsets();
  const [choice] = useState(() => sheetChoice(Platform.OS === "ios"));
  // A caller that unmounts the sheet on close never gets its onDismiss: the choice runs as it goes.
  useEffect(() => () => choice.unmounted(), [choice]);
  return (
    <Modal
      visible={visible}
      transparent
      animationType="slide"
      onRequestClose={onClose}
      onDismiss={choice.dismissed}
      statusBarTranslucent
      navigationBarTranslucent
    >
      <Pressable style={styles.backdrop} onPress={onClose} accessibilityLabel="Close" accessibilityRole="button" />
      <View
        style={{
          backgroundColor: colors.surface,
          borderTopLeftRadius: radius.lg,
          borderTopRightRadius: radius.lg,
          paddingTop: spacing.sm,
          paddingBottom: insets.bottom + spacing.sm,
        }}
      >
        {title ? (
          <Text
            variant="footnote"
            tone="secondary"
            numberOfLines={2}
            style={{ paddingHorizontal: spacing.lg, paddingVertical: spacing.sm }}
          >
            {title}
          </Text>
        ) : null}
        {actions.map((action) => (
          <View key={action.label}>
            {action.dividerBefore ? <View style={[styles.divider, { backgroundColor: colors.border }]} /> : null}
            <Pressable
              disabled={action.disabled}
              onPress={() => {
                if (action.disabled) return;
                onClose();
                choice.choose(action.onPress);
              }}
              accessibilityRole="button"
              accessibilityState={action.disabled ? { disabled: true } : undefined}
              style={({ pressed }) => [
                styles.row,
                action.subtitle ? styles.rowTwoLine : null,
                {
                  gap: spacing.md,
                  paddingHorizontal: spacing.lg,
                  backgroundColor: pressed && !action.disabled ? colors.surfaceRaised : "transparent",
                  opacity: action.disabled ? 0.5 : 1,
                },
              ]}
            >
              {action.icon && <Icon name={action.icon} size={20} color={action.destructive ? colors.danger : colors.textSecondary} />}
              <View style={styles.label}>
                <Text tone={action.destructive ? "danger" : "primary"} numberOfLines={2}>
                  {action.label}
                </Text>
                {action.subtitle ? (
                  <Text variant="caption" tone="secondary" numberOfLines={1}>
                    {action.subtitle}
                  </Text>
                ) : null}
              </View>
            </Pressable>
          </View>
        ))}
      </View>
    </Modal>
  );
}

const styles = StyleSheet.create({
  backdrop: { flex: 1, backgroundColor: "rgba(0,0,0,0.35)" },
  divider: { height: StyleSheet.hairlineWidth, marginVertical: 4, marginHorizontal: 16 },
  label: { flexShrink: 1 },
  row: { minHeight: minTap + 4, flexDirection: "row", alignItems: "center" },
  rowTwoLine: { minHeight: 60, paddingVertical: 8 },
});
