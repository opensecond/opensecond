import type {
  WakeConfigUpdate,
  WakeConfigView,
  WakeFitApplyResponse,
  WakeFitResponse,
  WakeMode,
  WakeReceiptView,
} from "@opensecond/api-types";
import type { HostHttpClient } from "@opensecond/client-kernel";
import type {
  DeclarativeViewProvider,
  ExtensionViewActionEvent,
  ExtensionViewDocument,
  ExtensionViewNode,
} from "@opensecond/client-kernel/ui";
import { createWakeClient } from "./api";
import {
  formatWakeAlwaysKinds,
  formatWakeAskLabel,
  formatWakeCostPairLabel,
  formatWakeFitLossLabel,
  formatWakeFitSamplesLabel,
  formatWakeForgettingLabel,
  formatWakePrecisionRecallLabel,
  formatWakeVerdictsLabel,
  getWakeReceiptOutcomeTone,
  parseWakeAlwaysKinds,
} from "./model";
import type { WakeSummarySnapshot, WakeSummaryStore } from "./store";

const VALID_WAKE_MODES = new Set<WakeMode>(["active", "shadow", "off"]);

/** Canonical action IDs emitted by Wake declarative views. */
export const WAKE_VIEW_ACTIONS = {
  refresh: "refresh",
  setMode: "set_mode",
  toggleAskEnabled: "toggle_ask_enabled",
  toggleForgetting: "toggle_forgetting",
  setBaseCost: "set_base_cost",
  setQuietHoursPenalty: "set_quiet_hours_penalty",
  setDigestAfterSecs: "set_digest_after_secs",
  setAlwaysWakeKinds: "set_always_wake_kinds",
  saveSettings: "save_settings",
  checkFit: "check_fit",
  applyFit: "apply_fit",
  loadReceipts: "load_receipts",
} as const;

/** Union of action IDs emitted by Wake declarative views. */
export type WakeViewActionId = (typeof WAKE_VIEW_ACTIONS)[keyof typeof WAKE_VIEW_ACTIONS];

/** Editable form draft values for Wake cost constants and always-wake kinds. */
export interface WakeViewFormDraft {
  readonly baseCost?: number | string;
  readonly quietHoursPenalty?: number | string;
  readonly digestAfterSecs?: number | string;
  readonly alwaysWakeKinds?: string;
}

/** Pure snapshot input accepted by [`buildWakeSettingsView`]. */
export interface WakeViewState extends WakeSummarySnapshot {
  readonly disabled?: boolean;
  readonly saving?: boolean;
  readonly applyingFit?: boolean;
  readonly fit?: WakeFitResponse | null;
  readonly fitError?: string | null;
  readonly receipts?: readonly WakeReceiptView[] | null;
  readonly draft?: WakeViewFormDraft;
}

/** Options wiring a [`WakeSummaryStore`] and host callbacks into a [`DeclarativeViewProvider`]. */
export interface WakeDeclarativeViewProviderOptions {
  readonly store: WakeSummaryStore;
  readonly disabled?: boolean;
  readonly getHttp?: () => HostHttpClient | undefined;
  readonly onRefresh?: () => void | Promise<void>;
  readonly onUpdateConfig?: (patch: WakeConfigUpdate) => void | WakeConfigView | Promise<void | WakeConfigView>;
  readonly onCheckFit?: () => void | WakeFitResponse | Promise<void | WakeFitResponse>;
  readonly onApplyFit?: () => void | WakeFitApplyResponse | Promise<void | WakeFitApplyResponse>;
  readonly onLoadReceipts?: () => void | readonly WakeReceiptView[] | Promise<void | readonly WakeReceiptView[]>;
}

function toFiniteNumber(value: unknown): number | undefined {
  if (typeof value === "number" && Number.isFinite(value)) return value;
  if (typeof value === "string" && value.trim().length > 0) {
    const parsed = Number(value);
    if (Number.isFinite(parsed)) return parsed;
  }
  return undefined;
}

function formatErrorMessage(err: unknown, fallback: string): string {
  return err instanceof Error && err.message.length > 0 ? err.message : fallback;
}

function toNumericFieldValue(draftValue: number | string | undefined, fallback: number): number {
  const parsed = toFiniteNumber(draftValue);
  return parsed !== undefined ? parsed : fallback;
}

