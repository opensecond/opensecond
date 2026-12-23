import { useEffect, useState } from "react";
import { CircularProgressRing, Icon, Popover, Tooltip, cn } from "@/design-system/index.ts";
import { RoomIconBadge } from "@/features/notifications/RoomIconBadge.tsx";
import { useRoomIsland } from "@/features/chat/roomIslandStore.ts";
import { openThreadInPane } from "@/features/chat/sidebar/openThread.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { livePillLabel, useLiveAgentWork, type LiveAgentWorkItem } from "./liveAgentWork.ts";

/** How long a piece of work has been running, short: "now", "12m", "1h 4m". */
export function formatRunningFor(since: string | null, nowMs = Date.now()): string {
  if (!since) return "";
  const ts = Date.parse(since);
  if (!Number.isFinite(ts)) return "";
  const min = Math.max(0, Math.floor((nowMs - ts) / 60_000));
  if (min < 1) return "now";
  if (min < 60) return `${min}m`;
  const hr = Math.floor(min / 60);
  if (hr < 24) return min % 60 ? `${hr}h ${min % 60}m` : `${hr}h`;
  return `${Math.floor(hr / 24)}d`;
}

/** The calm breathing dot that says the assistant is working (still when motion is reduced). */
function BreathingDot({ className }: { className?: string }) {
  return (
    <span aria-hidden="true" className={cn("relative inline-flex h-2 w-2 shrink-0", className)}>
      <span className="eh-breathe-dot absolute inset-0 rounded-full bg-[var(--eh-text)] opacity-40" />
      <span className="relative m-auto h-1.5 w-1.5 rounded-full bg-[var(--eh-text)]" />
    </span>
  );
}

/** One ring for several pieces of work: their steps added up (a sliver while none has a plan yet). */
function LiveRing({ items, size = 16 }: { items: readonly LiveAgentWorkItem[]; size?: number }) {
  const done = items.reduce((n, i) => n + (i.planTotal ? (i.planDone ?? 0) : 0), 0);
  const total = items.reduce((n, i) => n + (i.planTotal ?? 0), 0);
  return <CircularProgressRing done={done} total={total} state="running" size={size} />;
}

function LiveWorkRow({ item, nowMs, onOpen }: { item: LiveAgentWorkItem; nowMs: number; onOpen: () => void }) {
  const icon = useWorkspace(
    (s) => (s.roomNotificationsByRoom[item.roomId] ?? s.state?.rooms?.find((r) => r.id === item.roomId)?.notifications)?.icon,
  );
  const plan = item.planTotal ? `${item.planDone ?? 0}/${item.planTotal}` : null;
  const elapsed = formatRunningFor(item.since, nowMs);
  return (
    <button
      type="button"
      data-testid={`live-work-${item.id}`}
      onClick={onOpen}
      className="group flex w-full min-w-0 flex-col gap-1 rounded-[var(--eh-radius-row)] px-2.5 py-2 text-left transition-colors hover:bg-[var(--eh-nav-hover)] focus-visible:outline-2 focus-visible:outline-[var(--eh-focus-ring)]"
    >
      <span className="flex min-w-0 items-center gap-1.5 text-caption text-[var(--eh-text-faint)]">
        <RoomIconBadge icon={icon} roomName={item.roomName} roomKey={String(item.roomId)} size="xs" />
        <span className="min-w-0 truncate">{item.roomName}</span>
        {elapsed && <span className="ml-auto shrink-0 tabular-nums">{elapsed}</span>}
      </span>
      <span className="min-w-0 truncate text-list font-medium text-[var(--eh-text)]">{item.title}</span>
      {(plan || item.step) && (
        <span className="flex min-w-0 items-center gap-1.5 text-caption text-[var(--eh-text-muted)]">
          <LiveRing items={[item]} />
          {plan && <span className="shrink-0 font-medium tabular-nums text-[var(--eh-text-muted)]">{plan}</span>}
          {item.step && <span className="min-w-0 truncate">{item.step}</span>}
          <Icon
            name="arrow-right"
            aria-hidden="true"
            className="ml-auto h-3 w-3 shrink-0 opacity-0 transition-opacity group-hover:opacity-100 group-focus-visible:opacity-100"
          />
        </span>
      )}
    </button>
  );
}

