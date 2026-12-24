import { useCallback, useEffect, useMemo, useState } from "react";
import type { ScheduledItem, ScheduledPage } from "@/api/types.ts";
import { taskKey } from "@/api/wire.ts";
import { Button, Card, CardBody, EmptyState, Select, cn, useToast, Icon } from "@/design-system/index.ts";
import { PREVIEW_SCHEDULED } from "@/features/phase4PreviewData.ts";
import { loadQuietHours, type QuietHoursConfig } from "@/state/quietHours.ts";
import { openThreadInPane } from "@/features/chat/sidebar/openThread.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";

const KIND_LABELS: Record<string, string> = {
  watch: "Watch",
  checkin: "Check-in",
  routine: "Routine",
  prep: "Meeting prep",
  unit: "Timer unit",
};

type BucketKey = "next_hour" | "today" | "tomorrow" | "this_week" | "this_month" | "later" | "none";

const BUCKETS: Array<{ key: BucketKey; label: string }> = [
  { key: "next_hour", label: "Next hour" },
  { key: "today", label: "Today" },
  { key: "tomorrow", label: "Tomorrow" },
  { key: "this_week", label: "This week" },
  { key: "this_month", label: "This month" },
  { key: "later", label: "Later" },
  { key: "none", label: "No next run" },
];

function bucketForItem(item: ScheduledItem): BucketKey {
  if (!item.nextAt) return "none";
  const now = new Date();
  const next = new Date(item.nextAt);
  if (Number.isNaN(next.getTime())) return "none";
  const diffSec = (next.getTime() - now.getTime()) / 1000;
  if (diffSec < 3600) return "next_hour";

  const todayMidnight = new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime();
  const nextMidnight = new Date(next.getFullYear(), next.getMonth(), next.getDate()).getTime();
  const dayDiff = Math.round((nextMidnight - todayMidnight) / 86_400_000);
  if (dayDiff <= 0) return "today";
  if (dayDiff === 1) return "tomorrow";
  if (dayDiff <= 6) return "this_week";
  if (dayDiff <= 30) return "this_month";
  return "later";
}

function formatTimeCell(iso: string | null | undefined): { primary: string; relative: string | null; soon: boolean } {
  if (!iso) return { primary: "—", relative: null, soon: false };
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return { primary: "—", relative: null, soon: false };
  const diffSec = Math.round((d.getTime() - Date.now()) / 1000);
  const now = new Date();
  const dayDiff = Math.round(
    (new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime() -
      new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime()) /
      86_400_000,
  );
  const primary =
    dayDiff <= 1
      ? d.toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" })
      : dayDiff <= 6
        ? d.toLocaleDateString(undefined, { weekday: "short", hour: "numeric", minute: "2-digit" })
        : d.toLocaleDateString(undefined, { month: "short", day: "numeric" });

  if (diffSec >= 24 * 3600) return { primary, relative: null, soon: false };
  if (diffSec < 60) return { primary, relative: "now", soon: true };
  const mins = Math.floor(diffSec / 60);
  const relative = mins < 60 ? `in ${mins}m` : `in ${Math.floor(mins / 60)}h ${mins % 60}m`;
  return { primary, relative, soon: diffSec < 3600 };
}

function KindIcon({ kind }: { kind: string }) {
  switch (kind) {
    case "watch":
      return <Icon name="eye" className="h-4 w-4 shrink-0 text-[var(--eh-text)]" />;
    case "checkin":
      return <Icon name="alarm" className="h-4 w-4 shrink-0 text-[var(--eh-info)]" />;
    case "routine":
      return <Icon name="repeat" className="h-4 w-4 shrink-0 text-[var(--eh-success)]" />;
    case "prep":
      return <Icon name="users" className="h-4 w-4 shrink-0 text-[var(--eh-warn)]" />;
    case "unit":
      return <Icon name="cog" className="h-4 w-4 shrink-0 text-[var(--eh-text-muted)]" />;
    default:
      return <Icon name="clock" className="h-4 w-4 shrink-0 text-[var(--eh-text-muted)]" />;
  }
}

export interface ScheduledPageProps {
  embedded?: boolean;
}

