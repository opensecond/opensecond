import { useEffect, useRef, useState } from "react";
import { Button, CircularProgressRing, Icon, IconButton, useToast, type RingState } from "@/design-system/index.ts";
import { fireAndForget } from "@/features/phase3Data.ts";
import type { RoomAgentThread } from "@/features/shell/liveAgentWork.ts";
import { useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { hideIsland, useRoomIsland } from "./roomIslandStore.ts";
import { openThreadInPane } from "./sidebar/openThread.ts";

/** The room canvas keeps this much room above its first message, so the island floats over empty space. */
export const ROOM_ISLAND_CLEARANCE = 56;

/** The collapsed pill stays centered and keeps 100px clear on each side, past the Focus toggle at the top right. */
const ISLAND_PILL_MAX_WIDTH = "min(440px, calc(100% - 200px))";

/** A thread's ring: its share of steps, amber while it waits on you, a check once it has finished. */
export function ThreadRing({ thread, size = 16 }: { thread: RoomAgentThread; size?: number }) {
  const state: RingState = thread.waiting ? "waiting" : thread.finished ? "done" : thread.running ? "running" : "idle";
  return <CircularProgressRing done={thread.planDone ?? 0} total={thread.planTotal ?? 0} state={state} size={size} />;
}

function stepLine(thread: RoomAgentThread): string {
  const plan = thread.planTotal ? `${thread.planDone ?? 0}/${thread.planTotal} · ` : "";
  const where = thread.place && thread.policy !== "guarded" ? ` · ${thread.place}` : "";
  return plan + (thread.waiting ? "Waiting on you" : thread.running ? (thread.step ?? "Working") : "Ready for review") + where;
}

/** A thread's handle in test ids: its task, else its session. */
const ref = (thread: RoomAgentThread) => thread.taskId ?? thread.sessionId;

/**
 * A room's live agent work as a Dynamic Island: a small centered pill floating over the top of the chat (the lead thread,
 * its ring, +N more), opening into a floating card with each live thread and its controls. Only work that runs, waits on
 * you or has just finished shows; Hide tucks it into the room's header until something new happens.
 */
export function RoomIsland({ roomId, roomName }: { roomId: number; roomName: string }) {
  const store = useWorkspaceStoreApi();
  const { pushToast } = useToast();
  const { threads, visible } = useRoomIsland(roomId);
  const [open, setOpen] = useState(false);
  const [confirmStop, setConfirmStop] = useState<string | null>(null);
  const rootRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => setOpen(false), [roomId]);

  useEffect(() => {
    if (!open) return undefined;
    const onDown = (e: MouseEvent) => {
      if (rootRef.current && !rootRef.current.contains(e.target as Node)) setOpen(false);
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        setOpen(false);
      }
    };
    document.addEventListener("mousedown", onDown);
    document.addEventListener("keydown", onKey, true);
    return () => {
      document.removeEventListener("mousedown", onDown);
      document.removeEventListener("keydown", onKey, true);
    };
  }, [open]);

  if (!visible) return null;
  const lead = threads[0]!;
  const more = threads.length - 1;
  const waitingCount = threads.filter((t) => t.waiting).length;
  const liveCount = threads.length - waitingCount;
  const summaryCopy = waitingCount > 0 ? `${liveCount} live · ${waitingCount} needs you` : `${threads.length}`;
  const openThread = (thread: RoomAgentThread) => {
    setOpen(false);
    if (thread.taskId != null) openThreadInPane(store, { kind: "task", taskId: thread.taskId, roomId });
    else if (thread.sessionId) openThreadInPane(store, { kind: "session", sessionId: thread.sessionId, roomId });
  };
  const hide = () => {
    setOpen(false);
    hideIsland(roomId, threads);
  };
  const stop = async (thread: RoomAgentThread) => {
    setConfirmStop(null);
    const s = store.getState();
    const client = s.connectionMode === "preview" ? null : s.getClient();
    try {
      if (client) {
        if (thread.taskId != null) await client.applySettings({ taskStop: thread.taskId });
        else if (thread.sessionId) await client.stopSession(thread.sessionId);
        await s.refreshRoomState();
      }
      pushToast({ tone: "info", title: "Stopped", description: thread.title });
    } catch (err: unknown) {
      pushToast({ tone: "danger", title: "Could not stop", description: err instanceof Error ? err.message : thread.title });
    }
  };
  const shell = "eh-overlay-surface border border-[var(--eh-border)] bg-[var(--eh-surface-popover)]";

  return (
    <div className="pointer-events-none absolute inset-x-0 top-2.5 z-30 flex justify-center px-4">
      {/* Hit area hugs the pill or card, so the chat and Focus toggle beside it stay clickable and clicks there close the card. */}
      <div
        ref={rootRef}
        data-testid="room-island"
        data-open={open}
        className={open ? "pointer-events-auto flex w-full min-w-0" : "pointer-events-auto flex min-w-0"}
        style={{ maxWidth: open ? 468 : ISLAND_PILL_MAX_WIDTH }}
      >
        {open ? (
          <section
            aria-label={`Live in ${roomName}`}
            className={`eh-island-panel w-full overflow-hidden shadow-[var(--eh-shadow-lg)] ${shell}`}
            style={{ maxWidth: 468, borderRadius: 20 }}
          >
            <header className="flex items-center gap-2 py-2 pr-2 pl-4">
              <span className="truncate text-caption font-semibold text-[var(--eh-text)]">Live in {roomName}</span>
              <span data-testid="room-island-summary" className="text-caption tabular-nums text-[var(--eh-text-faint)]">
                {summaryCopy}
              </span>
              <Button
                size="sm"
                variant="ghost"
                className="ml-auto"
                data-testid="room-island-hide"
                iconLeft={<Icon name="x" className="h-3 w-3" aria-hidden="true" />}
                onClick={hide}
              >
                Hide
              </Button>
              <IconButton
                size="sm"
                variant="ghost"
                aria-label="Collapse"
                icon={<Icon name="chevron-up" className="h-3.5 w-3.5" />}
                onClick={() => setOpen(false)}
              />
            </header>
            <div className="flex max-h-[360px] flex-col gap-px overflow-y-auto border-t border-[var(--eh-border-subtle)] p-1.5">
              {threads.map((thread) => (
                <div
                  key={thread.id}
                  data-testid={`room-thread-${ref(thread)}`}
                  className="flex items-center gap-2.5 rounded-[var(--eh-radius-md)] py-1.5 pr-1.5 pl-2.5 hover:bg-[var(--eh-nav-hover)]"
                >
                  <ThreadRing thread={thread} size={18} />
                  <button
                    type="button"
                    onClick={() => openThread(thread)}
                    className="flex min-w-0 flex-1 flex-col text-left focus-visible:outline-2 focus-visible:outline-[var(--eh-focus-ring)]"
                  >
                    <span className="truncate text-list font-medium text-[var(--eh-text)]">{thread.title}</span>
                    <span className="truncate text-caption text-[var(--eh-text-muted)]">{stepLine(thread)}</span>
                  </button>
                  {thread.running ? (
                    <Button
                      size="sm"
                      variant={confirmStop === thread.id ? "danger" : "secondary"}
                      data-testid={`room-thread-stop-${ref(thread)}`}
                      onClick={() => (confirmStop === thread.id ? fireAndForget(stop(thread)) : setConfirmStop(thread.id))}
                    >
                      {confirmStop === thread.id ? "Stop?" : "Stop"}
                    </Button>
                  ) : thread.waiting ? (
                    <Button
                      size="sm"
                      variant="primary"
                      data-testid={`room-thread-review-${ref(thread)}`}
                      onClick={() => openThread(thread)}
                    >
                      Review
                    </Button>
                  ) : null}
                </div>
              ))}
            </div>
          </section>
        ) : (
          <div className={`group flex min-w-0 items-center rounded-full pr-1 shadow-[var(--eh-shadow-md)] ${shell}`} style={{ height: 34 }}>
            <button
              type="button"
              data-testid="room-island-pill"
              aria-expanded={false}
              aria-label={`Live in ${roomName}: ${lead.title}${more > 0 ? `, and ${more} more` : ""}`}
              onClick={() => setOpen(true)}
              className="flex h-full min-w-0 items-center gap-2 rounded-full pr-1.5 pl-3.5 text-left focus-visible:outline-2 focus-visible:outline-[var(--eh-focus-ring)]"
            >
              <ThreadRing thread={lead} />
              <span className="min-w-0 truncate text-caption font-medium text-[var(--eh-text)]">{lead.title}</span>
              {lead.planTotal ? (
                <span className="shrink-0 text-caption font-semibold tabular-nums text-[var(--eh-text-muted)]">
                  {lead.planDone ?? 0}/{lead.planTotal}
                </span>
              ) : null}
              {more > 0 && (
                <span
                  data-testid="room-island-more"
                  className="inline-flex shrink-0 items-center gap-1 rounded-full bg-[var(--eh-control-fill)] px-1.5 text-micro font-semibold tabular-nums text-[var(--eh-text-muted)]"
                >
                  {/* Another thread waits on you: a sun amber dot by the count. */}
                  {threads.slice(1).some((t) => t.waiting) && (
                    <span aria-hidden="true" data-tone="waiting" className="block h-2 w-2 rounded-full bg-[var(--eh-sun)]" />
                  )}
                  +{more}
                </span>
              )}
              {waitingCount > 0 && more === 0 && (
                <span
                  data-testid="room-island-waiting-dot"
                  aria-hidden="true"
                  data-tone="waiting"
                  className="block h-2 w-2 shrink-0 rounded-full bg-[var(--eh-sun)]"
                />
              )}
              <Icon name="chevron-down" aria-hidden="true" className="h-3 w-3 shrink-0 text-[var(--eh-text-faint)]" />
            </button>
            <IconButton
              size="sm"
              variant="ghost"
              data-testid="room-island-hide-pill"
              aria-label="Hide live work"
              className="opacity-0 transition-opacity group-hover:opacity-100 focus-visible:opacity-100"
              icon={<Icon name="x" className="h-3 w-3" />}
              onClick={hide}
            />
          </div>
        )}
      </div>
    </div>
  );
}
