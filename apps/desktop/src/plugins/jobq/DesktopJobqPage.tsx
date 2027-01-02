// License: PolyForm-Noncommercial-1.0.0

import { useMemo } from "react";
import { JobqBoardPage } from "@opensecond/ext-jobq/desktop";
import "@opensecond/ext-jobq/desktop/jobq.css";
import { getDesktopHostHttpForClient } from "@/plugins/hostHttp.ts";
import { useWorkspace } from "@/state/WorkspaceContext.tsx";

/** Lazy Desktop host adapter wiring `@opensecond/ext-jobq/desktop` onto the active workspace client. */
export function DesktopJobqPage() {
  const client = useWorkspace((s) => s.getClient());
  const http = useMemo(() => (client ? getDesktopHostHttpForClient(client) : null), [client]);

  if (!http) {
    return (
      <div data-testid="jobq-offline" className="flex min-h-0 flex-1 items-center justify-center p-8 text-sm text-[var(--eh-text-muted)]">
        Connect to your OpenSecond server to inspect or submit jobs to the distributed queue.
      </div>
    );
  }

  return <JobqBoardPage http={http} />;
}

export default DesktopJobqPage;
