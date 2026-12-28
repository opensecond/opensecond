import type { BriefingsConfigUpdateRequest, BriefingsConfigView, BriefingsDigestResponse, BriefingsPrepView } from "@opensecond/api-types";
import type { HostHttpClient } from "@opensecond/client-kernel";
import type {
  DeclarativeViewProvider,
  ExtensionViewActionEvent,
  ExtensionViewDocument,
  ExtensionViewMetricRowNode,
  ExtensionViewNode,
} from "@opensecond/client-kernel/ui";
import { createBriefingsClient } from "./api";
import {
  countBriefingsPendingReviews,
  formatBriefingsActivePrepsLabel,
  formatBriefingsDigestKindLabel,
  formatBriefingsLastNightlyLabel,
  formatBriefingsPrepSubtitle,
  formatBriefingsSidebarStatusLabel,
  hasActiveBriefingsPreps,
} from "./model";
import type { BriefingsSummarySnapshot, BriefingsSummaryStore } from "./store";

const OPEN_PREP_PREFIX = "open_prep:";

/** Canonical action IDs emitted by Briefings declarative views. */
export const BRIEFINGS_VIEW_ACTIONS = {
  refresh: "refresh",
  generateDigest: "generate_digest",
  toggleMeetingPrep: "toggle_meeting_prep",
  toggleNightlyReview: "toggle_nightly_review",
  toggleReportDigest: "toggle_report_digest",
  openSettings: "open_settings",
  openPrep: "open_prep",
} as const;

/** Union of action IDs emitted by Briefings declarative views. */
export type BriefingsViewActionId = (typeof BRIEFINGS_VIEW_ACTIONS)[keyof typeof BRIEFINGS_VIEW_ACTIONS];

/** Supported declarative view surfaces for the Briefings extension. */
export type BriefingsViewSurface = "settings" | "sidebar";

/** Pure snapshot input accepted by Briefings declarative view builders. */
export interface BriefingsViewState extends BriefingsSummarySnapshot {
  readonly disabled?: boolean;
  readonly generatingDigest?: boolean;
  readonly digestPreview?: BriefingsDigestResponse | null;
}

/** Options wiring a [`BriefingsSummaryStore`] and host callbacks into a [`DeclarativeViewProvider`]. */
export interface BriefingsDeclarativeViewProviderOptions {
  readonly store: BriefingsSummaryStore;
  readonly surface?: BriefingsViewSurface;
  readonly disabled?: boolean;
  readonly getHttp?: () => HostHttpClient | undefined;
  readonly onRefresh?: () => void | Promise<void>;
  readonly onUpdateConfig?: (patch: BriefingsConfigUpdateRequest) => void | BriefingsConfigView | Promise<void | BriefingsConfigView>;
  readonly onGenerateDigest?: () => void | BriefingsDigestResponse | Promise<void | BriefingsDigestResponse>;
  readonly onOpenSettings?: () => void | Promise<void>;
  readonly onOpenPrep?: (prep: BriefingsPrepView) => void | Promise<void>;
}

