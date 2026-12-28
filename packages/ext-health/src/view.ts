import type { HealthConfigUpdateRequest, HealthConfigView, HealthPluginSummaryResponse } from "@opensecond/api-types";
import type { HostHttpClient } from "@opensecond/client-kernel";
import type {
  DeclarativeViewProvider,
  ExtensionViewActionEvent,
  ExtensionViewDocument,
  ExtensionViewMetricRowNode,
  ExtensionViewNode,
} from "@opensecond/client-kernel/ui";
import { createHealthClient } from "./api";
import { formatHealthExerciseLabel, formatHealthStepsLabel, hasTodayHealthActivity } from "./model";
import type { HealthSummarySnapshot, HealthSummaryStore } from "./store";

/** Canonical action IDs emitted by Health declarative views. */
export const HEALTH_VIEW_ACTIONS = {
  refresh: "refresh",
  toggleTurnContext: "toggle_turn_context",
  toggleAutoCloseWalkTasks: "toggle_auto_close_walk_tasks",
  setStepsTarget: "set_steps_target",
  setMinWalkMinutes: "set_min_walk_minutes",
  openSettings: "open_settings",
} as const;

/** Union of action IDs emitted by Health declarative views. */
export type HealthViewActionId = (typeof HEALTH_VIEW_ACTIONS)[keyof typeof HEALTH_VIEW_ACTIONS];

/** Supported declarative view surfaces for the Health extension. */
export type HealthViewSurface = "settings" | "sidebar";

/** Pure snapshot input accepted by Health declarative view builders. */
export interface HealthViewState extends HealthSummarySnapshot {
  readonly disabled?: boolean;
}

/** Options wiring a [`HealthSummaryStore`] and host callbacks into a [`DeclarativeViewProvider`]. */
export interface HealthDeclarativeViewProviderOptions {
  readonly store: HealthSummaryStore;
  readonly surface?: HealthViewSurface;
  readonly disabled?: boolean;
  readonly getHttp?: () => HostHttpClient | undefined;
  readonly onRefresh?: () => void | Promise<void>;
  readonly onUpdateConfig?: (patch: HealthConfigUpdateRequest) => void | HealthConfigView | Promise<void | HealthConfigView>;
  readonly onOpenSettings?: () => void | Promise<void>;
}

function formatStepsKpi(summary: HealthPluginSummaryResponse | null): string {
  if (!summary) return "—";
  if (summary.today.steps === null || summary.today.steps === undefined) {
    return `— / ${Math.round(summary.today.stepsTarget)}`;
  }
  return `${Math.round(summary.today.steps)} / ${Math.round(summary.today.stepsTarget)}`;
}

function toFiniteNumber(value: unknown): number | undefined {
  if (typeof value === "number" && Number.isFinite(value)) return value;
  if (typeof value === "string" && value.trim().length > 0) {
    const parsed = Number(value);
    if (Number.isFinite(parsed)) return parsed;
  }
  return undefined;
}