/** Builds a pure JSON-serializable declarative settings view for the Wake extension. */
export function buildWakeSettingsView(state: WakeViewState): ExtensionViewDocument {
  const { summary, loading, error, saving = false, applyingFit = false, fit = null, fitError = null, receipts = null, draft = {} } = state;
  const controlsDisabled = Boolean(state.disabled) || !summary;
  const cfg = summary?.config;
  const nodes: ExtensionViewNode[] = [];

  if (error) {
    nodes.push({
      kind: "notice",
      id: "wake-error",
      tone: "danger",
      title: "Could not load Wake summary",
      body: error,
      action: { id: WAKE_VIEW_ACTIONS.refresh, label: "Retry", variant: "secondary", loading },
    });
  } else if (!summary && loading) {
    nodes.push({
      kind: "notice",
      id: "wake-loading",
      tone: "neutral",
      title: "Loading Wake summary…",
    });
  }

  nodes.push({
    kind: "section",
    id: "wake-overview",
    title: "Wake Gate",
    subtitle: "Value-of-Computation gate for event wakes with online forgetting and cost-constant fitting.",
    badge: summary ? summary.config.mode : "Pending",
    action: { id: WAKE_VIEW_ACTIONS.refresh, label: "Refresh", variant: "secondary", loading },
    children: [
      {
        kind: "field",
        id: "wake-mode",
        label: "Wake mode",
        fieldKind: "select",
        value: cfg?.mode ?? "active",
        options: [
          { value: "active", label: "Active" },
          { value: "shadow", label: "Shadow" },
          { value: "off", label: "Off" },
        ],
        disabled: controlsDisabled,
        actionId: WAKE_VIEW_ACTIONS.setMode,
      },
      {
        kind: "kpi_grid",
        id: "wake-kpis",
        items: [
          {
            id: "joined-receipts",
            label: "Joined receipts",
            value: summary ? String(summary.score.joined) : "—",
            tone: "neutral",
          },
          {
            id: "precision-recall",
            label: "Precision / Recall",
            value: summary ? formatWakePrecisionRecallLabel(summary.score) : "—",
            tone: "neutral",
          },
          {
            id: "verdicts",
            label: "W / A / D / X",
            value: summary ? formatWakeVerdictsLabel(summary.score) : "—",
            tone: "neutral",
          },
          {
            id: "cost-pair",
            label: "Base / Quiet cost",
            value: summary ? formatWakeCostPairLabel(summary.config) : "—",
            tone: "neutral",
          },
        ],
      },
    ],
  });

  const configChildren: ExtensionViewNode[] = [
    {
      kind: "toggle_row",
      id: "ask-enabled",
      label: cfg ? formatWakeAskLabel(cfg) : "Ask outcome",
      checked: cfg?.askEnabled ?? false,
      disabled: controlsDisabled,
      actionId: WAKE_VIEW_ACTIONS.toggleAskEnabled,
    },
    {
      kind: "toggle_row",
      id: "forgetting",
      label: cfg ? formatWakeForgettingLabel(cfg) : "Forgetting & CUSUM",
      checked: cfg?.forgetting ?? false,
      disabled: controlsDisabled,
      actionId: WAKE_VIEW_ACTIONS.toggleForgetting,
    },
  ];

  if (cfg) {
    configChildren.push(
      {
        kind: "field",
        id: "base-cost",
        label: "Base cost",
        fieldKind: "number",
        value: toNumericFieldValue(draft.baseCost, cfg.baseCost),
        disabled: Boolean(state.disabled),
        actionId: WAKE_VIEW_ACTIONS.setBaseCost,
      },
      {
        kind: "field",
        id: "quiet-hours-penalty",
        label: "Quiet hours penalty",
        fieldKind: "number",
        value: toNumericFieldValue(draft.quietHoursPenalty, cfg.quietHoursPenalty),
        disabled: Boolean(state.disabled),
        actionId: WAKE_VIEW_ACTIONS.setQuietHoursPenalty,
      },
      {
        kind: "field",
        id: "digest-after-secs",
        label: "Digest after (sec)",
        fieldKind: "number",
        value: toNumericFieldValue(draft.digestAfterSecs, cfg.digestAfterSecs),
        disabled: Boolean(state.disabled),
        actionId: WAKE_VIEW_ACTIONS.setDigestAfterSecs,
      },
      {
        kind: "field",
        id: "always-wake-kinds",
        label: "Always-wake event kinds (comma-separated)",
        fieldKind: "text",
        value: draft.alwaysWakeKinds ?? formatWakeAlwaysKinds(cfg.alwaysWakeKinds),
        disabled: Boolean(state.disabled),
        actionId: WAKE_VIEW_ACTIONS.setAlwaysWakeKinds,
      },
      {
        kind: "action_row",
        id: "wake-config-actions",
        actions: [
          {
            id: WAKE_VIEW_ACTIONS.saveSettings,
            label: "Save settings",
            variant: "secondary",
            disabled: Boolean(state.disabled),
            loading: saving,
          },
        ],
      },
    );
  }

  nodes.push({
    kind: "section",
    id: "wake-config",
    title: "Gate Controls",
    children: configChildren,
  });

  const fitChildren: ExtensionViewNode[] = [
    {
      kind: "action_row",
      id: "wake-fit-actions",
      actions: [
        {
          id: WAKE_VIEW_ACTIONS.checkFit,
          label: "Check fit",
          variant: "secondary",
          disabled: Boolean(state.disabled),
        },
        ...(fit
          ? [
              {
                id: WAKE_VIEW_ACTIONS.applyFit,
                label: "Apply fitted constants",
                variant: "primary" as const,
                disabled: Boolean(state.disabled) || !fit.canApply,
                loading: applyingFit,
              },
            ]
          : []),
        {
          id: WAKE_VIEW_ACTIONS.loadReceipts,
          label: "Load receipts",
          variant: "ghost",
          disabled: Boolean(state.disabled),
        },
      ],
    },
  ];

  if (fit) {
    fitChildren.push(
      {
        kind: "metric_row",
        id: "wake-fit-samples",
        label: "Fit samples",
        value: formatWakeFitSamplesLabel(fit),
        detail: `day=${fit.daytimeSamples} · quiet=${fit.quietSamples}`,
        tone: fit.canApply ? "success" : "neutral",
      },
      {
        kind: "metric_row",
        id: "wake-fit-loss",
        label: "Loss comparison",
        value: formatWakeFitLossLabel(fit),
        ...(fit.baseCost != null || fit.quietHoursPenalty != null
          ? {
              detail: [
                ...(fit.baseCost != null ? [`base=${fit.baseCost.toFixed(2)}`] : []),
                ...(fit.quietHoursPenalty != null ? [`quiet=${fit.quietHoursPenalty.toFixed(2)}`] : []),
              ].join(" · "),
            }
          : {}),
        tone: fit.fittedLoss < fit.currentLoss ? "success" : "neutral",
      },
    );
  }

  if (fitError) {
    fitChildren.push({
      kind: "notice",
      id: "wake-fit-error",
      tone: "danger",
      title: "Fit error",
      body: fitError,
    });
  }

  if (receipts && receipts.length > 0) {
    for (const receipt of receipts.slice(0, 5)) {
      fitChildren.push({
        kind: "list_row",
        id: `receipt-${receipt.id}`,
        title: receipt.id,
        subtitle: `applied=${receipt.applied}`,
        badge: receipt.outcome ?? receipt.verdict,
        tone: getWakeReceiptOutcomeTone(receipt.outcome),
      });
    }
  }

  nodes.push({
    kind: "section",
    id: "wake-fit",
    title: "Cost Fitting & Receipts",
    children: fitChildren,
  });

  return {
    id: "wake.settings",
    title: "Wake Gate",
    nodes,
  };
}

