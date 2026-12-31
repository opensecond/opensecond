import { formatDeviceLiveness } from "@opensecond/client-sync/modelPicker";
import { useState } from "react";
import { ActivityIndicator, Modal, Pressable, ScrollView, StyleSheet, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { api } from "@/services";
import { minTap, useTheme } from "@/theme";
import { Icon, Text } from "@/ui";

export interface MoveDeviceOption {
  id: string;
  label: string;
  online?: boolean | null;
  lastSeenLabel?: string | null;
  isCloud?: boolean;
}

export interface MoveDeviceSheetProps {
  visible: boolean;
  onClose: () => void;
  /** Canonical thread room id used for `POST /api/threads/{id}/move-device`. */
  threadId?: number;
  /** Currently bound device identifier (`null` / `"server"` for Cloud). */
  currentDevice?: string | null;
  /** Available paired runner devices (Cloud is always listed first). */
  devices: readonly MoveDeviceOption[];
  /** Optional custom move handler; defaults to `POST /api/threads/{id}/move-device`. */
  onMoveDevice?: (deviceId: string) => Promise<void> | void;
  /** Optional initial confirmation text (useful for pre-populated views/tests). */
  initialConfirmation?: string | null;
}

const CLOUD_DEVICE_ID = "server";

function normalizeDeviceId(device: string | null | undefined): string {
  const trimmed = typeof device === "string" ? device.trim() : "";
  return trimmed.length === 0 || trimmed === CLOUD_DEVICE_ID ? CLOUD_DEVICE_ID : trimmed;
}

/** Bottom sheet listing Cloud (Always on) and paired runner devices to move a thread session. */
export function MoveDeviceSheet({
  visible,
  onClose,
  threadId,
  currentDevice,
  devices,
  onMoveDevice,
  initialConfirmation = null,
}: MoveDeviceSheetProps) {
  const { colors, radius, spacing, warm } = useTheme();
  const insets = useSafeAreaInsets();
  const [movingId, setMovingId] = useState<string | null>(null);
  const [confirmation, setConfirmation] = useState<string | null>(initialConfirmation);
  const [error, setError] = useState<string | null>(null);

  const activeId = normalizeDeviceId(currentDevice);
  const borderColor = colors.borderDefault ?? colors.border;
  const confirmBg = warm.mintBg ?? colors.surfaceRaised;
  const confirmLine = warm.mintLine ?? borderColor;
  const confirmInk = warm.mintInk ?? colors.done;

  const options: MoveDeviceOption[] = [
    { id: CLOUD_DEVICE_ID, label: "Cloud", online: true, isCloud: true },
    ...devices.filter((device) => device.id !== CLOUD_DEVICE_ID && !device.isCloud),
  ];

  const handleClose = () => {
    setError(null);
    setMovingId(null);
    setConfirmation(initialConfirmation);
    onClose();
  };

  const handleSelect = async (option: MoveDeviceOption) => {
    if (movingId !== null) return;
    setError(null);
    setMovingId(option.id);
    try {
      if (onMoveDevice) {
        await onMoveDevice(option.id);
      } else if (threadId !== undefined) {
        await api.http.post(`/api/threads/${threadId}/move-device`, { device: option.id });
      } else {
        throw new Error("Missing thread id");
      }
      setConfirmation(`Session moved to ${option.isCloud ? "Cloud" : option.label}`);
    } catch (err) {
      setError(err instanceof Error ? err.message : "Could not move session");
    } finally {
      setMovingId(null);
    }
  };

  return (
    <Modal visible={visible} transparent animationType="slide" onRequestClose={handleClose} statusBarTranslucent navigationBarTranslucent>
      <Pressable style={styles.backdrop} onPress={handleClose} accessibilityLabel="Close" accessibilityRole="button" />
      <View
        testID="mobile-move-device-sheet"
        style={[
          styles.sheet,
          {
            backgroundColor: colors.surface,
            borderTopLeftRadius: radius.lg,
            borderTopRightRadius: radius.lg,
            paddingTop: spacing.md,
            paddingBottom: insets.bottom + spacing.md,
          },
        ]}
      >
        <View style={[styles.header, { paddingHorizontal: spacing.lg, paddingBottom: spacing.sm, borderBottomColor: borderColor }]}>
          <View style={styles.headerText}>
            <Text variant="headline">Move this session to…</Text>
            <Text variant="footnote" tone="secondary">
              Hand over execution to Cloud or a paired device.
            </Text>
          </View>
          <Pressable
            onPress={handleClose}
            accessibilityRole="button"
            accessibilityLabel="Close move session sheet"
            hitSlop={8}
            style={({ pressed }) => [
              styles.closeBtn,
              { backgroundColor: colors.surfaceRaised, borderRadius: radius.pill, opacity: pressed ? 0.65 : 1 },
            ]}
          >
            <Icon name="close" size={16} color={colors.textSecondary} />
          </Pressable>
        </View>

        <ScrollView keyboardShouldPersistTaps="handled" contentContainerStyle={{ padding: spacing.lg, gap: spacing.sm }}>
          {options.map((option) => {
            const isCurrent = normalizeDeviceId(option.id) === activeId;
            const isMoving = movingId === option.id;
            const liveness = formatDeviceLiveness(option.online, option.lastSeenLabel, option.isCloud);
            const title = option.isCloud ? `Cloud (${liveness})` : option.label;
            const dotColor = option.isCloud || option.online === true ? colors.done : colors.textTertiary;

            return (
              <Pressable
                key={option.id}
                testID={`mobile-move-device-option-${option.id}`}
                disabled={movingId !== null}
                onPress={() => {
                  handleSelect(option).catch(() => undefined);
                }}
                accessibilityRole="button"
                accessibilityState={{ selected: isCurrent, disabled: movingId !== null }}
                accessibilityLabel={option.isCloud ? `Cloud, ${liveness}` : `${option.label}, ${liveness}`}
                style={({ pressed }) => [
                  styles.optionRow,
                  {
                    backgroundColor: isCurrent ? colors.surfaceRaised : colors.surface,
                    borderColor: isCurrent ? colors.accent : borderColor,
                    borderRadius: radius.md,
                    paddingHorizontal: spacing.md,
                    gap: spacing.sm,
                    opacity: pressed ? 0.72 : 1,
                  },
                ]}
              >
                <Icon
                  name={option.isCloud ? "cloud-outline" : "laptop-outline"}
                  size={20}
                  color={isCurrent ? colors.accent : colors.textSecondary}
                />
                <View style={styles.flex}>
                  <Text variant="callout" weight={isCurrent ? "600" : "500"} numberOfLines={1} style={{ color: colors.text }}>
                    {title}
                  </Text>
                  {!option.isCloud ? (
                    <View style={[styles.livenessRow, { gap: 5 }]}>
                      <View style={[styles.dot, { backgroundColor: dotColor }]} />
                      <Text variant="caption" tone="secondary" numberOfLines={1}>
                        {liveness}
                      </Text>
                    </View>
                  ) : null}
                </View>
                {isMoving ? (
                  <ActivityIndicator size="small" color={colors.accent} />
                ) : isCurrent ? (
                  <Icon name="checkmark" size={18} color={colors.accent} />
                ) : (
                  <Icon name="chevron-forward" size={16} color={colors.textTertiary} />
                )}
              </Pressable>
            );
          })}

          {confirmation ? (
            <View
              testID="mobile-move-device-confirmation"
              style={[
                styles.confirmBox,
                {
                  backgroundColor: confirmBg,
                  borderColor: confirmLine,
                  borderRadius: radius.md,
                  paddingHorizontal: spacing.md,
                  paddingVertical: spacing.sm,
                  gap: spacing.xs,
                },
              ]}
            >
              <Icon name="checkmark-circle" size={16} color={confirmInk} />
              <Text variant="footnote" weight="600" style={{ color: confirmInk }}>
                {confirmation}
              </Text>
            </View>
          ) : null}

          {error ? (
            <Text testID="mobile-move-device-error" variant="footnote" tone="danger">
              {error}
            </Text>
          ) : null}
        </ScrollView>
      </View>
    </Modal>
  );
}

const styles = StyleSheet.create({
  backdrop: { flex: 1, backgroundColor: "rgba(0,0,0,0.45)" },
  sheet: { maxHeight: "82%" },
  header: {
    flexDirection: "row",
    alignItems: "center",
    justifyContent: "space-between",
    gap: 12,
    borderBottomWidth: StyleSheet.hairlineWidth,
  },
  headerText: { flex: 1, gap: 2 },
  closeBtn: { width: 32, height: 32, alignItems: "center", justifyContent: "center" },
  optionRow: {
    minHeight: minTap + 12,
    flexDirection: "row",
    alignItems: "center",
    borderWidth: StyleSheet.hairlineWidth,
    paddingVertical: 10,
  },
  livenessRow: { flexDirection: "row", alignItems: "center", marginTop: 2 },
  dot: { width: 6, height: 6, borderRadius: 3 },
  confirmBox: { flexDirection: "row", alignItems: "center", borderWidth: StyleSheet.hairlineWidth },
  flex: { flex: 1, minWidth: 0 },
});