/** Builds a pure JSON-serializable declarative settings view for the Briefings extension. */
export function buildBriefingsSettingsView(state: BriefingsViewState): ExtensionViewDocument {
  const { summary, loading, error, generatingDigest = false, digestPreview = null } = state;
  const controlsDisabled = Boolean(state.disabled) || !summary;
  const lastNightlyLabel = summary ? formatBriefingsLastNightlyLabel(summary.config) : null;
  const pendingReviews = summary ? countBriefingsPendingReviews(summary) : null;
  const nodes: ExtensionViewNode[] = [];

  if (error) {
    nodes.push({
      kind: "notice",
      id: "briefings-error",
      tone: "danger",
      title: "Could not load Briefings summary",
      body: error,
      action: { id: BRIEFINGS_VIEW_ACTIONS.refresh, label: "Retry", variant: "secondary", loading },
    });
  } else if (!summary && loading) {
    nodes.push({
      kind: "notice",
      id: "briefings-loading",
      tone: "neutral",
      title: "Loading Briefings summary…",
    });
  }

  nodes.push({
    kind: "section",
    id: "briefings-overview",
    title: "Briefings",
    subtitle: "Scheduled briefings, automatic meeting preps, nightly memory review, and report-mode digests.",
    ...(lastNightlyLabel ? { badge: lastNightlyLabel } : {}),
    action: { id: BRIEFINGS_VIEW_ACTIONS.refresh, label: "Refresh", variant: "secondary", loading },
    children: [
      {
        kind: "kpi_grid",
        id: "briefings-kpis",
        items: [
          {
            id: "active-preps",
            label: "Active Preps",
            value: summary ? formatBriefingsActivePrepsLabel(summary) : "—",
            tone: "neutral",
          },
          {
            id: "upcoming-meetings",
            label: "Upcoming Meetings",
            value: summary ? String(summary.upcomingMeetingsCount) : "—",
            tone: "neutral",
          },
          {
            id: "pending-reviews",
            label: "Pending Reviews",
            value: pendingReviews !== null ? String(pendingReviews) : "—",
            tone: pendingReviews !== null && pendingReviews > 0 ? "warn" : "neutral",
          },
          {
            id: "report-mode-hits",
            label: "Report Mode Hits",
            value: summary ? String(summary.reportDigest.totalNoted) : "—",
            tone: "neutral",
          },
        ],
      },
      {
        kind: "action_row",
        id: "briefings-actions",
        actions: [
          {
            id: BRIEFINGS_VIEW_ACTIONS.generateDigest,
            label: "Generate digest",
            variant: "secondary",
            disabled: Boolean(state.disabled),
            loading: generatingDigest,
          },
        ],
      },
    ],
  });

  nodes.push({
    kind: "section",
    id: "briefings-config",
    title: "Automation",
    children: [
      {
        kind: "toggle_row",
        id: "meeting-prep",
        label: "Automatic meeting prep",
        description: "Queue an assistant prep task ~1 hour before timed meetings.",
        checked: summary?.config.meetingPrepEnabled ?? true,
        disabled: controlsDisabled,
        actionId: BRIEFINGS_VIEW_ACTIONS.toggleMeetingPrep,
      },
      {
        kind: "toggle_row",
        id: "nightly-review",
        label: "Nightly memory review",
        description: "Promote quiet trial rules and prepare weekly review cards at 03:30.",
        checked: summary?.config.nightlyReviewEnabled ?? true,
        disabled: controlsDisabled,
        actionId: BRIEFINGS_VIEW_ACTIONS.toggleNightlyReview,
      },
      {
        kind: "toggle_row",
        id: "report-digest",
        label: "Auth report-mode digest",
        description: "Summarize deduplicated unauthenticated peers seen in report mode.",
        checked: summary?.config.reportDigestEnabled ?? true,
        disabled: controlsDisabled,
        actionId: BRIEFINGS_VIEW_ACTIONS.toggleReportDigest,
      },
    ],
  });

  if (digestPreview) {
    nodes.push({
      kind: "section",
      id: "briefings-digest-preview",
      title: digestPreview.title,
      badge: formatBriefingsDigestKindLabel(digestPreview.kind),
      children: [
        {
          kind: "notice",
          id: "briefings-digest-body",
          tone: "neutral",
          title: formatBriefingsDigestKindLabel(digestPreview.kind),
          body: digestPreview.markdown,
        },
      ],
    });
  }

  if (summary) {
    const statusRows: ExtensionViewMetricRowNode[] = [];
    if (lastNightlyLabel) {
      statusRows.push({
        kind: "metric_row",
        id: "briefings-last-nightly",
        label: "Nightly review",
        value: lastNightlyLabel,
        tone: "success",
      });
    }
    statusRows.push({
      kind: "metric_row",
      id: "briefings-context-budget",
      label: "Context token budget",
      value: String(summary.config.contextTokenBudget),
      detail: `${summary.contextFramesServed} context frame${summary.contextFramesServed === 1 ? "" : "s"} served`,
      tone: "neutral",
    });

    nodes.push({
      kind: "section",
      id: "briefings-status",
      title: "Status",
      children: statusRows,
    });
  }

  return {
    id: "briefings.settings",
    title: "Briefings",
    nodes,
  };
}

