import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { CalendarEvent, CalendarItem, CalendarPage as CalendarPageData, ScheduledItem } from "@/api/types.ts";
import {
  Badge,
  Button,
  Card,
  CardBody,
  Dialog,
  Input,
  Popover,
  SegmentedControl,
  Select,
  Switch,
  Textarea,
  cn,
  useToast,
  Icon,
} from "@/design-system/index.ts";
import { PREVIEW_CALENDAR, PREVIEW_SCHEDULED } from "@/features/phase4PreviewData.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import {
  HOUR_HEIGHT_PX,
  WEEKDAYS_MON_START,
  addDays,
  addMonthsClamped,
  buildCalendarRange,
  formatIsoDay,
  layoutDayEvents,
  parseIsoDay,
  type CalendarMode,
} from "./calendarLayout.ts";

function eventToneStyle(kind: string): { bar: string; surface: string; text: string } {
  switch (kind) {
    case "meeting":
      return { bar: "bg-[var(--eh-info)]", surface: "bg-[var(--eh-info-soft)]", text: "text-[var(--eh-info-text)]" };
    case "focus":
      return { bar: "bg-[var(--eh-success)]", surface: "bg-[var(--eh-success-soft)]", text: "text-[var(--eh-success-text)]" };
    default:
      return { bar: "bg-[var(--eh-text)]", surface: "bg-[var(--eh-selected-bg)]", text: "text-[var(--eh-text)]" };
  }
}

function itemBadgeTone(item: CalendarItem): "danger" | "warn" | "accent" | "info" {
  if (item.kind === "deadline" && item.hard) return "danger";
  if (item.kind === "deadline") return "warn";
  if (item.kind === "decide") return "accent";
  return "info";
}

function itemIcon(item: CalendarItem) {
  if (item.kind === "decide") return <Icon name="hand" className="h-3 w-3 shrink-0" />;
  if (item.kind === "deadline") return <Icon name="flag" className="h-3 w-3 shrink-0" />;
  return <Icon name="sun" className="h-3 w-3 shrink-0" />;
}

