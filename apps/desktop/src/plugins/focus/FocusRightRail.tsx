import { useCallback, useEffect, useMemo, useRef, useState, useSyncExternalStore, type FormEvent } from "react";
import type { FocusExtractionStatusView, FocusFrameActionRequest, FocusRoomStateResponse, FocusStepView } from "@/api/types.ts";
import { Badge, Button, Chip, Icon, IconButton, Input, ProgressBar, cn, type IconName } from "@/design-system/index.ts";
import { openThreadInPane } from "@/features/chat/sidebar/openThread.ts";
import { isDesktopKernelBoundToStore } from "@/plugins/kernelRef.ts";
import type { PluginSlotComponentProps } from "@/plugins/registry.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { desktopFocusRoomStore, isStepDone, latestRoomEventKey, previewFocusState, publishRoomFocusState } from "./roomFocusState.ts";

const FOCUS_RAIL_OPEN_EVENT = "opensecond:focus-rail-open";

const SECTION_LABEL = "text-micro font-semibold uppercase tracking-[0.05em] text-[var(--eh-text-faint)]";
// The rail is the card's inspector: it shares the card's ground and stands apart by its hairline alone.
const RAIL = "flex h-full min-h-0 shrink-0 flex-col border-l border-[var(--eh-border)] bg-[var(--eh-bg)]";
const CARD = "flex flex-col gap-2.5 rounded-[var(--eh-radius-lg)] border border-[var(--eh-border)] bg-[var(--eh-card-bg)] p-3";

const STEP_LOOK: Partial<Record<FocusStepView["status"], [IconName, string]>> = {
  done: ["check-circle", "text-[var(--eh-success)]"],
  skipped: ["check-circle", "text-[var(--eh-text-faint)]"],
  blocked: ["alert-circle", "text-[var(--eh-warn)]"],
  doing: ["clock", "text-[var(--eh-text)]"],
};

/**
 * Why Focus isn't reading messages on its own, with one click to fix it: shown while the picked
 * Built-in AI can't run (Ember Lite without a sign-in, a custom model without an address) and
 * nothing else reads turns. Signed in, or reading on this device, it stays away.
 */
function ReadingNotice({ status }: { status: FocusExtractionStatusView }) {
  const store = useWorkspaceStoreApi();
  const lite = status.configuredMode === "auto_lite";
  const open = () => {
    // The Built-in AI & Privacy card reads this mark once, then scrolls into view and glows.
    if (!lite) sessionStorage.setItem("opensecond:reveal", "builtin-ai");
    store.getState().navigate({ kind: "settings", pane: lite ? "account" : "privacy" });
  };
  return (
    <div data-testid="focus-reading-notice" role="note" className={CARD}>
      <div className="flex items-start gap-2">
        <Icon name={lite ? "user" : "sparkles"} className="mt-0.5 h-3.5 w-3.5 shrink-0 text-[var(--eh-text-muted)]" />
        <div className="text-caption leading-snug">
          <p className="font-semibold">{lite ? "Sign in to turn on automatic Focus via Ember Lite" : status.hint}</p>
          <p className="mt-0.5 text-[var(--eh-text-muted)]">Until then, Focus follows task plans and anything you pin.</p>
        </div>
      </div>
      <Button size="sm" variant="secondary" className="self-start" onClick={open}>
        {lite ? "Sign in" : "Built-in AI settings"}
      </Button>
    </div>
  );
}

const subscribeDesktopFocusRoom = (listener: () => void): (() => void) => desktopFocusRoomStore.subscribe(listener);