/** Creates a framework-neutral [`DeclarativeViewProvider`] backed by a [`WakeSummaryStore`]. */
export function createWakeDeclarativeViewProvider(options: WakeDeclarativeViewProviderOptions): DeclarativeViewProvider {
  const { store, disabled = false, getHttp, onRefresh, onUpdateConfig, onCheckFit, onApplyFit, onLoadReceipts } = options;
  const localListeners = new Set<() => void>();
  let stateVersion = 0;
  let saving = false;
  let applyingFit = false;
  let fit: WakeFitResponse | null = null;
  let fitError: string | null = null;
  let receipts: readonly WakeReceiptView[] | null = null;
  let draft: WakeViewFormDraft = {};
  let cachedSnapshot: WakeSummarySnapshot | null = null;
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
    const nextDoc = buildWakeSettingsView({
      ...snap,
      ...(disabled ? { disabled: true } : {}),
      saving,
      applyingFit,
      fit,
      fitError,
      receipts,
      draft,
    });
    cachedSnapshot = snap;
    cachedVersion = stateVersion;
    cachedViewDoc = nextDoc;
    return nextDoc;
  };

  const applyConfigPatch = async (patch: WakeConfigUpdate): Promise<void> => {
    saving = true;
    notifyLocal();
    try {
      if (onUpdateConfig) {
        const updated = await onUpdateConfig(patch);
        if (updated) {
          store.setConfig(updated);
        }
        return;
      }
      const http = getHttp?.();
      if (!http) return;
      const updated = await createWakeClient(http).updateConfig(patch);
      store.setConfig(updated);
    } finally {
      saving = false;
      notifyLocal();
    }
  };

  const runSaveSettings = async (): Promise<void> => {
    const current = store.getSnapshot().summary?.config;
    const baseCost = toFiniteNumber(draft.baseCost) ?? current?.baseCost;
    const quietHoursPenalty = toFiniteNumber(draft.quietHoursPenalty) ?? current?.quietHoursPenalty;
    const rawDigest = toFiniteNumber(draft.digestAfterSecs) ?? current?.digestAfterSecs;
    const alwaysWakeKinds =
      draft.alwaysWakeKinds !== undefined
        ? parseWakeAlwaysKinds(draft.alwaysWakeKinds)
        : current
          ? [...current.alwaysWakeKinds]
          : undefined;
    const patch: WakeConfigUpdate = {
      ...(baseCost !== undefined ? { baseCost } : {}),
      ...(quietHoursPenalty !== undefined ? { quietHoursPenalty } : {}),
      ...(rawDigest !== undefined ? { digestAfterSecs: Math.round(rawDigest) } : {}),
      ...(alwaysWakeKinds !== undefined ? { alwaysWakeKinds } : {}),
    };
    await applyConfigPatch(patch);
    draft = {};
    notifyLocal();
  };

  const runCheckFit = async (): Promise<void> => {
    fitError = null;
    notifyLocal();
    try {
      if (onCheckFit) {
        const result = await onCheckFit();
        if (result) {
          fit = result;
        }
        return;
      }
      const http = getHttp?.();
      if (!http) return;
      fit = await createWakeClient(http).getFit({ days: 7 });
    } catch (err: unknown) {
      fitError = formatErrorMessage(err, "Could not compute fit");
    } finally {
      notifyLocal();
    }
  };

  const runApplyFit = async (): Promise<void> => {
    applyingFit = true;
    fitError = null;
    notifyLocal();
    try {
      if (onApplyFit) {
        const result = await onApplyFit();
        if (result) {
          store.setConfig(result.config);
        }
        return;
      }
      const http = getHttp?.();
      if (!http) return;
      const result = await createWakeClient(http).applyFit({ days: 7 });
      store.setConfig(result.config);
      fit = await createWakeClient(http).getFit({ days: 7 });
    } catch (err: unknown) {
      fitError = formatErrorMessage(err, "Could not apply fit");
    } finally {
      applyingFit = false;
      notifyLocal();
    }
  };

  const runLoadReceipts = async (): Promise<void> => {
    if (onLoadReceipts) {
      const result = await onLoadReceipts();
      if (result) {
        receipts = [...result];
        notifyLocal();
      }
      return;
    }
    const http = getHttp?.();
    if (!http) return;
    const response = await createWakeClient(http).getReceipts({ days: 7, limit: 15 });
    receipts = response.receipts;
    notifyLocal();
  };

  const onAction = (event: ExtensionViewActionEvent): void | Promise<void> => {
    const current = store.getSnapshot().summary;
    switch (event.actionId) {
      case WAKE_VIEW_ACTIONS.refresh: {
        if (onRefresh) return onRefresh();
        const http = getHttp?.();
        return http ? store.refresh(http) : undefined;
      }
      case WAKE_VIEW_ACTIONS.setMode: {
        if (typeof event.value !== "string" || !VALID_WAKE_MODES.has(event.value as WakeMode)) return;
        return applyConfigPatch({ mode: event.value as WakeMode });
      }
      case WAKE_VIEW_ACTIONS.toggleAskEnabled: {
        const next = typeof event.value === "boolean" ? event.value : !(current?.config.askEnabled ?? false);
        return applyConfigPatch({ askEnabled: next });
      }
      case WAKE_VIEW_ACTIONS.toggleForgetting: {
        const next = typeof event.value === "boolean" ? event.value : !(current?.config.forgetting ?? false);
        return applyConfigPatch({ forgetting: next });
      }
      case WAKE_VIEW_ACTIONS.setBaseCost: {
        const parsed = toFiniteNumber(event.value);
        if (parsed === undefined) return;
        draft = { ...draft, baseCost: parsed };
        notifyLocal();
        return;
      }
      case WAKE_VIEW_ACTIONS.setQuietHoursPenalty: {
        const parsed = toFiniteNumber(event.value);
        if (parsed === undefined) return;
        draft = { ...draft, quietHoursPenalty: parsed };
        notifyLocal();
        return;
      }
      case WAKE_VIEW_ACTIONS.setDigestAfterSecs: {
        const parsed = toFiniteNumber(event.value);
        if (parsed === undefined) return;
        draft = { ...draft, digestAfterSecs: parsed };
        notifyLocal();
        return;
      }
      case WAKE_VIEW_ACTIONS.setAlwaysWakeKinds: {
        if (typeof event.value !== "string") return;
        draft = { ...draft, alwaysWakeKinds: event.value };
        notifyLocal();
        return;
      }
      case WAKE_VIEW_ACTIONS.saveSettings: {
        return runSaveSettings();
      }
      case WAKE_VIEW_ACTIONS.checkFit: {
        return runCheckFit();
      }
      case WAKE_VIEW_ACTIONS.applyFit: {
        return runApplyFit();
      }
      case WAKE_VIEW_ACTIONS.loadReceipts: {
        return runLoadReceipts();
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
