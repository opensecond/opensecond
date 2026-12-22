import { Suspense, lazy } from "react";
import { Drawer } from "@/design-system/index.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { openThreadInPane } from "./sidebar/openThread.ts";
import { TraceStepsList, formatTraceSummary } from "./TraceStepsList.tsx";

// Developer Mode only: the gates' math for the turn, in the Lab's own chunk.
const LazyMathReceipt = lazy(() => import("@/features/lab/MathReceipt.tsx").then((m) => ({ default: m.MathReceipt })));

/** Slide-over drawer inspecting a message's tool steps, touched files, commands, and exits. */
export function TraceDrawer() {
  const store = useWorkspaceStoreApi();
  const drawer = useWorkspace((s) => s.traceDrawer);
  const developerMode = useWorkspace((s) => s.developerMode);

  return (
    <Drawer
      open={Boolean(drawer)}
      onOpenChange={(next) => {
        if (!next) store.getState().closeTrace();
      }}
      title={drawer ? `Message #${drawer.messageId} Trace` : "Turn Trace"}
      subtitle={drawer?.trace ? formatTraceSummary(drawer.trace.summary) : undefined}
      widthPx={480}
    >
      {drawer?.loading && <p className="text-list text-[var(--eh-text-muted)]">Loading turn trace…</p>}
      {drawer?.error && <p className="text-list text-[var(--eh-danger)]">{drawer.error}</p>}
      {drawer?.trace && (
        <TraceStepsList
          steps={drawer.trace.steps}
          cut={drawer.trace.cut}
          sessionId={drawer.trace.session}
          onOpenSession={(sessionId) => {
            store.getState().closeTrace();
            openThreadInPane(store, { kind: "session", sessionId });
          }}
        />
      )}
      {drawer && developerMode && (
        <Suspense fallback={null}>
          <LazyMathReceipt messageId={drawer.messageId} />
        </Suspense>
      )}
    </Drawer>
  );
}