/** The floating list of agent work running right now, across every room. */
function LiveWorkPopoverBody({ items, close }: { items: readonly LiveAgentWorkItem[]; close: () => void }) {
  const store = useWorkspaceStoreApi();
  const [nowMs, setNowMs] = useState(() => Date.now());
  useEffect(() => {
    const id = setInterval(() => setNowMs(Date.now()), 30_000);
    return () => clearInterval(id);
  }, []);

  const open = (item: LiveAgentWorkItem) => {
    close();
    if (item.taskId != null) openThreadInPane(store, { kind: "task", taskId: item.taskId, roomId: item.roomId });
    else if (item.sessionId) openThreadInPane(store, { kind: "session", sessionId: item.sessionId, roomId: item.roomId });
    else store.getState().selectRoom(item.roomId);
  };

  return (
    <div data-testid="live-work-popover" className="flex flex-col">
      <div className="flex items-center gap-2 border-b border-[var(--eh-border-subtle)] px-3 py-2.5">
        <BreathingDot />
        <span className="text-caption font-semibold text-[var(--eh-text)]">Working now</span>
        <span className="text-caption tabular-nums text-[var(--eh-text-faint)]">{items.length}</span>
      </div>
      <div className="flex max-h-[360px] flex-col gap-px overflow-y-auto p-1.5">
        {items.map((item) => (
          <LiveWorkRow key={item.id} item={item} nowMs={nowMs} onOpen={() => open(item)} />
        ))}
      </div>
      <div className="flex justify-end border-t border-[var(--eh-border-subtle)] px-3 py-2">
        <button
          type="button"
          data-testid="live-work-all-activity"
          onClick={() => {
            close();
            store.getState().navigate({ kind: "settings", pane: "activity" });
          }}
          className="rounded-[var(--eh-radius-sm)] text-caption font-medium text-[var(--eh-text-muted)] hover:text-[var(--eh-text)] hover:underline focus-visible:outline-2 focus-visible:outline-[var(--eh-focus-ring)]"
        >
          All activity →
        </button>
      </div>
    </div>
  );
}

/**
 * The sidebar's ambient pill, right above Settings (or, on the 52px rail, a breathing dot with its count): nothing at all
 * while the assistant is idle, or when the active room's visible RoomIsland already covers every running item.
 */
function LiveAgent({ rail }: { rail?: boolean }) {
  const items = useLiveAgentWork();
  const route = useWorkspace((s) => s.route);
  const activeRoomId = route.kind === "room" ? route.roomId : null;
  const island = useRoomIsland(activeRoomId ?? -1);
  if (items.length === 0) return null;
  if (activeRoomId !== null && island.visible && items.every((item) => item.roomId === activeRoomId)) return null;
  const label = livePillLabel(items);
  return (
    <Popover
      side="top"
      align="start"
      className="w-[320px] p-0"
      triggerClassName={rail ? undefined : "flex w-full min-w-0"}
      trigger={({ toggle, ...aria }) => {
        const props = { type: "button" as const, "aria-label": `Agent work: ${label}`, onClick: toggle, ...aria };
        return rail ? (
          <Tooltip content={label} side="right" delayMs={300}>
            <button
              data-testid="rail-live-agent"
              className="relative flex h-[36px] w-[36px] items-center justify-center rounded-[var(--eh-radius-row)] hover:bg-[var(--eh-nav-hover)]"
              {...props}
            >
              <BreathingDot className="h-2.5 w-2.5" />
              <span className="absolute right-1 bottom-1 text-micro font-semibold text-[var(--eh-text-faint)]">{items.length}</span>
            </button>
          </Tooltip>
        ) : (
          <button
            data-testid="live-agent-pill"
            className="mb-1 flex h-[30px] w-full max-w-full min-w-0 items-center overflow-hidden gap-2 rounded-full border border-[var(--eh-border-subtle)] bg-[var(--eh-control-fill)] px-3 text-left text-caption text-[var(--eh-text-muted)] hover:bg-[var(--eh-control-fill-hover)] hover:text-[var(--eh-text)]"
            {...props}
          >
            <LiveRing items={items} />
            <span className="min-w-0 flex-1 truncate font-medium">{label}</span>
            <Icon name="chevron-up" aria-hidden="true" className="ml-auto h-3 w-3 shrink-0 text-[var(--eh-text-faint)]" />
          </button>
        );
      }}
    >
      {(close) => <LiveWorkPopoverBody items={items} close={close} />}
    </Popover>
  );
}

export const LiveAgentPill = () => <LiveAgent />;
export const LiveAgentRailDot = () => <LiveAgent rail />;
