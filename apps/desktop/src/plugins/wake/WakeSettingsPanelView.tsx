import { useMemo } from "react";
import type { WakeSummarySnapshot, WakeSummaryStore } from "@opensecond/ext-wake/store";
import { WAKE_VIEW_ACTIONS, createWakeDeclarativeViewProvider } from "@opensecond/ext-wake/view";
import type { OpenSecondApiClient } from "@/api/client.ts";
import type { PluginLiveEvent } from "@/api/types.ts";
import { DeclarativeExtensionView } from "@/plugins/DeclarativeExtensionView.tsx";
import { getDesktopHostHttpForClient } from "@/plugins/hostHttp.ts";
import { desktopWakeSummaryStore } from "@/plugins/kernel.ts";
import type { PluginSlotComponentProps } from "@/plugins/registry.ts";
import { useExtensionSummaryStore } from "@/plugins/useExtensionSummaryStore.ts";
import { useWorkspace } from "@/state/WorkspaceContext.tsx";

const EMPTY_EVENTS: readonly PluginLiveEvent[] = [];
const WAKE_SEGMENTED_FIELDS = ["wake-mode"] as const;
const WAKE_NODE_TEST_IDS: Readonly<Record<string, string>> = {
  "wake-mode": "wake-mode-control",
  "wake-fit": "wake-fit-panel",
};
const WAKE_ACTION_TEST_IDS: Readonly<Record<string, string>> = {
  [WAKE_VIEW_ACTIONS.applyFit]: "wake-fit-apply-btn",
};

/** Clears cached Wake summary state (for test isolation). */
export function resetWakeSummaryCache(): void {
  desktopWakeSummaryStore.reset();
}

function sanitizeWakeStore(store: WakeSummaryStore): WakeSummaryStore {
  let lastRaw: WakeSummarySnapshot | null = null;
  let lastOut: WakeSummarySnapshot | null = null;
  return {
    ...store,
    getSnapshot(): WakeSummarySnapshot {
      const snap = store.getSnapshot();
      if (snap === lastRaw && lastOut !== null) return lastOut;
      const next = snap.summary && (!snap.summary.config || !snap.summary.score) ? { ...snap, summary: null } : snap;
      lastRaw = snap;
      lastOut = next;
      return next;
    },
  };
}

function WakeSettingsPanelBody({ client, events }: { client: OpenSecondApiClient; events: readonly PluginLiveEvent[] }) {
  useExtensionSummaryStore("wake", desktopWakeSummaryStore, events);

  const provider = useMemo(
    () =>
      createWakeDeclarativeViewProvider({
        store: sanitizeWakeStore(desktopWakeSummaryStore),
        getHttp: () => getDesktopHostHttpForClient(client),
      }),
    [client],
  );

  return (
    <DeclarativeExtensionView
      testId="wake-settings-panel"
      provider={provider}
      segmentedFieldIds={WAKE_SEGMENTED_FIELDS}
      nodeTestIdMap={WAKE_NODE_TEST_IDS}
      actionTestIdMap={WAKE_ACTION_TEST_IDS}
    />
  );
}

/** Lazy Wake Active / Shadow / Off gate configuration, scoreboard, and fit/apply panel. */
export function WakeSettingsPanel(props?: Partial<PluginSlotComponentProps>) {
  const client = useWorkspace((s) => s.getClient());
  if (!client || typeof client.getWakeSummary !== "function") return null;
  return <WakeSettingsPanelBody client={client} events={props?.events ?? EMPTY_EVENTS} />;
}

export default WakeSettingsPanel;
