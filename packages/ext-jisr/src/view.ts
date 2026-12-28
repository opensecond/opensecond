import type { JisrConfigUpdateRequest, JisrConfigView } from "@opensecond/api-types";
import type { HostHttpClient } from "@opensecond/client-kernel";
import type {
  DeclarativeViewProvider,
  ExtensionViewActionEvent,
  ExtensionViewDocument,
  ExtensionViewNode,
  ExtensionViewTone,
} from "@opensecond/client-kernel/ui";
import { createJisrClient } from "./api";
import {
  formatJisrConnectorsRatioLabel,
  formatJisrModeLabel,
  formatJisrWebhooksRatioLabel,
  getJisrStatusBadges,
  hasDegradedJisrConnectors,
  type JisrBadgeTone,
} from "./model";
import type { JisrStatusSnapshot, JisrStatusStore } from "./store";

/** Canonical action IDs emitted by Jisr declarative views. */
export const JISR_VIEW_ACTIONS = {
  refresh: "refresh",
  toggleEnabled: "toggle_enabled",
  toggleInjectTurnContext: "toggle_inject_turn_context",
  toggleBackgroundPolling: "toggle_background_polling",
} as const;

/** Union of action IDs emitted by Jisr declarative views. */
export type JisrViewActionId = (typeof JISR_VIEW_ACTIONS)[keyof typeof JISR_VIEW_ACTIONS];

/** Pure snapshot input accepted by [`buildJisrSettingsView`]. */
export interface JisrViewState extends JisrStatusSnapshot {
  readonly disabled?: boolean;
}

/** Options wiring a [`JisrStatusStore`] and host callbacks into a [`DeclarativeViewProvider`]. */
export interface JisrDeclarativeViewProviderOptions {
  readonly store: JisrStatusStore;
  readonly disabled?: boolean;
  readonly getHttp?: () => HostHttpClient | undefined;
  readonly onRefresh?: () => void | Promise<void>;
  readonly onUpdateConfig?: (patch: JisrConfigUpdateRequest) => void | JisrConfigView | Promise<void | JisrConfigView>;
}

function mapBadgeTone(tone: JisrBadgeTone): ExtensionViewTone {
  return tone === "accent" ? "neutral" : tone;
}

/** Builds a pure JSON-serializable declarative settings view for the Jisr extension. */
export function buildJisrSettingsView(state: JisrViewState): ExtensionViewDocument {
  const { status, loading, error } = state;
  const controlsDisabled = Boolean(state.disabled) || !status;
  const nodes: ExtensionViewNode[] = [];

  if (error) {
    nodes.push({
      kind: "notice",
      id: "jisr-error",
      tone: "danger",
      title: "Could not load Jisr status",
      body: error,
      action: { id: JISR_VIEW_ACTIONS.refresh, label: "Retry", variant: "secondary", loading },
    });
  } else if (!status && loading) {
    nodes.push({
      kind: "notice",
      id: "jisr-loading",
      tone: "neutral",
      title: "Loading Jisr status…",
    });
  }

  const overviewChildren: ExtensionViewNode[] = [
    {
      kind: "kpi_grid",
      id: "jisr-kpis",
      items: [
        { id: "mode", label: "Mode", value: status ? formatJisrModeLabel(status.config) : "—", tone: "neutral" },
        {
          id: "connectors",
          label: "Connectors",
          value: status ? formatJisrConnectorsRatioLabel(status.connectors) : "—",
          tone: status && hasDegradedJisrConnectors(status.connectors) ? (status.connectors.downCount > 0 ? "danger" : "warn") : "neutral",
        },
        {
          id: "events",
          label: "Events",
          value: status ? String(status.storedEventsCount) : "—",
          tone: "neutral",
        },
        {
          id: "webhooks",
          label: "Webhooks",
          value: status ? formatJisrWebhooksRatioLabel(status.telemetry) : "—",
          tone: "neutral",
        },
      ],
    },
  ];

  if (status && hasDegradedJisrConnectors(status.connectors)) {
    const downCount = status.connectors.downCount;
    const warnCount = status.connectors.warnCount;
    overviewChildren.push({
      kind: "notice",
      id: "jisr-degraded-connectors",
      tone: downCount > 0 ? "danger" : "warn",
      title: "Connector health degraded",
      body: `${warnCount} warning · ${downCount} down`,
    });
  }

  nodes.push({
    kind: "section",
    id: "jisr-overview",
    title: "Jisr Bridges",
    subtitle: "Strictly inbound-only external connector bridge, connector health status, and webhook telemetry.",
    badge: status ? formatJisrModeLabel(status.config) : "Pending",
    action: { id: JISR_VIEW_ACTIONS.refresh, label: "Refresh", variant: "secondary", loading },
    children: overviewChildren,
  });

  nodes.push({
    kind: "section",
    id: "jisr-config",
    title: "Bridge Controls",
    children: [
      {
        kind: "toggle_row",
        id: "enabled",
        label: "Connector bridge",
        description: "Ingest configured inbound connectors.",
        checked: status?.config.enabled ?? false,
        disabled: controlsDisabled,
        actionId: JISR_VIEW_ACTIONS.toggleEnabled,
      },
      {
        kind: "toggle_row",
        id: "inject-turn-context",
        label: "Turn context",
        description: "Inject recent signals before turns.",
        checked: status?.config.injectTurnContext ?? false,
        disabled: controlsDisabled,
        actionId: JISR_VIEW_ACTIONS.toggleInjectTurnContext,
      },
      {
        kind: "toggle_row",
        id: "background-polling",
        label: "Background polling",
        description: "Poll enabled connectors periodically when webhooks are delayed.",
        checked: status?.config.backgroundPolling ?? false,
        disabled: controlsDisabled,
        actionId: JISR_VIEW_ACTIONS.toggleBackgroundPolling,
      },
    ],
  });

  if (status) {
    nodes.push({
      kind: "section",
      id: "jisr-status",
      title: "Bridge Status",
      children: [
        ...getJisrStatusBadges(status).map((badge): ExtensionViewNode => ({
          kind: "metric_row",
          id: `jisr-badge-${badge.key}`,
          label: badge.key,
          value: badge.label,
          tone: mapBadgeTone(badge.tone),
        })),
        {
          kind: "metric_row",
          id: "jisr-poller",
          label: "Poller",
          value: status.pollerActive ? "Active" : "Idle",
          detail: `${status.telemetry.syncRuns} sync runs · ${status.telemetry.syncFailures} failures`,
          tone: status.telemetry.syncFailures > 0 ? "warn" : status.pollerActive ? "success" : "neutral",
        },
      ],
    });
  }

  return {
    id: "jisr.settings",
    title: "Jisr Bridges",
    nodes,
  };
}