/** Lazy `chat.rightRail` component: the room's active Focus frame with its steps, and the paused frames to resume. */
export function FocusRightRail({ context, events }: PluginSlotComponentProps) {
  const roomId = typeof context?.roomId === "number" ? context.roomId : 1;
  const forceExpanded = context?.forceExpanded === true;
  const initialOpenCreate = context?.openCreate === true;
  const onClose = typeof context?.onClose === "function" ? (context.onClose as () => void) : null;
  const client = useWorkspace((s) => s.getClient());
  const preview = useWorkspace((s) => s.connectionMode === "preview");
  const store = useWorkspaceStoreApi();

  const roomState = useSyncExternalStore(
    subscribeDesktopFocusRoom,
    () => desktopFocusRoomStore.getRoomState(roomId),
    () => desktopFocusRoomStore.getRoomState(roomId),
  );
  const [mutating, setMutating] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [collapsedOverride, setCollapsedOverride] = useState<boolean | null>(null);
  const [showCreateForm, setShowCreateForm] = useState(initialOpenCreate);
  const [newTitle, setNewTitle] = useState("");
  const [newSummary, setNewSummary] = useState("");
  const [newStepTitle, setNewStepTitle] = useState("");

  useEffect(() => {
    setCollapsedOverride(null);
    setShowCreateForm(initialOpenCreate);
    setError(null);
  }, [initialOpenCreate, roomId]);

  const loadState = useCallback(async () => {
    if (preview) {
      if (!desktopFocusRoomStore.getRoomState(roomId)) {
        publishRoomFocusState(roomId, previewFocusState(roomId));
      }
      return;
    }
    if (!client) {
      publishRoomFocusState(roomId, null);
      return;
    }
    try {
      publishRoomFocusState(roomId, await client.getFocusState(roomId));
      setError(null);
    } catch (err: unknown) {
      setError(err instanceof Error ? err.message : "Failed to load Focus state");
    }
  }, [client, preview, roomId]);

  const eventKey = useMemo(() => latestRoomEventKey(events, roomId), [events, roomId]);
  const lastEventKeyRef = useRef(eventKey);

  useEffect(() => {
    loadState().catch(() => undefined);
  }, [loadState]);

  useEffect(() => {
    if (eventKey === lastEventKeyRef.current) return;
    lastEventKeyRef.current = eventKey;
    if (!eventKey || isDesktopKernelBoundToStore(store)) return;
    loadState().catch(() => undefined);
  }, [eventKey, loadState, store]);

  useEffect(() => {
    const handler = (evt: Event) => {
      const detail = (evt as CustomEvent<{ roomId?: number; openCreate?: boolean } | null>).detail;
      if (!detail?.roomId || detail.roomId === roomId) {
        setCollapsedOverride(false);
        if (detail?.openCreate) setShowCreateForm(true);
      }
    };
    window.addEventListener(FOCUS_RAIL_OPEN_EVENT, handler);
    return () => window.removeEventListener(FOCUS_RAIL_OPEN_EVENT, handler);
  }, [roomId]);

  /** Runs one change and shows the state it returns; `done` runs only when it worked. */
  const act = (run: () => Promise<FocusRoomStateResponse | void>, done?: () => void) => {
    setMutating(true);
    run()
      .then((next) => {
        if (next) publishRoomFocusState(roomId, next);
        setError(null);
        done?.();
      })
      .catch((err: unknown) => setError(err instanceof Error ? err.message : "Focus action failed"))
      .finally(() => setMutating(false));
  };

  const frameAction = (req: Omit<FocusFrameActionRequest, "roomId">, done?: () => void) => {
    if (client) act(() => client.mutateFocusFrame({ ...req, roomId }), done);
  };

  const turnOn = () => {
    if (preview || !client) {
      if (roomState) {
        publishRoomFocusState(roomId, { ...roomState, extraction: { ...roomState.extraction, enabled: true } });
      }
    } else
      act(async () => {
        await client.setFocusConfig({ enabled: true });
        await loadState();
      });
  };

  const createFrame = (e: FormEvent) => {
    e.preventDefault();
    const title = newTitle.trim();
    if (!title) return;
    frameAction({ action: "create", title, summary: newSummary.trim() || undefined, push: true }, () => {
      setNewTitle("");
      setNewSummary("");
      setShowCreateForm(false);
      setCollapsedOverride(false);
    });
  };

  const activeFrame = roomState?.frames.find((f) => f.id === roomState.activeFrameId);
  const activeSteps = (roomState?.steps ?? [])
    .filter((s) => s.frameId === activeFrame?.id)
    .sort((a, b) => a.id.localeCompare(b.id, undefined, { numeric: true }));

  const addStep = (e: FormEvent) => {
    e.preventDefault();
    const title = newStepTitle.trim();
    if (!title || !activeFrame || !client) return;
    act(
      () => client.mutateFocusStep({ roomId, action: "add", frameId: activeFrame.id, title }),
      () => setNewStepTitle(""),
    );
  };

  const hasContent = Boolean(roomState?.frames.length);
  const isExpanded = forceExpanded ? collapsedOverride !== true : collapsedOverride !== null ? !collapsedOverride : hasContent;

  if (!isExpanded) {
    const count = roomState?.frames.filter((f) => f.status !== "archived").length ?? 0;
    return (
      <aside
        data-testid="focus-right-rail"
        data-collapsed="true"
        aria-label="Focus Stack Rail (Collapsed)"
        className={cn(RAIL, "w-10 items-center gap-2 py-2.5")}
      >
        <IconButton
          aria-label="Expand Focus Stack"
          tooltip="Focus Stack & Plan DAG"
          icon={<Icon name="layers" className="h-4 w-4" />}
          size="sm"
          onClick={() => setCollapsedOverride(false)}
        />
        {count > 0 && (
          <Badge tone={activeFrame ? "accent" : "neutral"} className="px-1.5 text-micro">
            {count}
          </Badge>
        )}
      </aside>
    );
  }

  const reading = roomState?.extraction;
  const focusOff = reading?.enabled === false;
  // Nothing reads turns because the picked Built-in AI can't run yet.
  const stuck = !focusOff && reading?.hint && reading.mode === "manual_and_tasks_only" ? reading : null;
  const taskId = activeFrame?.taskId ?? null;
  const fromTask = taskId !== null;
  const doneSteps = activeSteps.filter(isStepDone).length;
  const stuckSteps = activeSteps.filter((s) => s.status === "blocked").length;
  // Frames on the return stack first, in stack order, then any other open frame.
  const order = new Map((roomState?.returnStack ?? []).map((r, i) => [r.frameId, i]));
  const paused = (roomState?.frames ?? [])
    .filter((f) => f !== activeFrame && f.status !== "archived" && f.status !== "completed")
    .sort((a, b) => (order.get(a.id) ?? 1e9) - (order.get(b.id) ?? 1e9));
  const plus = <Icon name="plus" className="h-3.5 w-3.5" />;

  return (
    <aside
      data-testid="focus-right-rail"
      data-collapsed="false"
      aria-label="Focus Stack Rail"
      className={cn(RAIL, "w-[300px] gap-3 overflow-y-auto p-3 text-[var(--eh-text)]")}
    >
      <div className="flex items-center gap-1">
        <Icon name="layers" className="h-4 w-4 text-[var(--eh-text)]" />
        <span className="ml-0.5 flex-1 text-list font-semibold">Focus</span>
        {!focusOff && (
          <IconButton
            aria-label="New focus frame"
            tooltip="New focus frame"
            icon={plus}
            size="sm"
            onClick={() => setShowCreateForm((prev) => !prev)}
          />
        )}
        <IconButton
          aria-label="Collapse Focus Stack"
          tooltip="Collapse Focus rail"
          icon={<Icon name="chevron-right" className="h-3.5 w-3.5" />}
          size="sm"
          onClick={() => (onClose ? onClose() : setCollapsedOverride(true))}
        />
      </div>

      {error && (
        <p role="alert" className="text-caption text-[var(--eh-danger-text)]">
          {error}
        </p>
      )}

      {focusOff ? (
        <Button variant="primary" size="sm" data-testid="focus-turn-on" loading={mutating} onClick={turnOn}>
          Turn on Focus
        </Button>
      ) : (
        <>
          {showCreateForm && (
            <form onSubmit={createFrame} className={CARD}>
              <Input
                inputSize="sm"
                placeholder="Focus title..."
                aria-label="New focus title"
                value={newTitle}
                onChange={(e) => setNewTitle(e.target.value)}
                disabled={mutating}
              />
              <Input
                inputSize="sm"
                placeholder="Optional summary..."
                aria-label="New focus summary"
                value={newSummary}
                onChange={(e) => setNewSummary(e.target.value)}
                disabled={mutating}
              />
              <div className="flex justify-end gap-1.5">
                <Button size="sm" variant="ghost" onClick={() => setShowCreateForm(false)}>
                  Cancel
                </Button>
                <Button size="sm" variant="primary" type="submit" disabled={mutating || !newTitle.trim()}>
                  Push Focus
                </Button>
              </div>
            </form>
          )}

          {stuck && !activeFrame && <ReadingNotice status={stuck} />}

          {!hasContent && !showCreateForm && (
            <p data-testid="focus-explainer" className="text-caption leading-relaxed text-[var(--eh-text-muted)]">
              Focus keeps track of what you&apos;re working on in this room.
              <br />
              It follows your messages, task plans and anything you pin, so replies stay on track.
            </p>
          )}

          {activeFrame && (
            <section className={CARD}>
              <div>
                <div className="flex items-center gap-1.5">
                  <Badge tone="accent" dot>
                    Active
                  </Badge>
                  {activeFrame.pinned && <Badge tone="neutral">Pinned</Badge>}
                  {fromTask && (
                    <Chip
                      label={`T-${taskId}`}
                      leading={<Icon name="list-checks" className="h-3 w-3" />}
                      onClick={() => openThreadInPane(store, { kind: "task", taskId })}
                    />
                  )}
                </div>
                <h4 className="mt-1.5 text-list font-semibold leading-snug">{activeFrame.title}</h4>
                {activeFrame.summary && (
                  <p className="mt-0.5 text-caption leading-snug text-[var(--eh-text-muted)]">{activeFrame.summary}</p>
                )}
              </div>

              {activeSteps.length > 0 && (
                <ProgressBar
                  value={activeFrame.progress * 100}
                  showValue
                  label={`${doneSteps}/${activeSteps.length} steps${stuckSteps > 0 ? ` · ${stuckSteps} blocked` : ""}`}
                  size="sm"
                  tone={stuckSteps > 0 ? "warn" : "accent"}
                />
              )}

              <div className="flex gap-1.5">
                <Button
                  size="sm"
                  variant="secondary"
                  disabled={mutating}
                  iconLeft={<Icon name="pause" className="h-3 w-3" />}
                  onClick={() => frameAction({ action: "suspend", frameId: activeFrame.id })}
                >
                  Suspend
                </Button>
                <Button
                  size="sm"
                  variant="subtle"
                  disabled={mutating}
                  iconLeft={<Icon name="check-circle" className="h-3 w-3" />}
                  onClick={() => frameAction({ action: "pop", targetStatus: "completed" })}
                >
                  Complete & Pop
                </Button>
              </div>

              <div className="flex flex-col gap-1 border-t border-[var(--eh-border-subtle)] pt-2">
                <span className={SECTION_LABEL}>{fromTask ? `Steps from T-${taskId} plan` : "Steps"}</span>
                {activeSteps.length === 0 && <span className="text-caption text-[var(--eh-text-faint)]">No steps yet.</span>}
                {activeSteps.map((step) => {
                  const [icon, tone] = STEP_LOOK[step.status] ?? ["circle", "text-[var(--eh-text-faint)]"];
                  const done = step.status === "done";
                  return (
                    <button
                      key={step.id}
                      type="button"
                      role="checkbox"
                      aria-checked={isStepDone(step)}
                      aria-label={step.title}
                      disabled={mutating || fromTask}
                      title={fromTask ? "Ticked from the task's plan" : undefined}
                      onClick={() =>
                        client &&
                        act(() =>
                          client.mutateFocusStep({ roomId, action: "update", stepId: step.id, status: isStepDone(step) ? "todo" : "done" }),
                        )
                      }
                      className={cn(
                        "flex items-start gap-2 rounded-[var(--eh-radius-sm)] px-1.5 py-1 text-left text-caption leading-snug enabled:hover:bg-[var(--eh-hover)] disabled:cursor-default",
                        done && "line-through opacity-70",
                      )}
                    >
                      <Icon name={icon} className={cn("mt-0.5 h-3.5 w-3.5 shrink-0", tone)} />
                      {step.title}
                    </button>
                  );
                })}
                {!fromTask && (
                  <form onSubmit={addStep} className="mt-1 flex items-center gap-1.5">
                    <div className="min-w-0 flex-1">
                      <Input
                        inputSize="sm"
                        placeholder="Add a step..."
                        aria-label="New step title"
                        value={newStepTitle}
                        onChange={(e) => setNewStepTitle(e.target.value)}
                        disabled={mutating}
                      />
                    </div>
                    <IconButton
                      aria-label="Add step"
                      tooltip="Add step"
                      type="submit"
                      variant="secondary"
                      size="sm"
                      icon={plus}
                      disabled={mutating || !newStepTitle.trim()}
                    />
                  </form>
                )}
              </div>
            </section>
          )}

          {paused.length > 0 && (
            <section className="flex flex-col gap-1">
              <span className={SECTION_LABEL}>Paused</span>
              {paused.map((frame) => (
                <div key={frame.id} className="flex items-center justify-between gap-2 py-0.5 pl-1">
                  <span className="truncate text-caption">{frame.title}</span>
                  <IconButton
                    aria-label={`Resume ${frame.title}`}
                    tooltip="Resume"
                    icon={<Icon name="play" className="h-3.5 w-3.5" />}
                    size="sm"
                    disabled={mutating}
                    onClick={() => frameAction({ action: "activate", frameId: frame.id })}
                  />
                </div>
              ))}
            </section>
          )}
        </>
      )}
    </aside>
  );
}

export default FocusRightRail;
