import { useNavigation } from "@react-navigation/native";
import { useEffect, useState } from "react";
import { Linking, Pressable, StyleSheet, View, type LayoutChangeEvent } from "react-native";
import { OPENSECOND_DOWNLOAD_URL } from "@/config";
import { inBackground } from "@/log";
import { fallbackStore, probeInternetConnectivity, syncQueueStore } from "@/services";
import { connectionDiagnosis, offlineReason } from "@/state/connection";
import { useConnection, useDiary, useFallback, useLite, usePrefs, useSession, useSyncQueue } from "@/state/hooks";
import { pendingSyncCount } from "@/state/syncQueue";
import { useTheme } from "@/theme";
import { Button, Icon, Text } from "@/ui";
import { formatServerHost, resolveConnectionStatus, type ConnectionPillState } from "./connectionStatus";

/** Subscribes to live session, Lite, fallback, device, and local sync queue state for the unified status pill. */
export function useConnectionStatus(targetOfflineName?: string | null, targetWaiting?: boolean): ConnectionPillState | null {
  const hasServer = useSession((s) => s.serverUrl !== null);
  const serverUrl = useSession((s) => s.serverUrl);
  const fallbackUrl = useSession((s) => s.fallback?.url);
  const mobileFirstLite = useLite((s) => s.mobileFirstMode);
  const diagnosis = useConnection(connectionDiagnosis);
  const offline = useConnection(offlineReason);
  const onFallback = useFallback((s) => s.using === "fallback");
  const fallbackChecking = useFallback((s) => s.checking);
  const fallbackStillDown = useFallback((s) => s.stillDown);
  const homeName = usePrefs((s) => s.homeDeviceName) ?? "Home";
  const queueItems = useSyncQueue((s) => s.items);
  const flushing = useSyncQueue((s) => s.flushing);
  const lastSynced = useSyncQueue((s) => s.lastSynced);
  const diaryBook = useDiary((s) => s.book);
  const queuedCount = pendingSyncCount(queueItems, diaryBook);

  return resolveConnectionStatus({
    hasServer,
    mobileFirstLite,
    diagnosis,
    offline,
    onFallback,
    fallbackChecking,
    fallbackStillDown,
    fallbackHost: formatServerHost(fallbackUrl),
    serverHost: formatServerHost(serverUrl),
    homeName,
    targetOfflineName,
    targetWaiting,
    queuedCount,
    flushing,
    lastSynced: lastSynced?.count ?? 0,
  });
}

export interface ConnectionPillProps {
  targetOfflineName?: string | null;
  targetWaiting?: boolean;
  busy?: boolean;
  onRetry?: () => void;
  onServerOnce?: () => void;
  onChangeTarget?: () => void;
  onHeightChange?: (height: number) => void;
}

function pillColors(state: ConnectionPillState, colors: ReturnType<typeof useTheme>["colors"]) {
  if (state.tone === "warning") return { accent: colors.warning, border: colors.warning };
  if (state.tone === "done") return { accent: colors.done, border: colors.done };
  return { accent: colors.accent, border: colors.accent };
}

/**
 * Unified expandable status pill replacing separate offline, fallback, and paused-target banners.
 * Displays a calm one-line status and expands inline with sync status, always-on tips, and contextual actions.
 */
