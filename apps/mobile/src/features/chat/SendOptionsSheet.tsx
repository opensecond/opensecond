import {
  buildSendOptions,
  formatScheduledTimeLabel,
  type ScheduledMessageItem,
  type SendOption,
} from "@opensecond/client-sync/scheduledAndGestures";
import type { ComponentType, ReactNode } from "react";
import * as RN from "react-native";
import { Pressable, StyleSheet, View } from "react-native";
import { useTheme } from "@/theme";
import { Icon, Text } from "@/ui";

export interface SendOptionsSheetProps {
  visible: boolean;
  isBusy: boolean;
  /** Optional reference clock for deterministic formatting in tests. */
  now?: Date;
  /** Optional bottom safe-area inset in points. */
  bottomInset?: number;
  onSelect: (option: SendOption) => void;
  onClose: () => void;
}

interface ModalLikeProps {
  visible?: boolean;
  transparent?: boolean;
  animationType?: "none" | "slide" | "fade";
  onRequestClose?: () => void;
  statusBarTranslucent?: boolean;
  navigationBarTranslucent?: boolean;
  children?: ReactNode;
}

const ModalComp: ComponentType<ModalLikeProps> | null = "Modal" in RN ? (RN.Modal as unknown as ComponentType<ModalLikeProps>) : null;

/**
 * Bottom sheet shown on long-pressing the Send button. Offers "Now", "After this one" (when busy),
 * and "Tonight" (scheduled delivery via `option.sendAt`).
 */
export function SendOptionsSheet({ visible, isBusy, now, bottomInset = 12, onSelect, onClose }: SendOptionsSheetProps) {
  const { colors, radius, spacing } = useTheme();
  if (!visible) return null;

  const options = buildSendOptions(isBusy, now);
  const sheetBody = (
    <View testID="mobile-send-options-sheet" style={styles.modalRoot}>
      <Pressable style={styles.backdrop} onPress={onClose} accessibilityRole="button" accessibilityLabel="Close send options" />
      <View
        style={[
          styles.sheet,
          {
            backgroundColor: colors.surface,
            borderColor: colors.border,
            borderTopLeftRadius: radius.lg,
            borderTopRightRadius: radius.lg,
            paddingTop: spacing.sm,
            paddingBottom: bottomInset + spacing.sm,
          },
        ]}
      >
        <Text variant="footnote" tone="secondary" weight="600" style={{ paddingHorizontal: spacing.lg, paddingVertical: spacing.xs }}>
          Send options
        </Text>
        {options.map((option) => (
          <Pressable
            key={option.id}
            testID={`mobile-send-option-${option.id}`}
            onPress={() => {
              onClose();
              onSelect(option);
            }}
            accessibilityRole="button"
            accessibilityLabel={`${option.label}: ${option.detail}`}
            style={({ pressed }) => [
              styles.optionRow,
              {
                paddingHorizontal: spacing.lg,
                gap: spacing.md,
                backgroundColor: pressed ? colors.surfaceRaised : "transparent",
              },
            ]}
          >
            <Icon
              name={option.id === "tonight" ? "time-outline" : option.id === "after_this" ? "hourglass-outline" : "arrow-up"}
              size={18}
              color={colors.textSecondary}
            />
            <View style={styles.optionCopy}>
              <Text variant="callout" weight="500">
                {option.label}
              </Text>
              <Text variant="caption" tone="secondary" numberOfLines={1}>
                {option.detail}
              </Text>
            </View>
          </Pressable>
        ))}
      </View>
    </View>
  );

  if (!ModalComp) return sheetBody;

  return (
    <ModalComp visible={visible} transparent animationType="slide" onRequestClose={onClose} statusBarTranslucent navigationBarTranslucent>
      {sheetBody}
    </ModalComp>
  );
}

export interface ScheduledMessagesBarProps {
  items: readonly ScheduledMessageItem[];
  /** Optional reference clock for deterministic formatting in tests. */
  now?: Date;
  onCancel: (id: number) => void;
}

/** Compact tray above the composer listing pending scheduled messages with one-tap cancel. */
export function ScheduledMessagesBar({ items, now, onCancel }: ScheduledMessagesBarProps) {
  const { colors, radius, spacing } = useTheme();
  if (items.length === 0) return null;

  return (
    <View testID="mobile-scheduled-messages-bar" style={{ gap: spacing.xs }}>
      {items.map((item) => {
        const snippet = item.text.trim() === "" ? "Scheduled message" : item.text;
        const whenLabel = formatScheduledTimeLabel(item.deliverAt, now);
        return (
          <View
            key={item.id}
            testID={`mobile-scheduled-item-${item.id}`}
            style={[
              styles.scheduledRow,
              {
                backgroundColor: colors.surface,
                borderColor: colors.border,
                borderRadius: radius.md,
                paddingHorizontal: spacing.sm + 2,
                paddingVertical: spacing.xs + 2,
                gap: spacing.sm,
              },
            ]}
          >
            <Icon name="time-outline" size={14} color={colors.accent} />
            <View style={styles.optionCopy}>
              <Text variant="caption" weight="600" tone="secondary" numberOfLines={1}>
                {whenLabel}
              </Text>
              <Text variant="footnote" numberOfLines={1}>
                {snippet}
              </Text>
            </View>
            <Pressable
              testID="mobile-scheduled-cancel-btn"
              onPress={() => onCancel(item.id)}
              accessibilityRole="button"
              accessibilityLabel={`Cancel scheduled message for ${whenLabel}`}
              hitSlop={8}
              style={({ pressed }) => [styles.cancelBtn, pressed && styles.pressed]}
            >
              <Icon name="close" size={16} color={colors.textSecondary} />
            </Pressable>
          </View>
        );
      })}
    </View>
  );
}

const styles = StyleSheet.create({
  modalRoot: { flex: 1, justifyContent: "flex-end" },
  backdrop: { flex: 1, backgroundColor: "rgba(0,0,0,0.35)" },
  sheet: { borderTopWidth: StyleSheet.hairlineWidth },
  optionRow: {
    minHeight: 52,
    flexDirection: "row",
    alignItems: "center",
    paddingVertical: 8,
  },
  optionCopy: { flex: 1, minWidth: 0 },
  scheduledRow: {
    flexDirection: "row",
    alignItems: "center",
    borderWidth: StyleSheet.hairlineWidth,
  },
  cancelBtn: {
    width: 28,
    height: 28,
    alignItems: "center",
    justifyContent: "center",
  },
  pressed: { opacity: 0.6 },
});