/** Creates a framework-neutral [`DeclarativeViewProvider`] backed by a [`JisrStatusStore`]. */
export function createJisrDeclarativeViewProvider(options: JisrDeclarativeViewProviderOptions): DeclarativeViewProvider {
  const { store, disabled = false, getHttp, onRefresh, onUpdateConfig } = options;
  let cachedSnapshot: JisrStatusSnapshot | null = null;
  let cachedViewDoc: ExtensionViewDocument | null = null;

  const getDocument = (): ExtensionViewDocument => {
    const snap = store.getSnapshot();
    if (cachedSnapshot === snap && cachedViewDoc !== null) {
      return cachedViewDoc;
    }
    const viewState: JisrViewState = disabled ? { ...snap, disabled: true } : snap;
    const nextDoc = buildJisrSettingsView(viewState);
    cachedSnapshot = snap;
    cachedViewDoc = nextDoc;
    return nextDoc;
  };

  const applyConfigPatch = async (patch: JisrConfigUpdateRequest): Promise<void> => {
    if (onUpdateConfig) {
      const updated = await onUpdateConfig(patch);
      if (updated) {
        store.setConfig(updated);
      }
      return;
    }
    const http = getHttp?.();
    if (!http) return;
    const updated = await createJisrClient(http).updateConfig(patch);
    store.setConfig(updated);
  };

  const onAction = (event: ExtensionViewActionEvent): void | Promise<void> => {
    const current = store.getSnapshot().status;
    switch (event.actionId) {
      case JISR_VIEW_ACTIONS.refresh: {
        if (onRefresh) return onRefresh();
        const http = getHttp?.();
        return http ? store.refresh(http) : undefined;
      }
      case JISR_VIEW_ACTIONS.toggleEnabled: {
        const next = typeof event.value === "boolean" ? event.value : !(current?.config.enabled ?? false);
        return applyConfigPatch({ enabled: next });
      }
      case JISR_VIEW_ACTIONS.toggleInjectTurnContext: {
        const next = typeof event.value === "boolean" ? event.value : !(current?.config.injectTurnContext ?? false);
        return applyConfigPatch({ injectTurnContext: next });
      }
      case JISR_VIEW_ACTIONS.toggleBackgroundPolling: {
        const next = typeof event.value === "boolean" ? event.value : !(current?.config.backgroundPolling ?? false);
        return applyConfigPatch({ backgroundPolling: next });
      }
      default:
        return;
    }
  };

  return {
    subscribe: (listener) => store.subscribe(listener),
    getDocument,
    onAction,
  };
}
