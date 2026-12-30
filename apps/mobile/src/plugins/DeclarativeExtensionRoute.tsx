import { HOST_HTTP_TOKEN, type HostHttpClient } from "@opensecond/client-kernel";
import type { DeclarativeViewProvider } from "@opensecond/client-kernel/ui";
import { useEffect, useMemo } from "react";
import { ScrollView, StyleSheet } from "react-native";
import { inBackground } from "@/log";
import { useTheme } from "@/theme";
import { DeclarativeExtensionView } from "./DeclarativeExtensionView";
import type { MobilePluginRouteComponent, MobilePluginRouteComponentProps } from "./tokens";

export interface RefreshableExtensionStore {
  shouldFetch(http: HostHttpClient): boolean;
  refresh(httpOverride?: HostHttpClient): Promise<void>;
}

/** Creates a lazy Mobile route screen that binds a framework-neutral extension store to `<DeclarativeExtensionView>`. */
export function createDeclarativeExtensionRoute<TStore extends RefreshableExtensionStore>(
  testIdPrefix: string,
  createStore: (getHttp: () => HostHttpClient | undefined) => TStore,
  createProvider: (store: TStore, getHttp: () => HostHttpClient | undefined) => DeclarativeViewProvider,
): MobilePluginRouteComponent {
  return function DeclarativeExtensionRoute({ kernel }: MobilePluginRouteComponentProps) {
    const { colors, spacing } = useTheme();
    const store = useMemo(() => createStore(() => kernel.getService(HOST_HTTP_TOKEN)), [kernel]);
    const provider = useMemo(() => createProvider(store, () => kernel.getService(HOST_HTTP_TOKEN)), [kernel, store]);

    useEffect(() => {
      const http = kernel.getService(HOST_HTTP_TOKEN);
      if (!http || !store.shouldFetch(http)) return;
      inBackground(store.refresh(http), `${testIdPrefix}: initial refresh`);
    }, [kernel, store]);

    return (
      <ScrollView
        testID={`${testIdPrefix}-route`}
        style={{ backgroundColor: colors.surface }}
        contentContainerStyle={[styles.content, { padding: spacing.lg }]}
      >
        <DeclarativeExtensionView provider={provider} testID={`${testIdPrefix}-declarative-view`} />
      </ScrollView>
    );
  };
}

const styles = StyleSheet.create({
  content: { flexGrow: 1 },
});