/** Day/Week/Month calendar across all accounts with local timezone placement, conflict indicators, reminders, and Add Event/Reminder modal. */
export function CalendarPage() {
  const store = useWorkspaceStoreApi();
  const { pushToast } = useToast();
  const connectionMode = useWorkspace((s) => s.connectionMode);

  const [mode, setMode] = useState<CalendarMode>("week");
  const [anchor, setAnchor] = useState<Date>(() => new Date());
  const [page, setPage] = useState<CalendarPageData | null>(() => (connectionMode === "preview" ? PREVIEW_CALENDAR : null));
  const [reminders, setReminders] = useState<ScheduledItem[]>(() => (connectionMode === "preview" ? PREVIEW_SCHEDULED.items : []));
  const [selectedEvent, setSelectedEvent] = useState<CalendarEvent | null>(null);
  const [accountFilter, setAccountFilter] = useState<string>("all");
  const [remindersOpen, setRemindersOpen] = useState(true);
  const [addOpen, setAddOpen] = useState(false);
  const [addTab, setAddTab] = useState<"event" | "reminder">("event");
  const [newTitle, setNewTitle] = useState("");
  const [newDay, setNewDay] = useState(() => formatIsoDay(new Date()));
  const [newStartTime, setNewStartTime] = useState("11:00");
  const [newEndTime, setNewEndTime] = useState("12:00");
  const [newAllDay, setNewAllDay] = useState(false);
  const [newCalendar, setNewCalendar] = useState("Work");
  const [newLocation, setNewLocation] = useState("");
  const [newNotes, setNewNotes] = useState("");
  const scrollRef = useRef<HTMLDivElement | null>(null);

  const range = useMemo(() => buildCalendarRange(mode, anchor), [mode, anchor]);
  const todayIso = formatIsoDay(new Date());
  const showsToday = useMemo(() => {
    if (mode === "month") {
      const now = new Date();
      return anchor.getFullYear() === now.getFullYear() && anchor.getMonth() === now.getMonth();
    }
    return range.days.some((d) => formatIsoDay(d) === todayIso);
  }, [mode, anchor, range.days, todayIso]);

  const loadCalendar = useCallback(async () => {
    const client = store.getState().getClient();
    if (!client || connectionMode === "preview") {
      if (connectionMode === "preview") {
        setPage((prev) => prev ?? PREVIEW_CALENDAR);
        setReminders((prev) => (prev.length > 0 ? prev : PREVIEW_SCHEDULED.items));
      }
      return;
    }
    try {
      const [cal, sched] = await Promise.all([client.getCalendar(range.from, range.to), client.listScheduled()]);
      setPage(cal);
      setReminders(sched.items);
    } catch {
      // Keep last cached page
    }
  }, [connectionMode, range.from, range.to, store]);

  useEffect(() => {
    loadCalendar().catch(() => undefined);
    if (connectionMode === "preview") return undefined;
    const id = setInterval(() => {
      loadCalendar().catch(() => undefined);
    }, 60_000);
    return () => clearInterval(id);
  }, [loadCalendar, connectionMode]);

  // Open on the working day: 2 hours before now, never before 7 AM nor past 4 PM (or 8 AM on other weeks).
  useEffect(() => {
    if (mode === "month" || !scrollRef.current) return;
    const targetHour = showsToday ? Math.min(16, Math.max(7, new Date().getHours() - 2)) : 8;
    scrollRef.current.scrollTop = Math.max(0, targetHour * HOUR_HEIGHT_PX - 14);
  }, [mode, showsToday]);

  const stepRange = useCallback(
    (dir: -1 | 1) => {
      setAnchor((prev) => {
        if (mode === "day") return addDays(prev, dir);
        if (mode === "week") return addDays(prev, dir * 7);
        return addMonthsClamped(prev, dir);
      });
    },
    [mode],
  );

  // Calendar context keyboard shortcuts: Cmd/Ctrl+T, Cmd/Ctrl+Left, Cmd/Ctrl+Right
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (!(e.metaKey || e.ctrlKey) || e.shiftKey || e.altKey) return;
      const k = e.key.toLowerCase();
      if (k === "t") {
        e.preventDefault();
        setAnchor(new Date());
      } else if (e.key === "ArrowLeft") {
        e.preventDefault();
        stepRange(-1);
      } else if (e.key === "ArrowRight") {
        e.preventDefault();
        stepRange(1);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [stepRange]);

  const accounts = useMemo(() => [...new Set((page?.events ?? []).map((e) => e.calendar).filter(Boolean))], [page?.events]);

  const visibleEvents = useMemo(() => {
    const raw = page?.events ?? [];
    return accountFilter === "all" ? raw : raw.filter((e) => e.calendar === accountFilter);
  }, [page?.events, accountFilter]);

  const visibleItems = useMemo(() => page?.items ?? [], [page?.items]);
  const timezoneLabel = Intl.DateTimeFormat().resolvedOptions().timeZone;

  const handleAddSubmit = async () => {
    const title = newTitle.trim();
    if (!title) return;
    const client = store.getState().getClient();

    if (addTab === "event") {
      const startIso = newAllDay ? `${newDay}T00:00:00` : `${newDay}T${newStartTime}:00`;
      const endIso = newAllDay ? formatIsoDay(addDays(parseIsoDay(newDay), 1)) + "T00:00:00" : `${newDay}T${newEndTime}:00`;
      if (!client || connectionMode === "preview") {
        const created: CalendarEvent = {
          id: `evt-${Date.now()}`,
          title,
          start: new Date(startIso).toISOString(),
          end: new Date(endIso).toISOString(),
          allDay: newAllDay,
          calendar: newCalendar,
          location: newLocation.trim() || null,
          notes: newNotes.trim() || null,
          people: 1,
          day: newDay,
          kind: "event",
        };
        setPage((prev) => (prev ? { ...prev, events: [...prev.events, created] } : prev));
        pushToast({ title: `Added event "${title}"`, tone: "success" });
      } else {
        await client.postTalk({
          room: 1,
          text: `Add calendar event "${title}" on ${newDay}${newAllDay ? " (all day)" : ` from ${newStartTime} to ${newEndTime}`} on calendar "${newCalendar}"${newLocation.trim() ? ` at "${newLocation.trim()}"` : ""}.`,
          files: [],
        });
        pushToast({ title: "Sent calendar event request to Ember", tone: "success" });
      }
    } else {
      const atIso = new Date(`${newDay}T${newStartTime}:00`).toISOString();
      if (!client || connectionMode === "preview") {
        const createdItem: ScheduledItem = {
          id: `rem-${Date.now()}`,
          kind: "checkin",
          title,
          nextAt: atIso,
          repeat: "once",
          room: 1,
          note: newNotes.trim() || null,
          tasks: [],
          checkin: atIso,
        };
        setReminders((prev) => [createdItem, ...prev]);
        pushToast({ title: `Added reminder "${title}"`, tone: "success" });
      } else {
        await client.postTalk({
          room: 1,
          text: `Schedule a reminder/check-in for "${title}" on ${newDay} at ${newStartTime}${newNotes.trim() ? `: ${newNotes.trim()}` : ""}.`,
          files: [],
        });
        pushToast({ title: "Sent reminder request to Ember", tone: "success" });
      }
    }

    setAddOpen(false);
    setNewTitle("");
    setNewLocation("");
    setNewNotes("");
  };

  const openItemTarget = (item: CalendarItem) => {
    if (item.task) store.getState().navigate({ kind: "task", taskId: item.task });
    else if (item.project) store.getState().navigate({ kind: "project", projectId: item.project });
  };

  return (
    <div data-testid="calendar-page" className="flex min-h-0 flex-1 flex-col overflow-hidden bg-[var(--eh-bg)]">
      {/* Toolbar */}
      <div className="flex flex-wrap items-center justify-between gap-3 border-b border-[var(--eh-border-subtle)] px-5 py-3">
        <div className="flex flex-wrap items-center gap-2.5">
          <div className="flex items-center gap-1">
            <Button size="sm" variant="secondary" disabled={showsToday} onClick={() => setAnchor(new Date())}>
              Today
            </Button>
            <Button
              size="sm"
              variant="ghost"
              aria-label="Previous range"
              iconLeft={<Icon name="chevron-left" className="h-4 w-4" />}
              onClick={() => stepRange(-1)}
            />
            <Button
              size="sm"
              variant="ghost"
              aria-label="Next range"
              iconLeft={<Icon name="chevron-right" className="h-4 w-4" />}
              onClick={() => stepRange(1)}
            />
          </div>
          <h1 className="text-chat font-bold tracking-[-0.02em] text-[var(--eh-text)]">{range.title}</h1>
          <Badge tone="neutral" variant="outline">
            {timezoneLabel}
          </Badge>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          {accounts.length > 1 && (
            <div className="w-[155px]">
              <Select
                value={accountFilter}
                onChange={setAccountFilter}
                options={[{ value: "all", label: "All accounts" }, ...accounts.map((a) => ({ value: a, label: a }))]}
              />
            </div>
          )}

          <SegmentedControl
            aria-label="Calendar view mode"
            size="sm"
            value={mode}
            onChange={setMode}
            options={[
              { value: "day", label: "Day" },
              { value: "week", label: "Week" },
              { value: "month", label: "Month" },
            ]}
          />

          <Button
            size="sm"
            variant="secondary"
            iconLeft={<Icon name="bell" className="h-3.5 w-3.5" />}
            onClick={() => setRemindersOpen((v) => !v)}
          >
            Reminders ({reminders.length})
          </Button>

          <Popover
            align="end"
            trigger={({ toggle, "aria-expanded": expanded }) => (
              <Button
                size="sm"
                variant="ghost"
                aria-expanded={expanded}
                iconLeft={<Icon name="info" className="h-3.5 w-3.5" />}
                onClick={toggle}
              >
                Legend
              </Button>
            )}
          >
            {() => (
              <div className="flex w-[220px] flex-col gap-2 text-caption">
                <div className="font-semibold text-[var(--eh-text)]">Calendar tones</div>
                <div className="flex items-center gap-2">
                  <span className="h-2.5 w-2.5 rounded-full bg-[var(--eh-info)]" />
                  <span>Meeting</span>
                </div>
                <div className="flex items-center gap-2">
                  <span className="h-2.5 w-2.5 rounded-full bg-[var(--eh-text)]" />
                  <span>Event / Decide by</span>
                </div>
                <div className="flex items-center gap-2">
                  <span className="h-2.5 w-2.5 rounded-full bg-[var(--eh-success)]" />
                  <span>Focus time</span>
                </div>
                <div className="flex items-center gap-2">
                  <span className="h-2.5 w-2.5 rounded-full bg-[var(--eh-warn)]" />
                  <span>Soft deadline</span>
                </div>
                <div className="flex items-center gap-2">
                  <span className="h-2.5 w-2.5 rounded-full bg-[var(--eh-danger)]" />
                  <span>Hard deadline</span>
                </div>
              </div>
            )}
          </Popover>

          <Button
            size="sm"
            variant="primary"
            iconLeft={<Icon name="plus" className="h-3.5 w-3.5" />}
            onClick={() => {
              setAddTab("event");
              setNewDay(formatIsoDay(anchor));
              setAddOpen(true);
            }}
          >
            Add
          </Button>
        </div>
      </div>

      {page?.note && (
        <div className="flex items-center gap-2 border-b border-[var(--eh-border-subtle)] bg-[var(--eh-warn-soft)] px-5 py-1.5 text-caption text-[var(--eh-warn-text)]">
          <Icon name="refresh" className="h-3.5 w-3.5" />
          <span>{page.note}</span>
        </div>
      )}

      {/* Main Content + Optional Reminders Rail */}
      <div className="flex min-h-0 flex-1 overflow-hidden">
        <div className="flex min-w-0 flex-1 flex-col overflow-hidden">
          {mode === "month" ? (
            <div className="grid flex-1 grid-cols-7 overflow-y-auto border-l border-[var(--eh-border-subtle)]">
              {WEEKDAYS_MON_START.map((wd) => (
                <div
                  key={wd}
                  className="border-r border-b border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] px-2.5 py-1.5 text-micro font-semibold uppercase tracking-[0.04em] text-[var(--eh-text-faint)]"
                >
                  {wd}
                </div>
              ))}
              {range.days.map((day) => {
                const iso = formatIsoDay(day);
                const inMonth = day.getMonth() === anchor.getMonth();
                const isToday = iso === todayIso;
                const dayEvents = visibleEvents.filter((e) => e.day === iso);
                const dayItems = visibleItems.filter((it) => it.day === iso);
                const placed = layoutDayEvents(dayEvents, day);
                const dayHasConflict = placed.some((p) => p.hasConflict);

                return (
                  <div
                    key={iso}
                    onClick={() => {
                      setAnchor(day);
                      setMode("day");
                    }}
                    className={cn(
                      "flex min-h-[96px] cursor-pointer flex-col gap-1 border-r border-b border-[var(--eh-border-subtle)] p-1.5 transition-colors hover:bg-[var(--eh-hover)]",
                      !inMonth && "bg-[var(--eh-bg)] opacity-60",
                    )}
                  >
                    <div className="flex items-center justify-between">
                      <span
                        className={cn(
                          "inline-flex h-5 w-5 items-center justify-center rounded-full text-caption font-semibold tabular-nums",
                          isToday ? "bg-[var(--eh-text)] text-[var(--eh-bg)]" : "text-[var(--eh-text)]",
                        )}
                      >
                        {day.getDate()}
                      </span>
                      {dayHasConflict && (
                        <Badge tone="warn" variant="soft">
                          Conflict
                        </Badge>
                      )}
                    </div>
                    {dayItems.slice(0, 2).map((it, idx) => (
                      <button
                        key={`mi-${idx}`}
                        type="button"
                        onClick={(e) => {
                          e.stopPropagation();
                          openItemTarget(it);
                        }}
                        className="truncate rounded px-1.5 py-0.5 text-left text-micro font-medium bg-[var(--eh-selected-bg)] text-[var(--eh-text)]"
                      >
                        {it.title}
                      </button>
                    ))}
                    {dayEvents.slice(0, 3).map((ev) => (
                      <button
                        key={ev.id}
                        type="button"
                        onClick={(e) => {
                          e.stopPropagation();
                          setSelectedEvent(ev);
                        }}
                        className="truncate rounded px-1.5 py-0.5 text-left text-micro text-[var(--eh-text)] hover:bg-[var(--eh-surface-raised)]"
                      >
                        {ev.title}
                      </button>
                    ))}
                  </div>
                );
              })}
            </div>
          ) : (
            <div className="flex min-h-0 flex-1 flex-col overflow-hidden">
              {/* Column Day Headers + All-Day / Work-Item Chips */}
              <div className="flex shrink-0 border-b border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)]">
                <div className="w-[56px] shrink-0 border-r border-[var(--eh-border-subtle)]" />
                <div className="grid flex-1" style={{ gridTemplateColumns: `repeat(${range.days.length}, minmax(0, 1fr))` }}>
                  {range.days.map((day) => {
                    const iso = formatIsoDay(day);
                    const isToday = iso === todayIso;
                    const dayAllDay = visibleEvents.filter((e) => e.allDay && e.day === iso);
                    const dayItems = visibleItems.filter((it) => it.day === iso);
                    const conflicts = layoutDayEvents(visibleEvents, day).filter((p) => p.hasConflict).length;

                    return (
                      <div
                        key={iso}
                        className="flex min-w-0 flex-col gap-1 overflow-hidden border-r border-[var(--eh-border-subtle)] px-1.5 py-2"
                      >
                        <div className="flex flex-wrap items-center justify-between gap-1">
                          <span className="flex min-w-0 flex-col" aria-current={isToday ? "date" : undefined}>
                            <span className="truncate text-caption text-[var(--eh-text-muted)]">
                              {day.toLocaleDateString(undefined, { weekday: "short" })}
                              {isToday && <span className="sr-only"> (today)</span>}
                            </span>
                            <span
                              className={cn(
                                "grid h-7 min-w-7 place-items-center self-start rounded-full px-1 text-body font-semibold tabular-nums",
                                isToday ? "bg-[var(--eh-text)] text-[var(--eh-bg)]" : "text-[var(--eh-text)]",
                              )}
                            >
                              {day.getDate()}
                            </span>
                          </span>
                          <div className="flex flex-wrap items-center gap-1">
                            {conflicts > 0 && (
                              <Badge tone="warn" variant="soft" data-testid={`conflict-badge-${iso}`}>
                                <Icon name="alert-triangle" className="h-3 w-3 shrink-0" />
                                <span>Overlap</span>
                              </Badge>
                            )}
                          </div>
                        </div>

                        {dayItems.slice(0, mode === "day" ? 6 : 3).map((it, idx) => (
                          <button
                            key={`ci-${idx}`}
                            type="button"
                            onClick={() => openItemTarget(it)}
                            className="flex items-center gap-1 truncate rounded-[var(--eh-radius-sm)] border border-[var(--eh-border-subtle)] bg-[var(--eh-bg)] px-1.5 py-0.5 text-left text-micro font-medium text-[var(--eh-text)] hover:bg-[var(--eh-hover)]"
                          >
                            <Badge tone={itemBadgeTone(it)} variant="soft">
                              {itemIcon(it)}
                            </Badge>
                            <span className="truncate">{it.title}</span>
                          </button>
                        ))}
                        {dayAllDay.map((ev) => (
                          <button
                            key={ev.id}
                            type="button"
                            onClick={() => setSelectedEvent(ev)}
                            className="truncate rounded-[var(--eh-radius-sm)] bg-[var(--eh-selected-bg)] px-1.5 py-0.5 text-left text-micro font-medium text-[var(--eh-text)]"
                          >
                            {ev.title}
                          </button>
                        ))}
                      </div>
                    );
                  })}
                </div>
              </div>

              {/* Hourly Time Grid */}
              <div ref={scrollRef} className="flex flex-1 overflow-y-auto">
                <div className="relative flex w-full" style={{ height: `${24 * HOUR_HEIGHT_PX}px` }}>
                  {/* Hour Gutter */}
                  <div className="relative w-[56px] shrink-0 border-r border-[var(--eh-border-subtle)]">
                    {Array.from({ length: 24 }, (_, hour) => (
                      <div
                        key={hour}
                        style={{ top: `${hour * HOUR_HEIGHT_PX}px`, height: `${HOUR_HEIGHT_PX}px` }}
                        className="absolute inset-x-0 pr-2 text-right text-micro tabular-nums text-[var(--eh-text-faint)]"
                      >
                        {hour === 0 ? "" : new Date(2026, 0, 1, hour).toLocaleTimeString(undefined, { hour: "numeric" })}
                      </div>
                    ))}
                  </div>

                  {/* Day Columns */}
                  <div className="relative grid flex-1" style={{ gridTemplateColumns: `repeat(${range.days.length}, minmax(0, 1fr))` }}>
                    {range.days.map((day) => {
                      const iso = formatIsoDay(day);
                      const placed = layoutDayEvents(visibleEvents, day);
                      const now = new Date();
                      const showNowLine = iso === todayIso;
                      const nowTopPx = (now.getHours() + now.getMinutes() / 60) * HOUR_HEIGHT_PX;

                      return (
                        <div key={iso} className="relative border-r border-[var(--eh-border-subtle)]">
                          {Array.from({ length: 24 }, (_, h) => (
                            <div
                              key={h}
                              style={{ top: `${h * HOUR_HEIGHT_PX}px`, height: `${HOUR_HEIGHT_PX}px` }}
                              className="border-b border-[var(--eh-border-subtle)]/50"
                            />
                          ))}

                          {showNowLine && (
                            <div
                              aria-hidden="true"
                              style={{ top: `${nowTopPx}px` }}
                              className="pointer-events-none absolute inset-x-0 z-10 border-t-2 border-[var(--eh-sun)]"
                            />
                          )}

                          {placed.map((p) => {
                            const tone = eventToneStyle(p.event.kind);
                            const startTime = new Date(p.event.start).toLocaleTimeString(undefined, {
                              hour: "numeric",
                              minute: "2-digit",
                            });
                            return (
                              <button
                                key={`${p.event.id}-${iso}`}
                                type="button"
                                data-testid={`cal-event-${p.event.id}`}
                                onClick={() => setSelectedEvent(p.event)}
                                style={{
                                  top: `${p.topPx}px`,
                                  height: `${p.heightPx}px`,
                                  left: `${p.leftPct}%`,
                                  width: `calc(${p.widthPct}% - 4px)`,
                                }}
                                className={cn(
                                  "absolute z-10 ml-0.5 flex overflow-hidden rounded-[var(--eh-radius-sm)] border border-[var(--eh-border)] text-left shadow-[var(--eh-shadow-sm)] transition-opacity hover:opacity-95",
                                  tone.surface,
                                )}
                              >
                                <span className={cn("w-[3px] shrink-0", tone.bar)} />
                                <div className="min-w-0 flex-1 px-1.5 py-1">
                                  <div className="flex items-center gap-1">
                                    <span className="truncate text-caption font-semibold text-[var(--eh-text)]">{p.event.title}</span>
                                    {p.hasConflict && <Icon name="alert-triangle" className="h-3 w-3 shrink-0 text-[var(--eh-warn)]" />}
                                  </div>
                                  {p.heightPx >= 34 && (
                                    <div className={cn("truncate text-micro tabular-nums", tone.text)}>
                                      {startTime} · {p.event.calendar}
                                    </div>
                                  )}
                                </div>
                              </button>
                            );
                          })}
                        </div>
                      );
                    })}
                  </div>
                </div>
              </div>
            </div>
          )}
        </div>

        {/* Reminders & Upcoming Deadlines Rail */}
        {remindersOpen && (
          <div className="flex w-[270px] shrink-0 flex-col gap-3 overflow-y-auto border-l border-[var(--eh-border)] bg-[var(--eh-bg)] p-3.5">
            <div className="flex items-center justify-between">
              <div className="text-list font-semibold text-[var(--eh-text)]">Reminders &amp; Check-ins</div>
              <Button
                size="sm"
                variant="ghost"
                iconLeft={<Icon name="plus" className="h-3.5 w-3.5" />}
                onClick={() => {
                  setAddTab("reminder");
                  setNewDay(formatIsoDay(anchor));
                  setAddOpen(true);
                }}
              >
                Add
              </Button>
            </div>
            {reminders.length === 0 ? (
              <p className="text-caption text-[var(--eh-text-muted)]">No reminders scheduled.</p>
            ) : (
              reminders.map((rem) => (
                <Card key={rem.id}>
                  <CardBody className="flex flex-col gap-1 p-2.5">
                    <div className="text-caption font-semibold text-[var(--eh-text)]">{rem.title}</div>
                    <div className="text-micro text-[var(--eh-text-muted)]">
                      {rem.nextAt
                        ? new Date(rem.nextAt).toLocaleString(undefined, { weekday: "short", hour: "numeric", minute: "2-digit" })
                        : (rem.repeat ?? "Scheduled")}
                    </div>
                    {rem.note && <div className="line-clamp-2 text-caption text-[var(--eh-text-faint)]">{rem.note}</div>}
                  </CardBody>
                </Card>
              ))
            )}
          </div>
        )}
      </div>

      {/* Event Detail Modal */}
      <Dialog
        open={Boolean(selectedEvent)}
        onOpenChange={(open) => {
          if (!open) setSelectedEvent(null);
        }}
        size="sm"
        title="Event"
        footer={
          <Button size="sm" variant="primary" onClick={() => setSelectedEvent(null)}>
            Done
          </Button>
        }
      >
        {selectedEvent && (
          <div className="flex flex-col gap-3 text-list">
            <div>
              <div className="text-chat font-semibold text-[var(--eh-text)]">{selectedEvent.title}</div>
              <div className="text-caption text-[var(--eh-text-muted)]">
                {selectedEvent.allDay
                  ? "All day"
                  : `${new Date(selectedEvent.start).toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" })} – ${new Date(selectedEvent.end).toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" })}`}
              </div>
            </div>
            <div className="flex justify-between border-t border-[var(--eh-border-subtle)] pt-2">
              <span className="text-[var(--eh-text-muted)]">Calendar</span>
              <span className="font-medium text-[var(--eh-text)]">{selectedEvent.calendar}</span>
            </div>
            <div className="flex justify-between">
              <span className="text-[var(--eh-text-muted)]">Kind</span>
              <span className="font-medium capitalize text-[var(--eh-text)]">{selectedEvent.kind}</span>
            </div>
            {selectedEvent.people > 0 && (
              <div className="flex justify-between">
                <span className="text-[var(--eh-text-muted)]">People</span>
                <span className="tabular-nums text-[var(--eh-text)]">{selectedEvent.people}</span>
              </div>
            )}
            {selectedEvent.location && (
              <div>
                <div className="text-caption text-[var(--eh-text-muted)]">Where</div>
                <div className="text-[var(--eh-text)]">{selectedEvent.location}</div>
              </div>
            )}
            {selectedEvent.notes && (
              <div>
                <div className="text-caption text-[var(--eh-text-muted)]">Notes</div>
                <p className="whitespace-pre-wrap text-[var(--eh-text)]">{selectedEvent.notes}</p>
              </div>
            )}
          </div>
        )}
      </Dialog>

      {/* Add Event / Reminder Dialog */}
      <Dialog
        open={addOpen}
        onOpenChange={setAddOpen}
        title={addTab === "event" ? "Add Calendar Event" : "Add Reminder"}
        footer={
          <>
            <Button size="sm" variant="ghost" onClick={() => setAddOpen(false)}>
              Cancel
            </Button>
            <Button
              size="sm"
              variant="primary"
              disabled={!newTitle.trim()}
              onClick={() => {
                handleAddSubmit().catch(() => undefined);
              }}
            >
              {addTab === "event" ? "Add Event" : "Add Reminder"}
            </Button>
          </>
        }
      >
        <div className="flex flex-col gap-3">
          <SegmentedControl
            aria-label="Add item type"
            size="sm"
            value={addTab}
            onChange={setAddTab}
            options={[
              { value: "event", label: "Event", icon: <Icon name="calendar" className="h-3.5 w-3.5" /> },
              { value: "reminder", label: "Reminder", icon: <Icon name="bell" className="h-3.5 w-3.5" /> },
            ]}
          />
          <Input
            label="Title"
            value={newTitle}
            onChange={(e) => setNewTitle(e.target.value)}
            placeholder={addTab === "event" ? "e.g. Design Review" : "e.g. Follow up on PR 4"}
          />
          <div className="grid grid-cols-2 gap-3">
            <Input type="date" label="Date" value={newDay} onChange={(e) => setNewDay(e.target.value)} />
            {addTab === "event" && (
              <Input label="Account / Calendar" value={newCalendar} onChange={(e) => setNewCalendar(e.target.value)} />
            )}
          </div>
          {addTab === "event" && <Switch label="All-day event" checked={newAllDay} onCheckedChange={setNewAllDay} />}
          {(!newAllDay || addTab === "reminder") && (
            <div className="grid grid-cols-2 gap-3">
              <Input
                type="time"
                label={addTab === "event" ? "Starts" : "Remind at"}
                value={newStartTime}
                onChange={(e) => setNewStartTime(e.target.value)}
              />
              {addTab === "event" && <Input type="time" label="Ends" value={newEndTime} onChange={(e) => setNewEndTime(e.target.value)} />}
            </div>
          )}
          {addTab === "event" && (
            <Input
              label="Location (optional)"
              value={newLocation}
              onChange={(e) => setNewLocation(e.target.value)}
              placeholder="Room or meeting URL"
            />
          )}
          <Textarea label="Notes (optional)" rows={2} value={newNotes} onChange={(e) => setNewNotes(e.target.value)} />
        </div>
      </Dialog>
    </div>
  );
}