/** Builds a pure JSON-serializable declarative sidebar section for the Briefings extension. */
export function buildBriefingsSidebarView(state: BriefingsViewState): ExtensionViewDocument {
  const { summary, loading, error } = state;
  const activePreps = summary?.activePreps ?? [];
  const hasActivePreps = hasActiveBriefingsPreps(summary);
  const children: ExtensionViewNode[] = [];

  if (error) {
    children.push({
      kind: "notice",
      id: "briefings-sidebar-error",
      tone: "danger",
      title: "Briefings unavailable",
      body: error,
      action: { id: BRIEFINGS_VIEW_ACTIONS.refresh, label: "Retry", variant: "ghost", loading },
    });
  } else if (activePreps.length > 0) {
    for (const prep of activePreps.slice(0, 4)) {
      children.push({
        kind: "list_row",
        id: `prep-${prep.dedupKey}`,
        title: prep.meetingTitle,
        subtitle: formatBriefingsPrepSubtitle(prep),
        ...(prep.taskId != null ? { badge: `#${prep.taskId}` } : {}),
        icon: "calendar-clock",
        tone: "neutral",
        actionId: `${OPEN_PREP_PREFIX}${prep.dedupKey}`,
      });
    }
  } else if (!summary) {
    children.push({
      kind: "notice",
      id: "briefings-sidebar-loading",
      tone: "neutral",
      title: formatBriefingsSidebarStatusLabel(null),
    });
  } else {
    children.push({
      kind: "notice",
      id: "briefings-sidebar-empty",
      tone: "neutral",
      title: formatBriefingsSidebarStatusLabel({ activePrepsCount: activePreps.length }),
      action: { id: BRIEFINGS_VIEW_ACTIONS.openSettings, label: "Configure briefings", variant: "ghost" },
    });
  }

  return {
    id: "briefings.sidebar",
    title: "Briefings",
    nodes: [
      {
        kind: "section",
        id: "briefings-sidebar-section",
        title: "Briefings",
        collapsible: true,
        defaultExpanded: hasActivePreps,
        ...(hasActivePreps ? { badge: String(activePreps.length) } : {}),
        action: { id: BRIEFINGS_VIEW_ACTIONS.openSettings, label: "Manage", variant: "ghost" },
        children,
      },
    ],
  };
}

function resolvePrepKey(event: ExtensionViewActionEvent): string | undefined {
  if (event.actionId.startsWith(OPEN_PREP_PREFIX)) {
    const key = event.actionId.slice(OPEN_PREP_PREFIX.length);
    return key.length > 0 ? key : undefined;
  }
  if (event.actionId === BRIEFINGS_VIEW_ACTIONS.openPrep) {
    if (typeof event.value === "string" && event.value.trim().length > 0) return event.value.trim();
    if (typeof event.payload === "string" && event.payload.trim().length > 0) return event.payload.trim();
  }
  return undefined;
}

