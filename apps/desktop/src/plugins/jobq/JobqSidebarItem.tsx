// License: PolyForm-Noncommercial-1.0.0

import { Icon, cn } from "@/design-system/index.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { JOBQ_PAGE_ROUTE_ID } from "./jobqRouteIds.ts";

/** Sidebar navigation button contributed by `@opensecond/ext-jobq` when enabled live on the server. */
export function JobqSidebarItem() {
  const store = useWorkspaceStoreApi();
  const route = useWorkspace((s) => s.route);
  const active = route.kind === "extension" && route.routeId === JOBQ_PAGE_ROUTE_ID;

  return (
    <button
      type="button"
      data-testid="sidebar-nav-jobq"
      aria-current={active ? "page" : undefined}
      onClick={() => store.getState().navigate({ kind: "extension", routeId: JOBQ_PAGE_ROUTE_ID })}
      className={cn(
        "flex h-9 w-full items-center gap-[11px] rounded-[10px] px-2.5 text-row transition-colors duration-150 focus-visible:outline-2 focus-visible:outline-[var(--eh-focus-ring)]",
        active
          ? "bg-[var(--eh-nav-active)] font-semibold text-[var(--eh-text)]"
          : "font-medium text-[var(--eh-text-muted)] hover:bg-[var(--eh-nav-hover)] hover:text-[var(--eh-text)]",
      )}
    >
      <Icon name="activity" className="h-4 w-4 shrink-0" aria-hidden="true" />
      <span className="truncate">Job Queue</span>
    </button>
  );
}

export default JobqSidebarItem;
