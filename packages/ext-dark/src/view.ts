import type { DarkConfigUpdateRequest, DarkConfigView } from "@opensecond/api-types";
import type { HostHttpClient } from "@opensecond/client-kernel";
import type {
  DeclarativeViewProvider,
  ExtensionViewActionEvent,
  ExtensionViewDocument,
  ExtensionViewNode,
} from "@opensecond/client-kernel/ui";
import { createDarkClient } from "./api";
import { areDarkIsolationGuaranteesIntact, formatDarkRepliesRatioLabel, formatDarkRoutingLabel, formatDarkSamplingLabel } from "./model";
import type { DarkSummarySnapshot, DarkSummaryStore } from "./store";

/** Canonical action IDs emitted by Dark Room declarative views. */
export const DARK_VIEW_ACTIONS = {
  refresh: "refresh",
  openDarkRoom: "open_dark_room",
  togglePreferLocal: "toggle_prefer_local",
  toggleAllowCloudFallback: "toggle_allow_cloud_fallback",
} as const;

/** Union of action IDs emitted by Dark Room declarative views. */
export type DarkViewActionId = (typeof DARK_VIEW_ACTIONS)[keyof typeof DARK_VIEW_ACTIONS];

/** Pure snapshot input accepted by [`buildDarkSidebarView`]. */
export interface DarkViewState extends DarkSummarySnapshot {
  readonly disabled?: boolean;
}

/** Options wiring a [`DarkSummaryStore`] and host callbacks into a [`DeclarativeViewProvider`]. */
export interface DarkDeclarativeViewProviderOptions {
  readonly store: DarkSummaryStore;
  readonly disabled?: boolean;
  readonly getHttp?: () => HostHttpClient | undefined;
  readonly onRefresh?: () => void | Promise<void>;
  readonly onUpdateConfig?: (patch: DarkConfigUpdateRequest) => void | DarkConfigView | Promise<void | DarkConfigView>;
  readonly onOpenDarkRoom?: () => void | Promise<void>;
}

/** Builds a pure JSON-serializable declarative sidebar section for the Dark Room extension. */
export function buildDarkSidebarView(state: DarkViewState): ExtensionViewDocument {
  const { summary, loading, error } = state;
  const controlsDisabled = Boolean(state.disabled) || !summary;
  const children: ExtensionViewNode[] = [];
  let sectionBadge: string | undefined;

  if (summary) {
    sectionBadge = summary.routing.busy ? "Busy" : summary.config.preferLocal ? "Local-first" : "Cloud-first";
  }

  if (error) {
    children.push({
      kind: "notice",
      id: "dark-sidebar-error",
      tone: "danger",
      title: "Dark Room unavailable",
      body: error,
      action: { id: DARK_VIEW_ACTIONS.refresh, label: "Retry", variant: "ghost", loading },
    });
  } else if (!summary) {
    children.push({
      kind: "notice",
      id: "dark-sidebar-loading",
      tone: "neutral",
      title: loading ? "Checking Dark Room…" : "Dark Room status unavailable",
      action: { id: DARK_VIEW_ACTIONS.refresh, label: "Refresh", variant: "ghost", loading },
    });
  } else {
    const isolationIntact = areDarkIsolationGuaranteesIntact(summary.isolation);
    if (!isolationIntact) {
      children.push({
        kind: "notice",
        id: "dark-isolation-warning",
        tone: "warn",
        title: "Isolation guarantee degraded",
        body: `Inspect ${summary.isolation.isolatedFileName} isolation settings.`,
      });
    }

    children.push(
      {
        kind: "list_row",
        id: "dark-sidebar-routing",
        title: formatDarkRoutingLabel(summary),
        subtitle: formatDarkRepliesRatioLabel(summary.telemetry),
        badge: summary.isolation.isolatedFileName,
        icon: "shield",
        tone: isolationIntact ? "success" : "warn",
        actionId: DARK_VIEW_ACTIONS.openDarkRoom,
      },
      {
        kind: "kpi_grid",
        id: "dark-sidebar-kpis",
        items: [
          {
            id: "isolation",
            label: "Isolation",
            value: isolationIntact ? "Intact" : "Degraded",
            tone: isolationIntact ? "success" : "warn",
          },
          {
            id: "replies",
            label: "Replies",
            value: formatDarkRepliesRatioLabel(summary.telemetry),
            tone: "neutral",
          },
        ],
      },
      {
        kind: "metric_row",
        id: "dark-sidebar-sampling",
        label: "Sampling",
        value: formatDarkSamplingLabel(summary.config),
        detail: summary.isolation.storeInitialized ? "Store active" : "Store uninitialized",
        tone: "neutral",
      },
      {
        kind: "toggle_row",
        id: "prefer-local",
        label: "Prefer local model",
        checked: summary.config.preferLocal,
        disabled: controlsDisabled,
        actionId: DARK_VIEW_ACTIONS.togglePreferLocal,
      },
      {
        kind: "toggle_row",
        id: "allow-cloud-fallback",
        label: "Allow cloud fallback",
        checked: summary.config.allowCloudFallback,
        disabled: controlsDisabled,
        actionId: DARK_VIEW_ACTIONS.toggleAllowCloudFallback,
      },
      {
        kind: "action_row",
        id: "dark-sidebar-actions",
        actions: [{ id: DARK_VIEW_ACTIONS.refresh, label: "Refresh", variant: "ghost", loading }],
      },
    );
  }

  return {
    id: "dark.sidebar",
    title: "Dark Room",
    nodes: [
      {
        kind: "section",
        id: "dark-sidebar-section",
        title: "Dark Room",
        collapsible: true,
        defaultExpanded: true,
        ...(sectionBadge !== undefined ? { badge: sectionBadge } : {}),
        action: { id: DARK_VIEW_ACTIONS.openDarkRoom, label: "Open", variant: "ghost" },
        children,
      },
    ],
  };
}

