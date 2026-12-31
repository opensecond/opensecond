import type { AddModelsPathId } from "@opensecond/client-sync/modelPicker";
import { useQueryClient } from "@tanstack/react-query";
import * as Haptics from "expo-haptics";
import { useState } from "react";
import { ActivityIndicator, Modal, Pressable, ScrollView, StyleSheet, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import type { ModelSelection, TargetBadge } from "@/api";
import { ProviderBadge } from "@/features/providers/ProviderBadge";
import { inBackground } from "@/log";
import { api } from "@/services";
import { useChangePicker, useCheckUsage, usePicker, usePools, useProviders, useRoomTarget, useSetRoomTarget } from "@/state/queries";
import { queryKeys } from "@/state/query";
import { useTheme } from "@/theme";
import { Button, Chip, Icon, ProgressBar, SectionHeading, Text } from "@/ui";
import { EngineSetupSheet } from "./EngineSetupSheet";
import { setupTarget, type SetupTarget } from "./engineSetup";
import { ModelPicker } from "./ModelPicker";
import { formatLimitedUntil, isProviderLimited, meterFillColor, resolveActiveRuntime, type ActiveRuntime } from "./runtime";
import { autoTargetChange, isTargetOffline } from "./target";

export interface RuntimeSheetProps {
  visible: boolean;
  room: number;
  roomName: string;
  targetBadge?: TargetBadge | null;
  /** When true, selecting a model on a different device asks before moving the thread. */
  isRunningThread?: boolean;
  /** Optional draft-mode override so new-thread selection doesn't mutate Main's global brain. */
  draftSelection?: ModelSelection | null;
  onDraftSelectionChange?: (selection: ModelSelection) => void;
  /** Optional handler invoked when the user chooses a guided path in `+ Add models`. */
  onAddModelsPath?: (pathId: AddModelsPathId) => void;
  onClose: () => void;
  onChangeTarget: () => void;
  onOpenPool?: (poolId: string) => void;
  onOpenFailoverHistory?: (params?: { pool?: string; instance?: string }) => void;
}

function barColor(level: "success" | "warning" | "danger", colors: ReturnType<typeof useTheme>["colors"]): string {
  if (level === "danger") return colors.danger;
  if (level === "warning") return colors.warning;
  return colors.done;
}

/**
 * Unified runtime control sheet for a room:
 * Model picker with synced favorites/ordering/hiding and Start afresh,
 * Active Provider & Pool status (with live 5h/7d quota meters on Claude only),
 * and Execution target summary with handoff to `TargetSheet`.
 */
export function RuntimeSheet({
  visible,
  room,
  roomName,
  targetBadge,
  isRunningThread = false,
  draftSelection,
  onDraftSelectionChange,
  onAddModelsPath,
  onClose,
  onChangeTarget,
  onOpenPool,
  onOpenFailoverHistory,
}: RuntimeSheetProps) {
  const { colors, radius, spacing } = useTheme();
  const insets = useSafeAreaInsets();
  const queryClient = useQueryClient();
  const [setup, setSetup] = useState<SetupTarget | null>(null);
  const [moveError, setMoveError] = useState<string | null>(null);
  const isDraftMode = typeof onDraftSelectionChange === "function";

  const picker = usePicker(room, visible);
  const changePicker = useChangePicker(room);
  const providers = useProviders(visible);
  const pools = usePools(visible);
  const targetPage = useRoomTarget(room, visible && !isDraftMode);
  const setTarget = useSetRoomTarget(room);
  const checkUsage = useCheckUsage();

  const close = () => {
    changePicker.reset();
    setTarget.reset();
    checkUsage.reset();
    setSetup(null);
    setMoveError(null);
    onClose();
  };

  const activeTarget = targetPage.data?.current ?? targetBadge ?? null;
  const currentDevice =
    typeof targetPage.data?.target === "object" && targetPage.data.target?.machine
      ? targetPage.data.target.machine
      : typeof activeTarget?.machine === "string" && activeTarget.machine.trim()
        ? activeTarget.machine.trim()
        : "server";
  const effectivePickerPage = picker.data && isDraftMode && draftSelection ? { ...picker.data, selection: draftSelection } : picker.data;
  const offline = isTargetOffline(activeTarget);
  const targetLabel = activeTarget?.label ?? "Home";
  const targetDetail = activeTarget?.folder ? activeTarget.folder : activeTarget?.machine ? "Pinned device" : "Direct Home execution";
  const activeRuntime = resolveActiveRuntime(effectivePickerPage, providers.data, pools.data, activeTarget);
  const setupCandidate = (targetPage.data?.unavailable ?? []).map(setupTarget).find((item) => item !== null) ?? null;

  const handleMoveDevice = async (nextDevice: string) => {
    if (isDraftMode) return;
    setMoveError(null);
    try {
      if (room > 1) {
        await api.http.post(`/api/threads/${room}/move-device`, { device: nextDevice });
        await Promise.all([
          queryClient.invalidateQueries({ queryKey: queryKeys.allStates }),
          queryClient.invalidateQueries({ queryKey: queryKeys.roomTarget(room) }),
          queryClient.invalidateQueries({ queryKey: queryKeys.roomPicker(room) }),
          queryClient.invalidateQueries({ queryKey: queryKeys.thread(room) }),
        ]);
      } else if (nextDevice === "server") {
        await setTarget.mutateAsync(autoTargetChange());
      } else {
        await setTarget.mutateAsync({ target: { machine: nextDevice, cwd: "~/" }, serverOnce: false });
      }
    } catch (err) {
      setMoveError(err instanceof Error ? err.message : "Could not move session");
      throw err;
    }
  };

  const errorMessage = moveError ?? changePicker.error?.message ?? checkUsage.error?.message ?? setTarget.error?.message ?? null;

  return (
    <Modal visible={visible} transparent animationType="slide" onRequestClose={close} statusBarTranslucent navigationBarTranslucent>
      <Pressable style={styles.backdrop} onPress={close} accessibilityLabel="Close" accessibilityRole="button" />
      <View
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
        <View style={[styles.header, { paddingHorizontal: spacing.lg, paddingBottom: spacing.sm, borderBottomColor: colors.border }]}>
          <View style={styles.headerText}>
            <Text variant="headline" numberOfLines={1}>
              {`Runtime in ${roomName}`}
            </Text>
            <Text variant="footnote" tone="secondary" numberOfLines={2}>
              {"Target, model, and provider for this channel\u2019s next message."}
            </Text>
          </View>
          <Pressable
            onPress={close}
            accessibilityRole="button"
            accessibilityLabel="Done"
            hitSlop={8}
            style={({ pressed }) => [
              styles.doneBtn,
              { backgroundColor: colors.surfaceRaised, borderRadius: radius.pill, opacity: pressed ? 0.65 : 1 },
            ]}
          >
            <Text variant="footnote" weight="600" tone="secondary">
              Done
            </Text>
          </Pressable>
        </View>

        <ScrollView keyboardShouldPersistTaps="handled" contentContainerStyle={{ paddingBottom: spacing.sm }}>
          <View style={{ gap: spacing.lg, paddingTop: spacing.md }}>
            <View style={{ gap: spacing.xs }}>
              <View style={{ paddingHorizontal: spacing.lg }}>
                <SectionHeading>Model</SectionHeading>
              </View>
              {effectivePickerPage ? (
                <ModelPicker
                  page={effectivePickerPage}
                  busy={!isDraftMode && changePicker.isPending}
                  currentDevice={currentDevice}
                  isRunningThread={!isDraftMode && isRunningThread}
                  onSelect={(selection) => {
                    if (onDraftSelectionChange) {
                      onDraftSelectionChange(selection);
                      return;
                    }
                    changePicker.mutate({ selection });
                  }}
                  onFavorites={(favorites) => changePicker.mutate({ favorites })}
                  onModelOrder={(modelOrder) => changePicker.mutate({ modelOrder })}
                  onHiddenModels={(hiddenModels) => changePicker.mutate({ hiddenModels })}
                  onMoveDevice={!isDraftMode ? handleMoveDevice : undefined}
                  onAddModelsPath={
                    onAddModelsPath
                      ? (pathId) => {
                          close();
                          onAddModelsPath(pathId);
                        }
                      : undefined
                  }
                />
              ) : picker.isError ? (
                <Text variant="footnote" tone="danger" style={{ paddingHorizontal: spacing.lg }}>
                  {picker.error.message}
                </Text>
              ) : (
                <ActivityIndicator color={colors.accent} style={{ padding: spacing.md }} />
              )}

              {effectivePickerPage && !isDraftMode ? (
                <View style={{ paddingHorizontal: spacing.lg, paddingTop: spacing.xs, gap: spacing.xs }}>
                  <Button
                    label="Start afresh"
                    icon="refresh"
                    variant="secondary"
                    loading={changePicker.isPending}
                    onPress={() => {
                      inBackground(Haptics.selectionAsync(), "RuntimeSheet: startAfresh");
                      changePicker.mutate({ startAfresh: true });
                    }}
                  />
                  <Text variant="caption" tone="secondary">
                    Starts a new provider session on the next turn without carrying over continuation state.
                  </Text>
                </View>
              ) : null}
            </View>

            <View style={[styles.divider, { backgroundColor: colors.border, marginHorizontal: spacing.lg }]} />

            <ProviderStatusSection
              runtime={activeRuntime}
              isLoading={providers.isLoading || pools.isLoading}
              errorMessage={providers.isError ? providers.error.message : null}
              checkingUsage={checkUsage.isPending}
              onCheckUsage={() => {
                inBackground(Haptics.selectionAsync(), "RuntimeSheet: checkUsage");
                checkUsage.mutate();
              }}
              onOpenPool={
                onOpenPool && (activeRuntime?.pool?.id || activeRuntime?.pickerPool?.id)
                  ? () => {
                      const poolId = activeRuntime?.pool?.id ?? activeRuntime?.pickerPool?.id;
                      if (!poolId) return;
                      close();
                      onOpenPool(poolId);
                    }
                  : undefined
              }
              onOpenFailoverHistory={
                onOpenFailoverHistory
                  ? () => {
                      const pool = activeRuntime?.pool?.id ?? activeRuntime?.pickerPool?.id;
                      const instance = activeRuntime?.providerInstance?.id ?? activeRuntime?.pickerInstance?.id;
                      close();
                      onOpenFailoverHistory({ pool, instance });
                    }
                  : undefined
              }
            />

            <View style={[styles.divider, { backgroundColor: colors.border, marginHorizontal: spacing.lg }]} />

            <View style={{ paddingHorizontal: spacing.lg, gap: spacing.sm }}>
              <SectionHeading style={{ paddingHorizontal: 0 }}>Execution target</SectionHeading>
              <View
                style={[
                  styles.card,
                  {
                    backgroundColor: colors.surfaceRaised,
                    borderColor: offline ? colors.warning : colors.border,
                    borderRadius: radius.md,
                    padding: spacing.md,
                    gap: spacing.sm,
                  },
                ]}
              >
                <View style={[styles.rowBetween, { gap: spacing.sm }]}>
                  <View style={[styles.rowCenter, { gap: spacing.sm, flex: 1 }]}>
                    <View
                      style={[
                        styles.statusDot,
                        {
                          backgroundColor: offline ? colors.warning : activeTarget?.online === false ? colors.textTertiary : colors.done,
                        },
                      ]}
                    />
                    <View style={{ flex: 1, gap: 2 }}>
                      <Text variant="callout" weight="600" numberOfLines={1}>
                        {targetLabel}
                      </Text>
                      <Text variant="footnote" tone={offline ? "warning" : "secondary"} numberOfLines={1}>
                        {offline ? "Runner offline \u2014 queued until back online" : targetDetail}
                      </Text>
                    </View>
                  </View>
                  <Pressable
                    onPress={() => {
                      close();
                      onChangeTarget();
                    }}
                    accessibilityRole="button"
                    accessibilityLabel="Change execution target"
                    style={({ pressed }) => [
                      styles.inlineAction,
                      {
                        backgroundColor: colors.surface,
                        borderColor: colors.border,
                        borderRadius: radius.sm,
                        opacity: pressed ? 0.65 : 1,
                      },
                    ]}
                  >
                    <Text variant="footnote" weight="600" tone="accent">
                      Change
                    </Text>
                    <Icon name="chevron-forward" size={14} color={colors.accent} />
                  </Pressable>
                </View>
                {offline ? (
                  <Button
                    label="Answer from the server this time"
                    variant="secondary"
                    loading={setTarget.isPending}
                    onPress={() => setTarget.mutate({ serverOnce: true })}
                  />
                ) : null}
                {setupCandidate ? (
                  <Button label={`Set up on ${setupCandidate.deviceLabel}`} variant="secondary" onPress={() => setSetup(setupCandidate)} />
                ) : null}
              </View>
            </View>
          </View>

          {errorMessage ? (
            <Text variant="footnote" tone="danger" style={{ paddingHorizontal: spacing.lg, paddingTop: spacing.md }}>
              {errorMessage}
            </Text>
          ) : null}
        </ScrollView>
      </View>
      <EngineSetupSheet target={visible ? setup : null} room={room} roomTarget={targetPage.data?.target} onClose={() => setSetup(null)} />
    </Modal>
  );
}

function ProviderStatusSection({
  runtime,
  isLoading,
  errorMessage,
  checkingUsage,
  onCheckUsage,
  onOpenPool,
  onOpenFailoverHistory,
}: {
  runtime: ActiveRuntime | null;
  isLoading: boolean;
  errorMessage: string | null;
  checkingUsage: boolean;
  onCheckUsage: () => void;
  onOpenPool?: () => void;
  onOpenFailoverHistory?: () => void;
}) {
  const { colors, radius, spacing } = useTheme();
  const supportsUsage = runtime?.supportsUsage ?? false;

  if (isLoading && !runtime) {
    return (
      <View style={{ paddingHorizontal: spacing.lg, gap: spacing.xs }}>
        <SectionHeading style={{ paddingHorizontal: 0 }}>Provider &amp; pool</SectionHeading>
        <ActivityIndicator color={colors.accent} style={{ padding: spacing.md }} />
      </View>
    );
  }
  if (errorMessage && !runtime) {
    return (
      <View style={{ paddingHorizontal: spacing.lg, gap: spacing.xs }}>
        <SectionHeading style={{ paddingHorizontal: 0 }}>Provider &amp; pool</SectionHeading>
        <Text variant="footnote" tone="danger">
          {errorMessage}
        </Text>
      </View>
    );
  }
  if (!runtime) return null;

  const badgeInstance = runtime.providerInstance ?? runtime.pickerInstance;
  const limited = isProviderLimited(runtime.limitedUntil);
  const limitedLabel = formatLimitedUntil(runtime.limitedUntil);
  const poolLabel = runtime.pool?.label ?? runtime.pickerPool?.label;
  const poolExhausted = Boolean(
    runtime.pool &&
    runtime.pool.enabled &&
    runtime.pool.members.length > 0 &&
    runtime.pool.members.every((m) => !m.enabled || !m.canWork || isProviderLimited(m.limitedUntil)),
  );
  const auth = runtime.providerInstance?.health.auth ?? runtime.pickerInstance?.auth ?? "unknown";
  const authTone = limited || auth === "unauthenticated" ? "warning" : auth === "authenticated" ? "done" : "muted";
  const authText = limited
    ? (limitedLabel ?? "Cooldown")
    : auth === "authenticated"
      ? "Ready"
      : auth === "unauthenticated"
        ? "Needs sign-in"
        : "Unknown";

  return (
    <View style={{ paddingHorizontal: spacing.lg, gap: spacing.sm }}>
      <View style={[styles.rowBetween, { gap: spacing.sm }]}>
        <SectionHeading style={{ paddingHorizontal: 0 }}>{supportsUsage ? "Provider & usage" : "Provider & pool"}</SectionHeading>
        <View style={[styles.rowCenter, { gap: spacing.sm }]}>
          {supportsUsage ? (
            <Pressable
              onPress={onCheckUsage}
              disabled={checkingUsage}
              accessibilityRole="button"
              accessibilityLabel="Refresh Claude quota"
              style={({ pressed }) => [styles.actionTextBtn, { opacity: pressed || checkingUsage ? 0.6 : 1 }]}
            >
              {checkingUsage ? (
                <ActivityIndicator size="small" color={colors.accent} />
              ) : (
                <Icon name="refresh" size={14} color={colors.accent} />
              )}
              <Text variant="footnote" weight="600" tone="accent">
                Refresh
              </Text>
            </Pressable>
          ) : null}
          {onOpenFailoverHistory ? (
            <Pressable
              onPress={onOpenFailoverHistory}
              accessibilityRole="button"
              accessibilityLabel="View failover history"
              style={({ pressed }) => [styles.actionTextBtn, { opacity: pressed ? 0.6 : 1 }]}
            >
              <Text variant="footnote" weight="600" tone="accent">
                History
              </Text>
              <Icon name="chevron-forward" size={14} color={colors.accent} />
            </Pressable>
          ) : null}
        </View>
      </View>

      <View
        style={[
          styles.card,
          {
            backgroundColor: colors.surfaceRaised,
            borderColor: limited ? colors.danger : colors.border,
            borderRadius: radius.md,
            padding: spacing.md,
            gap: spacing.sm,
          },
        ]}
      >
        <View style={[styles.rowBetween, { gap: spacing.xs }]}>
          <View style={[styles.rowCenter, { gap: spacing.xs, flex: 1 }]}>
            {badgeInstance ? <ProviderBadge instance={badgeInstance} size={24} /> : null}
            <View style={{ flex: 1 }}>
              <Text variant="callout" weight="600" numberOfLines={1}>
                {runtime.label ?? "Provider"}
              </Text>
              {runtime.descriptor?.label || runtime.driver ? (
                <Text variant="caption" tone="secondary" numberOfLines={1}>
                  {runtime.descriptor?.label ?? runtime.driver}
                </Text>
              ) : null}
            </View>
          </View>
          <Chip label={authText} tone={authTone} />
        </View>

        {runtime.limitedWhy && limited ? (
          <Text variant="footnote" tone="danger">
            {runtime.limitedWhy}
          </Text>
        ) : runtime.providerInstance?.health.authDetail ? (
          <Text variant="footnote" tone="secondary">
            {runtime.providerInstance.health.authDetail}
          </Text>
        ) : null}

        {supportsUsage && (runtime.used5h != null || runtime.used7d != null) ? (
          <View style={{ gap: spacing.xs }}>
            {runtime.used5h != null ? (
              <UsageMeterRow label="5h" used={runtime.used5h} color={barColor(meterFillColor(runtime.used5h), colors)} />
            ) : null}
            {runtime.used7d != null ? (
              <UsageMeterRow label="7d" used={runtime.used7d} color={barColor(meterFillColor(runtime.used7d), colors)} />
            ) : null}
          </View>
        ) : null}

        {poolLabel ? (
          <Pressable
            onPress={onOpenPool}
            disabled={!onOpenPool}
            accessibilityRole={onOpenPool ? "button" : undefined}
            style={({ pressed }) => [
              styles.rowBetween,
              {
                borderTopWidth: StyleSheet.hairlineWidth,
                borderTopColor: colors.border,
                paddingTop: spacing.xs + 2,
                opacity: pressed && onOpenPool ? 0.7 : 1,
              },
            ]}
          >
            <View style={{ flex: 1, gap: 2 }}>
              <Text variant="footnote" weight="600">
                {`Pool · ${poolLabel}`}
              </Text>
              <Text variant="caption" tone={poolExhausted ? "danger" : "secondary"}>
                {poolExhausted ? "All pool members are currently cooling down" : "Automatic failover enabled"}
              </Text>
            </View>
            {onOpenPool ? <Icon name="chevron-forward" size={14} color={colors.accent} /> : null}
          </Pressable>
        ) : null}
      </View>
    </View>
  );
}

function UsageMeterRow({ label, used, color }: { label: string; used: number; color: string }) {
  const clamped = Math.min(Math.max(used, 0), 100);
  return (
    <View style={{ gap: 3 }}>
      <View style={styles.rowBetween}>
        <Text variant="caption" tone="secondary" weight="600">
          {`${label} \u00b7 ${Math.round(clamped)}%`}
        </Text>
      </View>
      <ProgressBar value={clamped / 100} color={color} label={`${label} quota ${Math.round(clamped)}%`} />
    </View>
  );
}

const styles = StyleSheet.create({
  backdrop: { flex: 1, backgroundColor: "rgba(0,0,0,0.35)" },
  sheet: { maxHeight: "86%" },
  header: {
    flexDirection: "row",
    alignItems: "flex-start",
    justifyContent: "space-between",
    gap: 12,
    borderBottomWidth: StyleSheet.hairlineWidth,
  },
  headerText: { flex: 1, gap: 2 },
  doneBtn: { paddingHorizontal: 12, paddingVertical: 6 },
  divider: { height: StyleSheet.hairlineWidth },
  card: { borderWidth: StyleSheet.hairlineWidth },
  rowBetween: { flexDirection: "row", alignItems: "center", justifyContent: "space-between" },
  rowCenter: { flexDirection: "row", alignItems: "center" },
  statusDot: { width: 8, height: 8, borderRadius: 4 },
  inlineAction: {
    flexDirection: "row",
    alignItems: "center",
    gap: 2,
    paddingHorizontal: 10,
    paddingVertical: 6,
    borderWidth: StyleSheet.hairlineWidth,
  },
  actionTextBtn: { flexDirection: "row", alignItems: "center", gap: 4, paddingVertical: 4 },
});