/** Builds a pure JSON-serializable declarative settings view for the Health extension. */
export function buildHealthSettingsView(state: HealthViewState): ExtensionViewDocument {
  const { summary, loading, error } = state;
  const controlsDisabled = Boolean(state.disabled) || !summary;
  const nodes: ExtensionViewNode[] = [];

  if (error) {
    nodes.push({
      kind: "notice",
      id: "health-error",
      tone: "danger",
      title: "Could not load Health summary",
      body: error,
      action: { id: HEALTH_VIEW_ACTIONS.refresh, label: "Retry", variant: "secondary", loading },
    });
  } else if (!summary && loading) {
    nodes.push({
      kind: "notice",
      id: "health-loading",
      tone: "neutral",
      title: "Loading Health summary…",
    });
  }

  const overviewChildren: ExtensionViewNode[] = [
    {
      kind: "kpi_grid",
      id: "health-kpis",
      items: [
        { id: "steps-today", label: "Steps Today", value: formatStepsKpi(summary), tone: "neutral" },
        {
          id: "exercise-min",
          label: "Exercise Min",
          value: summary?.today.exerciseMin != null ? `${Math.round(summary.today.exerciseMin)} min` : "—",
          tone: "neutral",
        },
        {
          id: "open-walk-tasks",
          label: "Open Walk Tasks",
          value: summary ? String(summary.today.openWalkTasks) : "—",
          tone: summary && summary.today.openWalkTasks > 0 ? "warn" : "neutral",
        },
        {
          id: "sync-events",
          label: "Sync Events",
          value: summary ? `${summary.counts.syncEventsCount} (${summary.counts.walkClosuresCount} walks)` : "—",
          tone: "neutral",
        },
      ],
    },
  ];

  if (summary?.sync.notSentWhy) {
    overviewChildren.push({
      kind: "notice",
      id: "health-not-sent",
      tone: "warn",
      title: "No health data sent on last check",
      body: summary.sync.notSentWhy,
    });
  }

  nodes.push({
    kind: "section",
    id: "health-overview",
    title: "Health",
    subtitle: "Personal Health summaries, daily activity metrics, and walk task tracking.",
    badge: summary ? summary.today.date : "Pending",
    action: { id: HEALTH_VIEW_ACTIONS.refresh, label: "Refresh", variant: "secondary", loading },
    children: overviewChildren,
  });

  const configChildren: ExtensionViewNode[] = [
    {
      kind: "toggle_row",
      id: "turn-context",
      label: "Turn-context injection",
      description: "Inject today's steps and workout minutes on health turns.",
      checked: summary?.config.turnContextEnabled ?? true,
      disabled: controlsDisabled,
      actionId: HEALTH_VIEW_ACTIONS.toggleTurnContext,
    },
    {
      kind: "toggle_row",
      id: "auto-close-walks",
      label: "Auto-close walk tasks",
      description: "Close or log matching Health walk tasks after Apple Health syncs.",
      checked: summary?.config.autoCloseWalkTasks ?? true,
      disabled: controlsDisabled,
      actionId: HEALTH_VIEW_ACTIONS.toggleAutoCloseWalkTasks,
    },
  ];

  if (summary) {
    configChildren.push(
      {
        kind: "field",
        id: "steps-target",
        label: "Daily steps target",
        fieldKind: "number",
        value: Math.round(summary.config.stepsTarget),
        disabled: Boolean(state.disabled),
        actionId: HEALTH_VIEW_ACTIONS.setStepsTarget,
      },
      {
        kind: "field",
        id: "min-walk-minutes",
        label: "Minimum walk minutes",
        fieldKind: "number",
        value: Math.round(summary.config.minWalkMinutes),
        disabled: Boolean(state.disabled),
        actionId: HEALTH_VIEW_ACTIONS.setMinWalkMinutes,
      },
    );
  }

  nodes.push({
    kind: "section",
    id: "health-config",
    title: "Configuration",
    children: configChildren,
  });

  if (summary) {
    const syncRows: ExtensionViewMetricRowNode[] = [
      {
        kind: "metric_row",
        id: "health-target-metric",
        label: "Daily target",
        value: `${Math.round(summary.config.stepsTarget)} steps`,
        detail: `Walk threshold: ${Math.round(summary.config.minWalkMinutes)}m`,
        tone: "neutral",
      },
    ];
    if (summary.sync.timeZone) {
      syncRows.push({
        kind: "metric_row",
        id: "health-timezone",
        label: "Time zone",
        value: summary.sync.timeZone,
        tone: "neutral",
      });
    }
    syncRows.push({
      kind: "metric_row",
      id: "health-last-sync",
      label: "Last health sync",
      value: summary.sync.healthAt ?? "Never",
      detail: `${summary.sync.loggedWalkDays} logged walk day${summary.sync.loggedWalkDays === 1 ? "" : "s"}`,
      tone: summary.sync.healthAt ? "success" : "neutral",
    });

    nodes.push({
      kind: "section",
      id: "health-sync",
      title: "Sync & Targets",
      children: syncRows,
    });
  }

  return {
    id: "health.settings",
    title: "Health",
    nodes,
  };
}

