import { HOST_HTTP_TOKEN } from "@opensecond/client-kernel";
import { createHealthSummaryStore } from "@opensecond/ext-health/store";
import { createHealthDeclarativeViewProvider } from "@opensecond/ext-health/view";
import { useEffect, useMemo } from "react";
import { ScrollView, StyleSheet } from "react-native";
import { inBackground } from "@/log";
import { useTheme } from "@/theme";
import { DeclarativeExtensionView } from "../DeclarativeExtensionView";
import type { MobilePluginRouteComponentProps } from "../tokens";

/** Lazy extension route rendering the shared Health declarative summary and configuration view. */
export function HealthDetailsRoute({ kernel }: MobilePluginRouteComponentProps) {
  const { colors, spacing } = useTheme();
  const store = useMemo(() => createHealthSummaryStore(() => kernel.getService(HOST_HTTP_TOKEN)), [kernel]);
  const provider = useMemo(
    () =>
      createHealthDeclarativeViewProvider({
        store,
        surface: "settings",
        getHttp: () => kernel.getService(HOST_HTTP_TOKEN),
      }),
    [kernel, store],
  );

  useEffect(() => {
    const http = kernel.getService(HOST_HTTP_TOKEN);
    if (!http || !store.shouldFetch(http)) return;
    inBackground(store.refresh(http), "HealthDetailsRoute: initial refresh");
  }, [kernel, store]);

  return (
    <ScrollView
      testID="health-details-route"
      style={{ backgroundColor: colors.surface }}
      contentContainerStyle={[styles.content, { padding: spacing.lg }]}
    >
      <DeclarativeExtensionView provider={provider} testID="health-declarative-view" />
    </ScrollView>
  );
}

const styles = StyleSheet.create({
  content: { flexGrow: 1 },
});