export function ConnectionPill({
  targetOfflineName,
  targetWaiting,
  busy = false,
  onRetry,
  onServerOnce,
  onChangeTarget,
  onHeightChange,
}: ConnectionPillProps) {
  const { colors, radius, spacing } = useTheme();
  const navigation = useNavigation();
  const status = useConnectionStatus(targetOfflineName, targetWaiting);
  const [expandedKind, setExpandedKind] = useState<ConnectionPillState["kind"] | null>(null);
  const expanded = status !== null && expandedKind === status.kind;

  useEffect(() => {
    if (!status) onHeightChange?.(0);
  }, [status, onHeightChange]);

  if (!status) return null;

  const palette = pillColors(status, colors);
  const { actions } = status;

  const onLayout = (e: LayoutChangeEvent) => {
    onHeightChange?.(Math.ceil(e.nativeEvent.layout.height));
  };

  return (
    <View onLayout={onLayout} style={{ paddingHorizontal: spacing.lg, paddingTop: spacing.xs, paddingBottom: spacing.xs }}>
      <Pressable
        onPress={() => setExpandedKind((prev) => (prev === status.kind ? null : status.kind))}
        testID="connection-status-pill"
        accessibilityRole="button"
        accessibilityLabel={status.pillText}
        accessibilityState={{ expanded }}
        style={({ pressed }) => [
          styles.pill,
          {
            backgroundColor: colors.surface,
            borderColor: palette.border,
            borderRadius: radius.pill,
            paddingHorizontal: spacing.md,
            paddingVertical: spacing.xs + 2,
            gap: spacing.xs + 2,
            opacity: pressed ? 0.78 : 1,
          },
        ]}
      >
        <Icon name={status.icon} size={15} color={palette.accent} weight="duotone" />
        <Text variant="footnote" weight="600" numberOfLines={1} style={styles.pillLabel}>
          {status.pillText}
        </Text>
        <Icon name={expanded ? "chevron-up" : "chevron-down"} size={14} color={colors.textSecondary} />
      </Pressable>

      {expanded ? (
        <View
          testID="connection-status-details"
          style={[
            styles.details,
            {
              backgroundColor: colors.surface,
              borderColor: colors.border,
              borderRadius: radius.lg,
              padding: spacing.md,
              marginTop: spacing.xs,
              gap: spacing.sm,
            },
          ]}
        >
          <Text variant="callout" weight="600">
            {status.title}
          </Text>
          <Text variant="footnote" tone="secondary">
            {status.detail}
          </Text>
          {status.tip ? (
            <View
              style={[
                styles.tipBox,
                {
                  backgroundColor: colors.accentSoft,
                  borderRadius: radius.md,
                  paddingHorizontal: spacing.sm + 2,
                  paddingVertical: spacing.xs + 2,
                  gap: spacing.xs,
                },
              ]}
            >
              <Icon name="hardware-chip-outline" size={14} color={colors.accent} weight="duotone" />
              <Text variant="caption" tone="accent" style={styles.fill}>
                {status.tip}
              </Text>
            </View>
          ) : null}

          <View style={[styles.actionsRow, { gap: spacing.xs }]}>
            {actions.showRetry && onRetry ? (
              <Button
                label="Retry"
                variant="secondary"
                onPress={() => {
                  inBackground(probeInternetConnectivity(true), "ConnectionPill: probe internet");
                  onRetry();
                }}
              />
            ) : null}
            {actions.showTryPrimary ? (
              <Button
                label="Try Home"
                variant="secondary"
                onPress={() => inBackground(fallbackStore.getState().tryAgain(), "ConnectionPill: tryPrimary")}
              />
            ) : null}
            {actions.showServerOnce && onServerOnce ? (
              <Button label="Run once on Home" variant="secondary" onPress={onServerOnce} loading={busy} />
            ) : null}
            {actions.showChangeTarget && onChangeTarget ? (
              <Button label="Switch device" variant="secondary" onPress={onChangeTarget} />
            ) : null}
            {actions.showFlushNow ? (
              <Button
                label="Sync now"
                variant="secondary"
                onPress={() => inBackground(syncQueueStore.getState().flush(), "ConnectionPill: flush")}
              />
            ) : null}
            {actions.showLinkComputer ? (
              <Button label="Link a computer" icon="qr-code-outline" onPress={() => navigation.navigate("AddServer", { role: "server" })} />
            ) : null}
            {actions.showOpenDevices ? (
              <Button label="Devices" variant="secondary" onPress={() => navigation.navigate("Machines")} />
            ) : null}
            {actions.showDownloadLink ? (
              <Button
                label="Download"
                icon="download-outline"
                variant="plain"
                onPress={() => inBackground(Linking.openURL(OPENSECOND_DOWNLOAD_URL), "ConnectionPill: download")}
              />
            ) : null}
            {actions.showDismissSynced ? (
              <Button label="Dismiss" variant="plain" onPress={() => syncQueueStore.getState().clearLastSynced()} />
            ) : null}
          </View>
        </View>
      ) : null}
    </View>
  );
}

const styles = StyleSheet.create({
  pill: {
    flexDirection: "row",
    alignItems: "center",
    alignSelf: "center",
    borderWidth: StyleSheet.hairlineWidth,
    maxWidth: "100%",
  },
  pillLabel: {
    flexShrink: 1,
  },
  details: {
    borderWidth: StyleSheet.hairlineWidth,
  },
  tipBox: {
    flexDirection: "row",
    alignItems: "center",
  },
  fill: {
    flex: 1,
  },
  actionsRow: {
    flexDirection: "row",
    flexWrap: "wrap",
    alignItems: "center",
  },
});