/** Builds a pure JSON-serializable declarative sidebar section for the Health extension. */
export function buildHealthSidebarView(state: HealthViewState): ExtensionViewDocument {
  const { summary, loading, error } = state;
  const openWalks = summary?.today.openWalkTasks ?? 0;
  const hasActivity = summary ? hasTodayHealthActivity(summary.today) : true;
  const children: ExtensionViewNode[] = [];

  if (error) {
    children.push({
      kind: "notice",
      id: "health-sidebar-error",
      tone: "danger",
      title: "Health unavailable",
      body: error,
      action: { id: HEALTH_VIEW_ACTIONS.refresh, label: "Retry", variant: "ghost", loading },
    });
  } else if (!summary) {
    children.push({
      kind: "notice",
      id: "health-sidebar-loading",
      tone: "neutral",
      title: "Checking health…",
    });
  } else if (!hasTodayHealthActivity(summary.today)) {
    children.push({
      kind: "notice",
      id: "health-sidebar-empty",
      tone: "neutral",
      title: "No health metrics synced today.",
      action: { id: HEALTH_VIEW_ACTIONS.openSettings, label: "Configure health", variant: "ghost" },
    });
  } else {
    children.push({
      kind: "list_row",
      id: "health-sidebar-today",
      title: formatHealthStepsLabel(summary.today),
      subtitle: formatHealthExerciseLabel(summary.today),
      badge: summary.today.date,
      icon: "activity",
      tone: openWalks > 0 ? "warn" : "neutral",
      actionId: HEALTH_VIEW_ACTIONS.openSettings,
    });
  }

  return {
    id: "health.sidebar",
    title: "Health",
    nodes: [
      {
        kind: "section",
        id: "health-sidebar-section",
        title: "Health",
        collapsible: true,
        defaultExpanded: hasActivity,
        ...(openWalks > 0 ? { badge: String(openWalks) } : {}),
        action: { id: HEALTH_VIEW_ACTIONS.openSettings, label: "Manage", variant: "ghost" },
        children,
      },
    ],
  };
}

/** Creates a framework-neutral [`DeclarativeViewProvider`] backed by a [`HealthSummaryStore`]. */
export function createHealthDeclarativeViewProvider(options: HealthDeclarativeViewProviderOptions): DeclarativeViewProvider {
  const { store, surface = "settings", disabled = false, getHttp, onRefresh, onUpdateConfig, onOpenSettings } = options;
  let cachedSnapshot: HealthSummarySnapshot | null = null;
  let cachedViewDoc: ExtensionViewDocument | null = null;

  const getDocument = (): ExtensionViewDocument => {
    const snap = store.getSnapshot();
    if (cachedSnapshot === snap && cachedViewDoc !== null) {
      return cachedViewDoc;
    }
    const viewState: HealthViewState = disabled ? { ...snap, disabled: true } : snap;
    const nextDoc = surface === "sidebar" ? buildHealthSidebarView(viewState) : buildHealthSettingsView(viewState);
    cachedSnapshot = snap;
    cachedViewDoc = nextDoc;
    return nextDoc;
  };

  const applyConfigPatch = async (patch: HealthConfigUpdateRequest): Promise<void> => {
    if (onUpdateConfig) {
      const updated = await onUpdateConfig(patch);
      if (updated) {
        store.setConfig(updated);
      }
      return;
    }
    const http = getHttp?.();
    if (!http) return;
    const updated = await createHealthClient(http).updateConfig(patch);
    store.setConfig(updated);
  };

  const onAction = (event: ExtensionViewActionEvent): void | Promise<void> => {
    const current = store.getSnapshot().summary;
    switch (event.actionId) {
      case HEALTH_VIEW_ACTIONS.refresh: {
        if (onRefresh) return onRefresh();
        const http = getHttp?.();
        return http ? store.refresh(http) : undefined;
      }
      case HEALTH_VIEW_ACTIONS.openSettings: {
        return onOpenSettings?.();
      }
      case HEALTH_VIEW_ACTIONS.toggleTurnContext: {
        const next = typeof event.value === "boolean" ? event.value : !(current?.config.turnContextEnabled ?? true);
        return applyConfigPatch({ turnContextEnabled: next });
      }
      case HEALTH_VIEW_ACTIONS.toggleAutoCloseWalkTasks: {
        const next = typeof event.value === "boolean" ? event.value : !(current?.config.autoCloseWalkTasks ?? true);
        return applyConfigPatch({ autoCloseWalkTasks: next });
      }
      case HEALTH_VIEW_ACTIONS.setStepsTarget: {
        const stepsTarget = toFiniteNumber(event.value);
        if (stepsTarget === undefined) return;
        return applyConfigPatch({ stepsTarget });
      }
      case HEALTH_VIEW_ACTIONS.setMinWalkMinutes: {
        const minWalkMinutes = toFiniteNumber(event.value);
        if (minWalkMinutes === undefined) return;
        return applyConfigPatch({ minWalkMinutes });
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
