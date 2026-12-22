import { Icon } from "@/design-system/index.ts";
import { WarmButton, WarmPage } from "@/design-system/warm/Warm.tsx";
import { WarmPageHeader } from "@/features/shell/WarmPageHeader.tsx";
import { useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { TeammateWorkspace } from "./TeammateWorkspace.tsx";
import "./teammates.css";

/** Space-native Teammates view: grouped cleanly by Space beside a calm, minimal teammate profile. */
export function TeammatesPage() {
  const store = useWorkspaceStoreApi();

  return (
    <WarmPage testId="teammates-page" look="w4.2">
      <WarmPageHeader
        icon="users"
        title="Teammates"
        actions={
          <WarmButton
            size="sm"
            data-testid="teammates-import"
            icon={<Icon name="upload" className="h-4 w-4" aria-hidden="true" />}
            onClick={() => store.getState().openTeammateImport()}
          >
            Import
          </WarmButton>
        }
      />
      <div className="wk-scroll">
        <section className="wk-pg">
          <h1 className="wk-h1">Teammates</h1>
          <p className="wk-sub">Grouped by Space. Talk to your main assistant to add or adjust anyone.</p>
          <TeammateWorkspace />
        </section>
      </div>
    </WarmPage>
  );
}
