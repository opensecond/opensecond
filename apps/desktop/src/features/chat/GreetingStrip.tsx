import { useEffect, useState } from "react";
import { Icon } from "@/design-system/index.ts";
import { listSidebarRooms } from "@/features/shell/sidebarRooms.ts";
import { useShellCounts } from "@/features/shell/useShellCounts.ts";
import { greetingFor, waitingThings } from "@/features/shell/waiting.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";

/** How often the greeting looks at the clock, so a page left open from morning into evening says so. */
const CLOCK_TICK_MS = 5 * 60_000;

export function useNow(): Date {
  const [now, setNow] = useState(() => new Date());
  useEffect(() => {
    const id = window.setInterval(() => setNow(new Date()), CLOCK_TICK_MS);
    return () => window.clearInterval(id);
  }, []);
  return now;
}

/**
 * The warm line at the top of the Lead's chat: "Good morning · 3 things waiting for your yes →". It opens what waits,
 * and it is gone when nothing does. Other chats never show it; their rows in the sidebar carry their own warm dot.
 */
export function GreetingStrip({ roomId }: { roomId: number }) {
  const store = useWorkspaceStoreApi();
  const rooms = useWorkspace((s) => s.state?.rooms);
  const agents = useWorkspace((s) => s.state?.agents);
  const { needsCount } = useShellCounts();
  const now = useNow();

  const leadRoomId = listSidebarRooms(rooms ?? [], agents).mainRoom?.id ?? 1;
  if (roomId !== leadRoomId || needsCount <= 0) return null;

  return (
    <div className="shrink-0 px-4 pt-3" data-testid="greeting-strip">
      <button
        type="button"
        onClick={() => store.getState().navigate({ kind: "needs" })}
        className="mx-auto flex w-full max-w-column items-center gap-3 rounded-[var(--eh-radius-card)] border border-[var(--eh-border-subtle)] bg-[var(--eh-sun-soft)] px-4 py-2.5 text-left transition-colors duration-150 hover:border-[var(--eh-border)] focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--eh-focus-ring)]"
      >
        <span aria-hidden="true" className="h-2.5 w-2.5 shrink-0 rounded-full bg-[var(--eh-sun)]" />
        <span className="min-w-0 flex-1 truncate text-list text-[var(--eh-text)]">
          <span className="font-semibold">{greetingFor(now)}</span>
          <span className="text-[var(--eh-text-muted)]"> · </span>
          <span data-testid="greeting-strip-count">{waitingThings(needsCount)}</span>
        </span>
        <Icon name="arrow-right" aria-hidden="true" className="h-3.5 w-3.5 shrink-0 text-[var(--eh-text)]" />
      </button>
    </div>
  );
}