/** Running watches, scheduled check-ins, routines & quiet hours overview. */
export function ScheduledPage({ embedded = false }: ScheduledPageProps = {}) {
  const store = useWorkspaceStoreApi();
  const { pushToast } = useToast();
  const state = useWorkspace((s) => s.state);
  const connectionMode = useWorkspace((s) => s.connectionMode);

  const [page, setPage] = useState<ScheduledPage | null>(() => (connectionMode === "preview" ? PREVIEW_SCHEDULED : null));
  const [quietHours, setQuietHours] = useState<QuietHoursConfig>(() => loadQuietHours());
  const [roomFilter, setRoomFilter] = useState<string>("all");
  const [kindFilter, setKindFilter] = useState<string>("all");
  const [runsFilter, setRunsFilter] = useState<"all" | "today" | "week" | "month">("all");
  const [busyId, setBusyId] = useState<string | null>(null);

  useEffect(() => {
    const onChanged = (evt: Event) => {
      const detail = (evt as CustomEvent<QuietHoursConfig>).detail;
      if (detail) setQuietHours(detail);
      else setQuietHours(loadQuietHours());
    };
    window.addEventListener("opensecond:quiet-hours-changed", onChanged);
    return () => window.removeEventListener("opensecond:quiet-hours-changed", onChanged);
  }, []);

  const loadScheduled = useCallback(async () => {
    const client = store.getState().getClient();
    if (!client || connectionMode === "preview") {
      setPage((prev) => (connectionMode === "preview" ? (prev ?? PREVIEW_SCHEDULED) : prev));
      return;
    }
    try {
      const next = await client.listScheduled();
      setPage(next);
    } catch {
      // Keep last page
    }
  }, [connectionMode, store]);

  useEffect(() => {
    loadScheduled().catch(() => undefined);
    if (connectionMode === "preview") return undefined;
    const id = setInterval(() => {
      loadScheduled().catch(() => undefined);
    }, 60_000);
    return () => clearInterval(id);
  }, [loadScheduled, connectionMode]);

  const roomsById = useMemo(() => {
    const map = new Map<number, string>();
    for (const r of state?.rooms ?? []) map.set(r.id, r.name);
    return map;
  }, [state?.rooms]);

  const items = useMemo(() => page?.items ?? [], [page?.items]);

  const filtered = useMemo(() => {
    return items.filter((item) => {
      if (roomFilter !== "all" && String(item.room) !== roomFilter) return false;
      if (kindFilter !== "all" && item.kind !== kindFilter) return false;
      if (runsFilter !== "all") {
        const b = bucketForItem(item);
        if (b === "none") return false;
        if (runsFilter === "today" && b !== "next_hour" && b !== "today") return false;
        if (runsFilter === "week" && (b === "this_month" || b === "later")) return false;
        if (runsFilter === "month" && b === "later") return false;
      }
      return true;
    });
  }, [items, roomFilter, kindFilter, runsFilter]);

  const grouped = useMemo(() => {
    const map = new Map<BucketKey, ScheduledItem[]>();
    for (const b of BUCKETS) map.set(b.key, []);
    for (const item of filtered) {
      map.get(bucketForItem(item))?.push(item);
    }
    return map;
  }, [filtered]);

  const distinctRooms = useMemo(() => [...new Set(items.map((i) => i.room))].sort((a, b) => a - b), [items]);

  const stopWatch = async (item: ScheduledItem) => {
    if (!item.watch) return;
    setBusyId(item.id);
    try {
      const client = store.getState().getClient();
      if (!client || connectionMode === "preview") {
        setPage((prev) => (prev ? { items: prev.items.filter((x) => x.id !== item.id) } : prev));
        pushToast({ title: `Stopped watch "${item.title}"`, tone: "info" });
      } else {
        await client.applySettings({ stopWatch: item.watch });
        await loadScheduled();
        pushToast({ title: "Watch stopped", tone: "success" });
      }
    } catch (err) {
      pushToast({ title: "Watch not stopped", description: err instanceof Error ? err.message : "Error", tone: "danger" });
    } finally {
      setBusyId(null);
    }
  };

  const cancelCheckin = async (item: ScheduledItem) => {
    if (!item.checkin) return;
    setBusyId(item.id);
    try {
      const client = store.getState().getClient();
      if (!client || connectionMode === "preview") {
        setPage((prev) => (prev ? { items: prev.items.filter((x) => x.id !== item.id) } : prev));
        pushToast({ title: `Cancelled check-in "${item.title}"`, tone: "info" });
      } else {
        await client.applySettings({ cancelCheckin: item.checkin });
        await loadScheduled();
        pushToast({ title: "Check-in cancelled", tone: "success" });
      }
    } catch (err) {
      pushToast({ title: "Check-in not cancelled", description: err instanceof Error ? err.message : "Error", tone: "danger" });
    } finally {
      setBusyId(null);
    }
  };

  const routines = items.filter((i) => i.kind === "routine" || i.kind === "prep");
  const hasFilters = roomFilter !== "all" || kindFilter !== "all" || runsFilter !== "all";

  const content = (
    <div className={cn("flex flex-col", embedded ? "gap-4" : "mx-auto w-full max-w-[920px] gap-5")}>
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          {!embedded && <h1 className="text-section-title font-bold tracking-[-0.02em] text-[var(--eh-text)]">Scheduled</h1>}
          <p className="text-caption text-[var(--eh-text-muted)]">
            Every channel’s watches, check-ins, and recurring routines, soonest first.
          </p>
        </div>
        <Button
          size="sm"
          variant="secondary"
          iconLeft={<Icon name="refresh" className="h-3.5 w-3.5" />}
          onClick={() => {
            loadScheduled().catch(() => undefined);
          }}
        >
          Refresh
        </Button>
      </div>

      {/* Routines & Quiet Hours Overview Card */}
      <Card className="border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)]">
        <CardBody className="flex flex-wrap items-center justify-between gap-3 py-3">
          <div className="flex items-center gap-3">
            <Icon name="moon" className="h-4 w-4 shrink-0 text-[var(--eh-info)]" />
            <div className="text-caption text-[var(--eh-text)]">
              <span className="font-semibold">Quiet hours &amp; routines:</span>{" "}
              <span className="text-[var(--eh-text-muted)]">
                {routines.length} active routine{routines.length === 1 ? "" : "s"} ·{" "}
                {quietHours.enabled
                  ? `Non-urgent wakes hold during quiet hours (${quietHours.start}–${quietHours.end})`
                  : "Quiet hours disabled"}
              </span>
            </div>
          </div>
          <Button size="sm" variant="ghost" onClick={() => store.getState().navigate({ kind: "settings", pane: "privacy" })}>
            Notification prefs
          </Button>
        </CardBody>
      </Card>

      {/* Filter Bar */}
      <div className="flex flex-wrap items-center gap-2.5">
        {distinctRooms.length > 0 && (
          <div className="w-[180px]">
            <Select
              value={roomFilter}
              onChange={setRoomFilter}
              options={[
                { value: "all", label: "Channel: All" },
                ...distinctRooms.map((id) => ({ value: String(id), label: roomsById.get(id) ?? `Room ${id}` })),
              ]}
            />
          </div>
        )}
        <div className="w-[165px]">
          <Select
            value={kindFilter}
            onChange={setKindFilter}
            options={[
              { value: "all", label: "Kind: All" },
              { value: "watch", label: "Watch" },
              { value: "checkin", label: "Check-in" },
              { value: "routine", label: "Routine" },
              { value: "prep", label: "Meeting prep" },
              { value: "unit", label: "Timer unit" },
            ]}
          />
        </div>
        <div className="w-[160px]">
          <Select
            value={runsFilter}
            onChange={setRunsFilter}
            options={[
              { value: "all", label: "Runs: Anytime" },
              { value: "today", label: "Today" },
              { value: "week", label: "This week" },
              { value: "month", label: "This month" },
            ]}
          />
        </div>
        {hasFilters && (
          <Button
            size="sm"
            variant="ghost"
            onClick={() => {
              setRoomFilter("all");
              setKindFilter("all");
              setRunsFilter("all");
            }}
          >
            Clear filters
          </Button>
        )}
      </div>

      {filtered.length === 0 ? (
        <EmptyState
          icon={<Icon name="calendar-clock" className="h-5 w-5 text-[var(--eh-text)]" />}
          title={hasFilters ? "Nothing here for this filter" : "Nothing scheduled"}
          description={
            hasFilters
              ? "Clear a filter to see the rest of your scheduled watches and check-ins."
              : "Your assistant’s running watches, check-ins, and routines appear here, soonest first."
          }
        />
      ) : (
        <div className="flex flex-col gap-5">
          {BUCKETS.map((bucket) => {
            const rows = grouped.get(bucket.key) ?? [];
            if (rows.length === 0) return null;
            return (
              <div key={bucket.key} className="flex flex-col gap-2">
                <div className="flex items-center gap-2 text-caption font-semibold uppercase tracking-[0.04em]">
                  <span className={bucket.key === "next_hour" ? "text-[var(--eh-info)]" : "text-[var(--eh-text-faint)]"}>
                    {bucket.label}
                  </span>
                  <span className="tabular-nums text-[var(--eh-text-faint)]">{rows.length}</span>
                </div>
                <div className="flex flex-col gap-2">
                  {rows.map((item) => {
                    const timeCell = formatTimeCell(item.nextAt);
                    const roomLabel = roomsById.get(item.room) ?? `Room ${item.room}`;
                    const kindLabel = KIND_LABELS[item.kind] ?? item.kind;
                    return (
                      <Card key={item.id} data-testid={`scheduled-row-${item.id}`}>
                        <CardBody className="flex items-start justify-between gap-3 py-3">
                          <div className="flex min-w-0 flex-1 items-start gap-3.5">
                            <div className="w-[88px] shrink-0 pt-0.5 tabular-nums">
                              <div className="text-caption font-semibold text-[var(--eh-text)]">{timeCell.primary}</div>
                              {timeCell.relative && (
                                <div
                                  className={cn(
                                    "text-micro",
                                    timeCell.soon ? "font-medium text-[var(--eh-info)]" : "text-[var(--eh-text-faint)]",
                                  )}
                                >
                                  {timeCell.relative}
                                </div>
                              )}
                            </div>

                            <div className="min-w-0 flex-1">
                              <div className="flex items-center gap-2">
                                <KindIcon kind={item.kind} />
                                <span className="truncate text-list font-semibold text-[var(--eh-text)]">{item.title}</span>
                              </div>
                              <div className="mt-0.5 text-caption text-[var(--eh-text-muted)]">
                                {kindLabel} · {item.repeat ?? "once"} · {roomLabel}
                              </div>
                              {item.note && item.kind !== "unit" && (
                                <div className="mt-1 line-clamp-2 text-caption text-[var(--eh-text)]">{item.note}</div>
                              )}
                              {item.tasks.length > 0 && (
                                <div className="mt-1.5 flex flex-wrap gap-1.5">
                                  {item.tasks.map((t) => (
                                    <button
                                      key={t.id}
                                      type="button"
                                      onClick={() => openThreadInPane(store, { kind: "task", taskId: t.id })}
                                      className="rounded-full border border-[var(--eh-border)] bg-[var(--eh-surface-raised)] px-2 py-0.5 text-micro text-[var(--eh-text-muted)] hover:text-[var(--eh-text)]"
                                    >
                                      {taskKey(t.id)} · {t.title}
                                    </button>
                                  ))}
                                </div>
                              )}
                            </div>
                          </div>

                          <div className="flex shrink-0 items-center gap-1.5">
                            {item.watch && (
                              <Button
                                size="sm"
                                variant="danger"
                                loading={busyId === item.id}
                                iconLeft={<Icon name="square" className="h-3 w-3" />}
                                onClick={() => {
                                  stopWatch(item).catch(() => undefined);
                                }}
                              >
                                Stop watch
                              </Button>
                            )}
                            {item.checkin && (
                              <Button
                                size="sm"
                                variant="secondary"
                                loading={busyId === item.id}
                                iconLeft={<Icon name="x" className="h-3.5 w-3.5" />}
                                onClick={() => {
                                  cancelCheckin(item).catch(() => undefined);
                                }}
                              >
                                Cancel
                              </Button>
                            )}
                          </div>
                        </CardBody>
                      </Card>
                    );
                  })}
                </div>
              </div>
            );
          })}
        </div>
      )}
    </div>
  );

  if (embedded) {
    return (
      <div data-testid="scheduled-page" className="flex flex-col">
        {content}
      </div>
    );
  }

  return (
    <div data-testid="scheduled-page" className="flex flex-1 flex-col overflow-y-auto bg-[var(--eh-bg)] px-6 py-5">
      {content}
    </div>
  );
}
