// License: PolyForm-Noncommercial-1.0.0

import { useMemo } from "react";
import { LabPage, type LabDesktopHost, type LabDesktopUiKit } from "@opensecond/ext-lab/desktop";
import "@opensecond/ext-lab/desktop/lab.css";
import {
  Badge,
  Button,
  EmptyState,
  Icon,
  Input,
  SegmentedControl,
  Switch,
  Tab,
  TabList,
  TabPanel,
  Tabs,
  useToast,
} from "@/design-system/index.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { createDesktopLabApi } from "./labHost.ts";

const LAB_DESKTOP_UI_KIT: LabDesktopUiKit = {
  Badge,
  Button,
  EmptyState,
  Icon,
  Input,
  SegmentedControl,
  Switch,
  Tabs,
  TabList,
  Tab,
  TabPanel,
};

/** Desktop host adapter wiring `@opensecond/ext-lab/desktop` onto the workspace store and design system. */
export function DesktopLabPage() {
  const store = useWorkspaceStoreApi();
  const client = useWorkspace((s) => s.getClient());
  const preview = useWorkspace((s) => s.connectionMode === "preview");
  const developerMode = useWorkspace((s) => s.developerMode);
  const { pushToast } = useToast();

  const api = useMemo(() => createDesktopLabApi(client), [client]);
  const host = useMemo<LabDesktopHost>(
    () => ({
      api,
      preview,
      developerMode,
      toast: (toast) => pushToast(toast),
    }),
    [api, developerMode, preview, pushToast],
  );

  if (!developerMode) {
    return (
      <div data-testid="lab-developer-mode-off" className="flex min-h-0 flex-1 items-center justify-center bg-[var(--eh-bg)] p-8">
        <div className="w-full max-w-md rounded-[var(--eh-radius-lg)] border border-[var(--eh-border-subtle)] bg-[var(--eh-card-bg)] p-6">
          <EmptyState
            icon={<Icon name="activity" className="h-5 w-5" />}
            title="Developer Mode is off"
            description="Turn on Developer Mode in Settings › Advanced to inspect gate receipts, scoreboard metrics, and offline replay."
            action={
              <Button size="sm" variant="secondary" onClick={() => store.getState().navigate({ kind: "settings", pane: "advanced" })}>
                Open Advanced settings
              </Button>
            }
          />
        </div>
      </div>
    );
  }

  return <LabPage host={host} ui={LAB_DESKTOP_UI_KIT} />;
}

export default DesktopLabPage;
