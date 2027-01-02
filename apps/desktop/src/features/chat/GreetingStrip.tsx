import { Suspense, lazy, useEffect, useState } from "react";
import { CastTile, GREETING_INK, GREETING_WASH, useTheme, type SceneMode } from "@/design-system/index.ts";
import { useAgentsRuntime } from "@/plugins/agents/agentsRouteIds.ts";
import { useRoomSidebarOpenTab } from "@/features/chat/sidebar/roomSidebarStore.ts";
import { listSidebarRooms } from "@/features/shell/sidebarRooms.ts";
import { useShellCounts } from "@/features/shell/useShellCounts.ts";
import { greetingFor, waitingSentence } from "@/features/shell/waiting.ts";
import { navigateToTasksRoute, TASKS_ROUTE_IDS } from "@/plugins/tasks/tasksRouteIds.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";

// The village art is a large drawing: it loads after the first paint, so the entry bundle stays in budget.
const VillageStrip = lazy(() => import("@/design-system/theme/VillageStrip.tsx").then((m) => ({ default: m.VillageStrip })));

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
 * The Lead's greeting at the top of its chat (W1.1): the village along a ridge, sunlit in the Morning and at twilight in
 * the Evening, the Lead smiling, "Good morning, Alex. Most of it is handled." and what waits on you. The whole banner
 * opens what waits; it is gone when nothing does, and other chats never show it (their rows carry their own warm dot).
 */
export function GreetingStrip({ roomId }: { roomId: number }) {
  const store = useWorkspaceStoreApi();
  const rooms = useWorkspace((s) => s.state?.rooms);
  const agents = useWorkspace((s) => s.state?.agents);
  const ownerName = useWorkspace((s) => s.ownerName);
  const previewEvening = useWorkspace((s) => s.previewEvening);
  const { scheme } = useTheme();
  const agentsRuntime = useAgentsRuntime();
  const { needsCount } = useShellCounts();
  const now = useNow();
  const sidebarTab = useRoomSidebarOpenTab(roomId);

  const leadRoomId = listSidebarRooms(rooms ?? [], agents).mainRoom?.id ?? 1;
  // The banner leaves the room to the chat while Threads or Context is open beside it.
  if (roomId !== leadRoomId || needsCount <= 0 || sidebarTab != null) return null;

  const mode: SceneMode = scheme === "dark" ? "evening" : "morning";
  const ink = GREETING_INK[mode];
  const hello = previewEvening == null ? greetingFor(now) : previewEvening ? "Good evening" : "Good morning";
  const name = ownerName?.trim();

  return (
    <div className="shrink-0 px-5 pt-4" data-testid="greeting-strip">
      <button
        type="button"
        onClick={() => {
          if (!navigateToTasksRoute(store.getState().navigate, TASKS_ROUTE_IDS.needsYou)) {
            store.getState().navigate({ kind: "approvals" });
          }
        }}
        data-scene={mode}
        style={{ backgroundImage: GREETING_WASH[mode], color: ink.ink }}
        className="relative block h-24 w-full overflow-hidden rounded-[18px] text-left transition-[filter] duration-150 hover:brightness-[1.02] focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--eh-focus-ring)]"
      >
        <Suspense fallback={null}>
          <VillageStrip
            mode={mode}
            className="pointer-events-none absolute top-0 right-0 h-24 w-[600px] [mask-image:linear-gradient(90deg,transparent,black_46%)]"
          />
        </Suspense>
        {agentsRuntime ? (
          <agentsRuntime.TeammateAvatar
            role="lead"
            state="happy"
            size={111}
            decorative
            className="pointer-events-none absolute top-[-12px] left-[3.5px]"
          />
        ) : (
          <CastTile role="lead" size={56} radius={28} decorative className="pointer-events-none absolute top-[20px] left-[32px]" />
        )}
        <span className="absolute top-[18px] left-[122px] text-greeting font-semibold tracking-[-0.03em]">
          {hello}
          {name ? `, ${name}.` : "."} <span className="eh-serif-accent text-[1.12em] tracking-[-0.02em]">Most of it is handled.</span>
        </span>
        <span
          data-testid="greeting-strip-count"
          style={{ color: ink.sub }}
          className="absolute top-[50px] left-[122px] text-row font-medium"
        >
          {waitingSentence(needsCount)} →
        </span>
      </button>
    </div>
  );
}