/** Creates a framework-neutral [`DeclarativeViewProvider`] backed by a [`DarkSummaryStore`]. */
export function createDarkDeclarativeViewProvider(options: DarkDeclarativeViewProviderOptions): DeclarativeViewProvider {
  const { store, disabled = false, getHttp, onRefresh, onUpdateConfig, onOpenDarkRoom } = options;
  let cachedSnapshot: DarkSummarySnapshot | null = null;
  let cachedViewDoc: ExtensionViewDocument | null = null;

  const getDocument = (): ExtensionViewDocument => {
    const snap = store.getSnapshot();
    if (cachedSnapshot === snap && cachedViewDoc !== null) {
      return cachedViewDoc;
    }
    const viewState: DarkViewState = disabled ? { ...snap, disabled: true } : snap;
    const nextDoc = buildDarkSidebarView(viewState);
    cachedSnapshot = snap;
    cachedViewDoc = nextDoc;
    return nextDoc;
  };

  const applyConfigPatch = async (patch: DarkConfigUpdateRequest): Promise<void> => {
    if (onUpdateConfig) {
      const updated = await onUpdateConfig(patch);
      if (updated) {
        store.setConfig(updated);
      }
      return;
    }
    const http = getHttp?.();
    if (!http) return;
    const updated = await createDarkClient(http).updateConfig(patch);
    store.setConfig(updated);
  };

  const onAction = (event: ExtensionViewActionEvent): void | Promise<void> => {
    const current = store.getSnapshot().summary;
    switch (event.actionId) {
      case DARK_VIEW_ACTIONS.refresh: {
        if (onRefresh) return onRefresh();
        const http = getHttp?.();
        return http ? store.refresh(http) : undefined;
      }
      case DARK_VIEW_ACTIONS.openDarkRoom: {
        return onOpenDarkRoom?.();
      }
      case DARK_VIEW_ACTIONS.togglePreferLocal: {
        const next = typeof event.value === "boolean" ? event.value : !(current?.config.preferLocal ?? false);
        return applyConfigPatch({ preferLocal: next });
      }
      case DARK_VIEW_ACTIONS.toggleAllowCloudFallback: {
        const next = typeof event.value === "boolean" ? event.value : !(current?.config.allowCloudFallback ?? false);
        return applyConfigPatch({ allowCloudFallback: next });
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
