import { useMemo } from "react";
import type { DeclarativeViewProvider, ExtensionViewDocument } from "@opensecond/client-kernel/ui";
import { PERCEIVE_VIEW_ACTIONS, createPerceiveDeclarativeViewProvider } from "@opensecond/ext-perceive/view";
import { DeclarativeExtensionView } from "@/plugins/DeclarativeExtensionView.tsx";
import { getDesktopHostHttpForClient } from "@/plugins/hostHttp.ts";
import type { PluginSlotComponentProps } from "@/plugins/registry.ts";
import { useWorkspace } from "@/state/WorkspaceContext.tsx";
import { desktopPerceiveSummaryStore, usePerceiveSummary } from "./perceiveSummaryCache.ts";

export { resetPerceiveSummaryCache } from "./perceiveSummaryCache.ts";

const TOGGLE_RELOAD_FORM_ACTION = "toggle_reload_form";

const PERCEIVE_ACTION_TEST_IDS: Readonly<Record<string, string>> = {
  [PERCEIVE_VIEW_ACTIONS.probeBackend]: "perceive-probe-btn",
  [TOGGLE_RELOAD_FORM_ACTION]: "perceive-reload-calibration-btn",
};

function wrapPerceiveReloadDisclosure(base: DeclarativeViewProvider): DeclarativeViewProvider {
  const localListeners = new Set<() => void>();
  let reloadExpanded = false;
  let lastBaseDoc: ExtensionViewDocument | null = null;
  let lastExpanded = reloadExpanded;
  let cachedDoc: ExtensionViewDocument | null = null;

  const notifyLocal = () => {
    for (const listener of [...localListeners]) {
      listener();
    }
  };

  return {
    subscribe(listener) {
      const unsubBase = base.subscribe(listener);
      localListeners.add(listener);
      return () => {
        unsubBase();
        localListeners.delete(listener);
      };
    },
    getDocument() {
      const baseDoc = base.getDocument();
      if (baseDoc === lastBaseDoc && lastExpanded === reloadExpanded && cachedDoc !== null) {
        return cachedDoc;
      }
      const nextDoc: ExtensionViewDocument = {
        ...baseDoc,
        nodes: baseDoc.nodes.map((node) => {
          if (node.kind === "section" && node.id === "perceive-overview") {
            return {
              ...node,
              children: node.children.map((child) => {
                if (child.kind !== "action_row" || child.id !== "perceive-actions") return child;
                return {
                  ...child,
                  actions: child.actions.map((action) =>
                    action.id === PERCEIVE_VIEW_ACTIONS.reloadCalibration ? { ...action, id: TOGGLE_RELOAD_FORM_ACTION } : action,
                  ),
                };
              }),
            };
          }
          if (node.kind === "section" && node.id === "perceive-reload-form") {
            return { ...node, defaultExpanded: reloadExpanded };
          }
          return node;
        }),
      };
      lastBaseDoc = baseDoc;
      lastExpanded = reloadExpanded;
      cachedDoc = nextDoc;
      return nextDoc;
    },
    onAction(event) {
      if (event.actionId === TOGGLE_RELOAD_FORM_ACTION) {
        reloadExpanded = !reloadExpanded;
        notifyLocal();
        return;
      }
      return base.onAction?.(event);
    },
  };
}

/** Lazy `settings.panel` card inside Settings -> Connections showing Perceive status, grounding, probe, and calibration reload. */
export function PerceiveSettingsPanel({ events }: PluginSlotComponentProps) {
  const client = useWorkspace((s) => s.getClient());
  usePerceiveSummary(events);

  const provider = useMemo(
    () =>
      wrapPerceiveReloadDisclosure(
        createPerceiveDeclarativeViewProvider({
          store: desktopPerceiveSummaryStore,
          disabled: !client,
          getHttp: () => (client ? getDesktopHostHttpForClient(client) : undefined),
        }),
      ),
    [client],
  );

  return <DeclarativeExtensionView testId="perceive-settings-panel" provider={provider} actionTestIdMap={PERCEIVE_ACTION_TEST_IDS} />;
}

export default PerceiveSettingsPanel;