/** Creates a framework-neutral [`DeclarativeViewProvider`] backed by a [`BriefingsSummaryStore`]. */
export function createBriefingsDeclarativeViewProvider(options: BriefingsDeclarativeViewProviderOptions): DeclarativeViewProvider {
  const {
    store,
    surface = "settings",
    disabled = false,
    getHttp,
    onRefresh,
    onUpdateConfig,
    onGenerateDigest,
    onOpenSettings,
    onOpenPrep,
  } = options;
  const localListeners = new Set<() => void>();
  let stateVersion = 0;
  let generatingDigest = false;
  let digestPreview: BriefingsDigestResponse | null = null;
  let cachedSnapshot: BriefingsSummarySnapshot | null = null;
  let cachedVersion = -1;
  let cachedViewDoc: ExtensionViewDocument | null = null;

  const notifyLocal = (): void => {
    stateVersion += 1;
    for (const listener of [...localListeners]) {
      listener();
    }
  };

  const getDocument = (): ExtensionViewDocument => {
    const snap = store.getSnapshot();
    if (cachedSnapshot === snap && cachedVersion === stateVersion && cachedViewDoc !== null) {
      return cachedViewDoc;
    }
    const viewState: BriefingsViewState = {
      ...snap,
      ...(disabled ? { disabled: true } : {}),
      generatingDigest,
      digestPreview,
    };
    const nextDoc = surface === "sidebar" ? buildBriefingsSidebarView(viewState) : buildBriefingsSettingsView(viewState);
    cachedSnapshot = snap;
    cachedVersion = stateVersion;
    cachedViewDoc = nextDoc;
    return nextDoc;
  };

  const applyConfigPatch = async (patch: BriefingsConfigUpdateRequest): Promise<void> => {
    if (onUpdateConfig) {
      const updated = await onUpdateConfig(patch);
      if (updated) {
        store.setConfig(updated);
      }
      return;
    }
    const http = getHttp?.();
    if (!http) return;
    const updated = await createBriefingsClient(http).updateConfig(patch);
    store.setConfig(updated);
  };

  const runGenerateDigest = async (): Promise<void> => {
    generatingDigest = true;
    notifyLocal();
    try {
      if (onGenerateDigest) {
        const result = await onGenerateDigest();
        if (result) {
          digestPreview = result;
        }
        return;
      }
      const http = getHttp?.();
      if (!http) return;
      digestPreview = await createBriefingsClient(http).generateDigest({ kind: "morning_brief", persist: true });
      await store.refresh(http);
    } finally {
      generatingDigest = false;
      notifyLocal();
    }
  };

  const onAction = (event: ExtensionViewActionEvent): void | Promise<void> => {
    const current = store.getSnapshot().summary;
    const prepKey = resolvePrepKey(event);
    if (prepKey !== undefined) {
      const prep = current?.activePreps.find((item) => item.dedupKey === prepKey);
      if (prep && onOpenPrep) {
        return onOpenPrep(prep);
      }
      return onOpenSettings?.();
    }

    switch (event.actionId) {
      case BRIEFINGS_VIEW_ACTIONS.refresh: {
        if (onRefresh) return onRefresh();
        const http = getHttp?.();
        return http ? store.refresh(http) : undefined;
      }
      case BRIEFINGS_VIEW_ACTIONS.openSettings: {
        return onOpenSettings?.();
      }
      case BRIEFINGS_VIEW_ACTIONS.generateDigest: {
        return runGenerateDigest();
      }
      case BRIEFINGS_VIEW_ACTIONS.toggleMeetingPrep: {
        const next = typeof event.value === "boolean" ? event.value : !(current?.config.meetingPrepEnabled ?? true);
        return applyConfigPatch({ meetingPrepEnabled: next });
      }
      case BRIEFINGS_VIEW_ACTIONS.toggleNightlyReview: {
        const next = typeof event.value === "boolean" ? event.value : !(current?.config.nightlyReviewEnabled ?? true);
        return applyConfigPatch({ nightlyReviewEnabled: next });
      }
      case BRIEFINGS_VIEW_ACTIONS.toggleReportDigest: {
        const next = typeof event.value === "boolean" ? event.value : !(current?.config.reportDigestEnabled ?? true);
        return applyConfigPatch({ reportDigestEnabled: next });
      }
      default:
        return;
    }
  };

  return {
    subscribe(listener) {
      const unsubStore = store.subscribe(listener);
      localListeners.add(listener);
      return () => {
        unsubStore();
        localListeners.delete(listener);
      };
    },
    getDocument,
    onAction,
  };
}
