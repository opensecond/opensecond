import { useState } from "react";
import { Icon } from "@/design-system/index.ts";
import { WarmButton, WarmPage } from "@/design-system/warm/Warm.tsx";
import { WarmPageHeader } from "@/features/shell/WarmPageHeader.tsx";
import { useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { TeammateWorkspace } from "./TeammateWorkspace.tsx";

/** W11.4 Space-native Teammates warm atmospheric 2-pane split view. */
export function TeammatesPage() {
  const store = useWorkspaceStoreApi();
  const [adding, setAdding] = useState(false);
  const [summary, setSummary] = useState("");

  return (
    <WarmPage testId="teammates-page" look="w11.4">
      <WarmPageHeader
        icon="users"
        title="Teammates"
        subtitle={summary ? `· ${summary}` : undefined}
        actions={
          <>
            <WarmButton tone="quiet" size="sm" data-testid="teammates-import" onClick={() => store.getState().openTeammateImport()}>
              Import
            </WarmButton>
            <WarmButton
              tone="ink"
              size="sm"
              data-testid="space-teammates-new"
              style={{ color: "var(--eh-cta-fg)" }}
              icon={<Icon name="plus" className="h-3.5 w-3.5" aria-hidden="true" />}
              onClick={() => setAdding(true)}
            >
              New teammate
            </WarmButton>
          </>
        }
      />
      <TeammateWorkspace layout="split" adding={adding} onAddingChange={setAdding} onSummaryChange={setSummary} />
    </WarmPage>
  );
}
