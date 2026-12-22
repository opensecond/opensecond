import { useCallback, useEffect, useMemo, useRef, useState, type CSSProperties } from "react";
import type { CalendarEvent, CalendarItem, CalendarPage as CalendarPageData, ScheduledItem } from "@/api/types.ts";
import {
  Badge,
  Button,
  Dialog,
  IconButton,
  Input,
  Popover,
  SegmentedControl,
  Switch,
  Textarea,
  cn,
  useToast,
  Icon,
} from "@/design-system/index.ts";
import { WarmButton, WarmLabel, WarmPage, WarmSwitch, WarmTabs, WarmTag } from "@/design-system/warm/Warm.tsx";
import { PREVIEW_CALENDAR, PREVIEW_SCHEDULED } from "@/features/phase4PreviewData.ts";
import { openThreadInPane } from "@/features/chat/sidebar/openThread.ts";
import { WarmPageHeader } from "@/features/shell/WarmPageHeader.tsx";
import { useWarmDemo } from "@/state/warmDemo.ts";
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
import {
  DEMO_CALENDAR_ACCOUNTS,
  DEMO_CALENDAR_ANCHOR,
  DEMO_CALENDAR_PAGE,
  DEMO_QUICK_ADD,
  DEMO_RULES,
  calendarColor,
  eventHue,
  liveCalendarAccounts,
  type CalendarAccount,
  type CalendarRules,
  type CalendarSource,
} from "./calendarSources.ts";
import { parseQuickAdd, quickAddWhen } from "./quickAdd.ts";
import "./calendar.css";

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

/** "Dec 21 – 25, 2026", or "Dec 28 – Jan 1, 2027" across a month. */
function rangeLabel(days: readonly Date[], mode: CalendarMode, anchor: Date): string {
  if (mode === "month") return anchor.toLocaleDateString("en-US", { month: "long", year: "numeric" });
  const first = days[0]!;
  const last = days[days.length - 1]!;
  if (mode === "day") return first.toLocaleDateString("en-US", { weekday: "short", month: "short", day: "numeric", year: "numeric" });
  const left = first.toLocaleDateString("en-US", { month: "short", day: "numeric" });
  const right =
    first.getMonth() === last.getMonth() ? String(last.getDate()) : last.toLocaleDateString("en-US", { month: "short", day: "numeric" });
  return `${left} – ${right}, ${last.getFullYear()}`;
}

const hourLabel = (hour: number) => new Date(2026, 0, 1, hour).toLocaleTimeString("en-US", { hour: "numeric" });

const DEFAULT_RULES: CalendarRules = {
  show: true,
  busy: true,
  defaultTarget: false,
  suggest: false,
  workingHours: false,
  fridayFree: false,
};

/**
 * Calendar (W5.1): the Calendars column by account (each calendar's rules a click away), the quick-add line that reads
 * what you type, and the soft week grid. Day, Week and Month across every account, with conflicts, reminders and the
 * Add Event / Reminder window.
 */
export function CalendarPage() {
  const store = useWorkspaceStoreApi();
  const { pushToast } = useToast();
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const demo = useWarmDemo();

  const [mode, setMode] = useState<CalendarMode>("week");
  const [anchor, setAnchor] = useState<Date>(() => (demo ? DEMO_CALENDAR_ANCHOR : new Date()));
  const [page, setPage] = useState<CalendarPageData | null>(() =>
    demo ? DEMO_CALENDAR_PAGE : connectionMode === "preview" ? PREVIEW_CALENDAR : null,
  );
  const [reminders, setReminders] = useState<ScheduledItem[]>(() => (connectionMode === "preview" ? PREVIEW_SCHEDULED.items : []));
  const [selectedEvent, setSelectedEvent] = useState<CalendarEvent | null>(null);
  const [hidden, setHidden] = useState<ReadonlySet<string>>(
    () => new Set(demo ? DEMO_CALENDAR_ACCOUNTS.flatMap((a) => a.calendars.filter((c) => c.hiddenByDefault).map((c) => c.name)) : []),
  );
  const [rules, setRules] = useState<Record<string, CalendarRules>>(() => {
    const initial: Record<string, CalendarRules> = {};
    if (demo) initial.Northstar = DEMO_RULES;
    return initial;
  });
  const [rulesFor, setRulesFor] = useState<{ name: string; top: number } | null>(() => (demo ? { name: "Northstar", top: 118 } : null));
  const [quickText, setQuickText] = useState(() => (demo ? DEMO_QUICK_ADD : ""));
  const [remindersOpen, setRemindersOpen] = useState(false);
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
  const bodyRef = useRef<HTMLDivElement | null>(null);
  const rulesRef = useRef<HTMLDivElement | null>(null);

  const range = useMemo(() => buildCalendarRange(mode, anchor), [mode, anchor]);
  const todayIso = formatIsoDay(demo ? DEMO_CALENDAR_ANCHOR : new Date());
  const showsToday = useMemo(() => {
    if (mode === "month") {
      const now = new Date();
      return anchor.getFullYear() === now.getFullYear() && anchor.getMonth() === now.getMonth();
    }
    return range.days.some((d) => formatIsoDay(d) === todayIso);
  }, [mode, anchor, range.days, todayIso]);

  const loadCalendar = useCallback(async () => {
    if (demo) return;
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
  }, [connectionMode, demo, range.from, range.to, store]);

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
    const targetHour = showsToday && !demo ? Math.min(16, Math.max(7, new Date().getHours() - 2)) : 8;
    scrollRef.current.scrollTop = Math.max(0, targetHour * HOUR_HEIGHT_PX - (demo ? 10 : 14));
  }, [mode, showsToday, demo]);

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
      if (e.key === "Escape") {
        setRulesFor(null);
        return;
      }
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

  // A click anywhere else puts the rules card away.
  useEffect(() => {
    if (!rulesFor) return undefined;
    const onDown = (e: PointerEvent) => {
      const t = e.target as Node | null;
      if (t && rulesRef.current?.contains(t)) return;
      if (t instanceof Element && t.closest("[data-cal-row]")) return;
      setRulesFor(null);
    };
    window.addEventListener("pointerdown", onDown);
    return () => window.removeEventListener("pointerdown", onDown);
  }, [rulesFor]);

  const accounts: readonly CalendarAccount[] = useMemo(
    () => (demo ? DEMO_CALENDAR_ACCOUNTS : liveCalendarAccounts(page?.events ?? [])),
    [demo, page?.events],
  );
  const calendarCount = accounts.reduce((n, a) => n + a.calendars.length, 0);

  const visibleEvents = useMemo(() => (page?.events ?? []).filter((e) => !hidden.has(e.calendar)), [page?.events, hidden]);
  const visibleItems = useMemo(() => page?.items ?? [], [page?.items]);

  // A week shows its weekend only when something is on it.
  const shownDays = useMemo(() => {
    if (mode !== "week") return range.days;
    return range.days.filter((d) => {
      const wd = d.getDay();
      if (wd !== 0 && wd !== 6) return true;
      const iso = formatIsoDay(d);
      return visibleEvents.some((e) => e.day === iso) || visibleItems.some((it) => it.day === iso);
    });
  }, [mode, range.days, visibleEvents, visibleItems]);

  const toggleShown = (name: string) =>
    setHidden((prev) => {
      const next = new Set(prev);
      if (next.has(name)) next.delete(name);
      else next.add(name);
      return next;
    });

  const rulesOf = (name: string): CalendarRules => ({ ...(rules[name] ?? DEFAULT_RULES), show: !hidden.has(name) });
  const setRule = (name: string, key: keyof CalendarRules, value: boolean) => {
    if (key === "show") {
      toggleShown(name);
      return;
    }
    setRules((prev) => ({ ...prev, [name]: { ...(prev[name] ?? DEFAULT_RULES), [key]: value } }));
  };

  const defaultCalendar = accounts.flatMap((a) => a.calendars).find((c) => c.meta === "default")?.name ?? accounts[0]?.calendars[0]?.name;
  const quick = useMemo(() => parseQuickAdd(quickText, range.days[0] ?? new Date()), [quickText, range.days]);
  const quickWhen = quickAddWhen(quick);
  const quickCalendar = demo ? "Personal" : (defaultCalendar ?? "Personal");
  const quickPlace = demo && quick.place ? "Seattle" : quick.place;

  const createEvent = async (draft: {
    title: string;
    day: string;
    start: string;
    end: string;
    allDay: boolean;
    calendar: string;
    location: string;
    notes: string;
  }) => {
    const client = store.getState().getClient();
    const startIso = draft.allDay ? `${draft.day}T00:00:00` : `${draft.day}T${draft.start}:00`;
    const endIso = draft.allDay ? formatIsoDay(addDays(parseIsoDay(draft.day), 1)) + "T00:00:00" : `${draft.day}T${draft.end}:00`;
    if (!client || connectionMode === "preview") {
      const created: CalendarEvent = {
        id: `evt-${Date.now()}`,
        title: draft.title,
        start: new Date(startIso).toISOString(),
        end: new Date(endIso).toISOString(),
        allDay: draft.allDay,
        calendar: draft.calendar,
        location: draft.location || null,
        notes: draft.notes || null,
        people: 1,
        day: draft.day,
        kind: "event",
      };
      setPage((prev) => (prev ? { ...prev, events: [...prev.events, created] } : prev));
      pushToast({ title: `Added event "${draft.title}"`, tone: "success" });
    } else {
      await client.postTalk({
        room: 1,
        text: `Add calendar event "${draft.title}" on ${draft.day}${draft.allDay ? " (all day)" : ` from ${draft.start} to ${draft.end}`} on calendar "${draft.calendar}"${draft.location ? ` at "${draft.location}"` : ""}.`,
        files: [],
      });
      pushToast({ title: "Asked OpenSecond to add the event", tone: "success" });
    }
  };

  const handleAddSubmit = async () => {
    const title = newTitle.trim();
    if (!title) return;
    const client = store.getState().getClient();

    if (addTab === "event") {
      await createEvent({
        title,
        day: newDay,
        start: newStartTime,
        end: newEndTime,
        allDay: newAllDay,
        calendar: newCalendar,
        location: newLocation.trim(),
        notes: newNotes.trim(),
      });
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
        pushToast({ title: "Asked OpenSecond to set the reminder", tone: "success" });
      }
    }

    setAddOpen(false);
    setNewTitle("");
    setNewLocation("");
    setNewNotes("");
  };

  const openAddDialog = (tab: "event" | "reminder", title = "") => {
    setAddTab(tab);
    setNewTitle(title);
    setNewDay(formatIsoDay(anchor));
    setAddOpen(true);
  };

  // Quick add: a line with a day and a time goes straight on the calendar; anything vaguer opens the full window.
  const submitQuickAdd = () => {
    const text = quickText.trim();
    if (!text) {
      openAddDialog("event");
      return;
    }
    if (quick.title && quick.day && quick.start && quick.end) {
      createEvent({
        title: quick.title,
        day: quick.day,
        start: quick.start,
        end: quick.end,
        allDay: false,
        calendar: quickCalendar,
        location: quick.place ?? "",
        notes: "",
      })
        .then(() => setQuickText(""))
        .catch(() => undefined);
      return;
    }
    openAddDialog("event", quick.title || text);
  };

  const openItemTarget = (item: CalendarItem) => {
    if (item.task) openThreadInPane(store, { kind: "task", taskId: item.task });
    else if (item.project) store.getState().navigate({ kind: "project", projectId: item.project });
  };

  const openRules = (name: string, row: HTMLElement) => {
    if (rulesFor?.name === name) {
      setRulesFor(null);
      return;
    }
    const body = bodyRef.current?.getBoundingClientRect();
    const box = row.getBoundingClientRect();
    setRulesFor({ name, top: Math.max(8, box.top - (body?.top ?? 0) - 30) });
  };

  const sourceByName = (name: string): CalendarSource | undefined => accounts.flatMap((a) => a.calendars).find((c) => c.name === name);
  const accountOf = (name: string) => accounts.find((a) => a.calendars.some((c) => c.name === name));
  const eventStyle = (calendar: string): CSSProperties => ({ ["--cal-c" as string]: calendarColor(eventHue(accounts, calendar)) });

  const ruleSource = rulesFor ? sourceByName(rulesFor.name) : undefined;
  const ruleAccount = rulesFor ? accountOf(rulesFor.name) : undefined;
  const ruleValues = rulesFor ? rulesOf(rulesFor.name) : null;
  const ruleRows: { key: keyof CalendarRules; label: string; demoOnly: boolean }[] = rulesFor
    ? [
        { key: "show", label: "Show in the calendar", demoOnly: false },
        { key: "busy", label: "Counts as busy for other calendars", demoOnly: true },
        { key: "defaultTarget", label: `New ${rulesFor.name} events go here`, demoOnly: true },
      ]
    : [];
  const helpRows: { key: keyof CalendarRules; label: string }[] = [
    { key: "suggest", label: "Everyday may suggest times" },
    { key: "workingHours", label: "Nothing before 9 AM or after 6 PM" },
    { key: "fridayFree", label: "Keep Friday afternoons free" },
  ];

  return (
    <WarmPage testId="calendar-page" look="w5.1">
      <WarmPageHeader
        icon="calendar"
        title="Calendar"
        tabs={
          <WarmTabs<CalendarMode>
            label="Calendar view mode"
            testId="calendar-mode"
            value={mode}
            onChange={setMode}
            options={[
              { id: "day", label: "Day" },
              { id: "week", label: "Week" },
              { id: "month", label: "Month" },
            ]}
          />
        }
        actions={
          <div className="mr-1.5 flex items-center gap-1">
            <WarmButton size="sm" data-testid="calendar-today" aria-pressed={showsToday} onClick={() => setAnchor(new Date())}>
              Today
            </WarmButton>
            <IconButton
              size="md"
              variant="ghost"
              aria-label="Previous range"
              icon={<Icon name="chevron-left" className="h-4 w-4" />}
              onClick={() => stepRange(-1)}
            />
            <IconButton
              size="md"
              variant="ghost"
              aria-label="Next range"
              icon={<Icon name="chevron-right" className="h-4 w-4" />}
              onClick={() => stepRange(1)}
            />
            <h1 data-testid="calendar-range" className="mx-2 text-list font-semibold tabular-nums">
              {rangeLabel(shownDays, mode, anchor)}
            </h1>
          </div>
        }
      />

      {page?.note && (
        <div className="flex items-center gap-2 border-b border-[var(--eh-border-subtle)] bg-[var(--eh-warn-soft)] px-5 py-1.5 text-caption text-[var(--eh-warn-text)]">
          <Icon name="refresh" className="h-3.5 w-3.5" />
          <span>{page.note}</span>
        </div>
      )}

      <section ref={bodyRef} className="cal-body">
        <nav aria-label="Calendars" data-testid="calendar-sources" className="cal-col">
          <div className="cal-col-h">
            <b>Calendars</b>
            <span className="wk-xs wk-ft">
              {accounts.length > 1 ? `${accounts.length} accounts · ${calendarCount}` : `${calendarCount}`}
            </span>
          </div>
          {accounts.map((account) => (
            <div key={account.id} role="group" aria-label={account.label}>
              <div className="cal-acct">
                <Icon name={account.icon} aria-hidden="true" className="h-3.5 w-3.5 shrink-0" />
                <b>{account.label}</b>
                {account.provider && <span>{account.provider}</span>}
              </div>
              {account.calendars.map((c) => {
                const shown = !hidden.has(c.name);
                return (
                  <div
                    key={c.name}
                    data-cal-row
                    data-testid={`calendar-source-${c.name}`}
                    className={cn("cal-row", rulesFor?.name === c.name && "on", !shown && "off")}
                  >
                    <button
                      type="button"
                      role="checkbox"
                      aria-checked={shown}
                      aria-label={`Show ${c.name}`}
                      className={cn("cal-sq", !shown && "off")}
                      style={{ background: calendarColor(c.hue) }}
                      onClick={() => toggleShown(c.name)}
                    />
                    <button
                      type="button"
                      className="cal-name"
                      aria-expanded={rulesFor?.name === c.name}
                      aria-label={`${c.name} rules`}
                      onClick={(e) => openRules(c.name, e.currentTarget.parentElement ?? e.currentTarget)}
                    >
                      {c.name}
                    </button>
                    <small>{shown ? (c.meta ?? "") : "hidden"}</small>
                  </div>
                );
              })}
            </div>
          ))}
          <button
            type="button"
            className="cal-foot"
            onClick={() => store.getState().navigate({ kind: "connections" })}
            data-testid="calendar-add-account"
          >
            <Icon name="plus" aria-hidden="true" className="mt-0.5 h-3.5 w-3.5 shrink-0" />
            Add an account in Connections
          </button>
          <button type="button" className="cal-foot pt-1" onClick={() => setRemindersOpen((v) => !v)} aria-pressed={remindersOpen}>
            <Icon name="bell" aria-hidden="true" className="mt-0.5 h-3.5 w-3.5 shrink-0" />
            Reminders &amp; check-ins ({reminders.length})
          </button>
          <Popover
            align="start"
            trigger={({ toggle, "aria-expanded": expanded }) => (
              <button type="button" className="cal-foot pt-1" aria-expanded={expanded} onClick={toggle}>
                <Icon name="info" aria-hidden="true" className="mt-0.5 h-3.5 w-3.5 shrink-0" />
                Legend
              </button>
            )}
          >
            {() => (
              <div className="flex w-[220px] flex-col gap-2 text-caption">
                <div className="font-semibold text-[var(--eh-text)]">On the calendar</div>
                <div>Each calendar keeps its colour from this column.</div>
                <div>Dashed: new, or suggested by a teammate and waiting for your yes.</div>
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
        </nav>

        {rulesFor && ruleValues && (
          <div
            ref={rulesRef}
            role="dialog"
            aria-label={`${rulesFor.name} rules`}
            data-testid="calendar-rules"
            className="cal-rules"
            style={{ left: 300, top: rulesFor.top }}
          >
            <div className="flex items-center gap-2.5">
              <span
                aria-hidden="true"
                className="h-3.5 w-3.5 rounded-[4px]"
                style={{ background: calendarColor(ruleSource?.hue ?? "coder") }}
              />
              <b className="text-body-lg">{rulesFor.name}</b>
              {ruleAccount?.provider && demo && (
                <span className="wk-xs wk-ft ml-auto">{ruleAccount.provider === "Personal" ? "iCloud" : ruleAccount.provider}</span>
              )}
            </div>
            {demo && ruleAccount && (
              <div className="wk-xs wk-ft mt-0.5 ml-6">
                {ruleAccount.label} · {rulesFor.name} space
              </div>
            )}
            <WarmLabel as="h4">In this view</WarmLabel>
            {ruleRows
              .filter((r) => demo || !r.demoOnly)
              .map((r) => (
                <div key={r.key} className="cal-rule">
                  <span>{r.label}</span>
                  <WarmSwitch
                    checked={ruleValues[r.key]}
                    label={r.label}
                    testId={`calendar-rule-${r.key}`}
                    onChange={(v) => setRule(rulesFor.name, r.key, v)}
                  />
                </div>
              ))}
            {demo && (
              <>
                <WarmLabel as="h4">How your teammates help</WarmLabel>
                {helpRows.map((r) => (
                  <div key={r.key} className="cal-rule">
                    <span>{r.label}</span>
                    <WarmSwitch checked={ruleValues[r.key]} label={r.label} onChange={(v) => setRule(rulesFor.name, r.key, v)} />
                  </div>
                ))}
              </>
            )}
          </div>
        )}

        <div className="flex min-w-0 flex-1 flex-col overflow-hidden">
          <form
            className="cal-qa"
            onSubmit={(e) => {
              e.preventDefault();
              submitQuickAdd();
            }}
          >
            <label className="wk-inp">
              <Icon name="sparkles" aria-hidden="true" className="h-4 w-4 shrink-0" />
              <input
                data-testid="calendar-quick-add"
                aria-label="Quick add"
                placeholder="Add anything: “Lunch with Sam Thursday 12:30”"
                value={quickText}
                onChange={(e) => setQuickText(e.target.value)}
              />
              {quickText.trim() && quickWhen && <WarmTag>{quickWhen}</WarmTag>}
              {quickText.trim() && quickWhen && (
                <WarmTag>
                  <i aria-hidden="true" style={{ background: calendarColor(eventHue(accounts, quickCalendar)) }} />
                  {quickCalendar}
                </WarmTag>
              )}
              {quickText.trim() && quickPlace && <WarmTag>{quickPlace}</WarmTag>}
            </label>
            <WarmButton type="submit" size="sm" icon={<Icon name="plus" aria-hidden="true" className="h-3.5 w-3.5" />}>
              Add
            </WarmButton>
          </form>

          <div className="flex min-h-0 flex-1 overflow-hidden">
            <div className="flex min-w-0 flex-1 flex-col overflow-hidden">
              {mode === "month" ? (
                <div className="cal-month">
                  {WEEKDAYS_MON_START.map((wd) => (
                    <div
                      key={wd}
                      className="border-r border-b border-[var(--eh-border-subtle)] px-2.5 py-1.5 text-caption text-[var(--eh-text-muted)]"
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
                          !inMonth && "opacity-50",
                        )}
                      >
                        <div className="flex items-center justify-between">
                          <span
                            className={cn(
                              "inline-flex h-6 w-6 items-center justify-center rounded-full text-caption font-semibold tabular-nums",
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
                            className="truncate rounded-[6px] bg-[var(--eh-selected-bg)] px-1.5 py-0.5 text-left text-micro font-medium text-[var(--eh-text)]"
                          >
                            {it.title}
                          </button>
                        ))}
                        {dayEvents.slice(0, 3).map((ev) => (
                          <button
                            key={ev.id}
                            type="button"
                            style={eventStyle(ev.calendar)}
                            onClick={(e) => {
                              e.stopPropagation();
                              setSelectedEvent(ev);
                            }}
                            className="cal-ev relative! w-full truncate py-0.5! text-micro"
                          >
                            {ev.title}
                          </button>
                        ))}
                      </div>
                    );
                  })}
                </div>
              ) : (
                <div className="cal-grid">
                  <div className="cal-days">
                    <div className="cal-gutter" />
                    {shownDays.map((day) => {
                      const iso = formatIsoDay(day);
                      const isToday = iso === todayIso;
                      const dayAllDay = visibleEvents.filter((e) => e.allDay && e.day === iso);
                      const dayItems = visibleItems.filter((it) => it.day === iso);
                      const conflicts = layoutDayEvents(visibleEvents, day).filter((p) => p.hasConflict).length;
                      return (
                        <div key={iso} className="cal-dh">
                          <div className="cal-dh-t flex items-start justify-between gap-1">
                            <div aria-current={isToday ? "date" : undefined}>
                              <span className="block text-caption text-[var(--eh-text-muted)]">
                                {day.toLocaleDateString("en-US", { weekday: "short" })}
                                {isToday && <span className="sr-only"> (today)</span>}
                              </span>
                              <b className={cn("block text-header", isToday && "today")}>
                                {isToday ? (
                                  <span className="inline-grid h-7 w-7 place-items-center rounded-full bg-[var(--eh-text)] text-row text-[var(--eh-bg)]">
                                    {day.getDate()}
                                  </span>
                                ) : (
                                  day.getDate()
                                )}
                              </b>
                            </div>
                            {conflicts > 0 && (
                              <Badge tone="warn" variant="soft" data-testid={`conflict-badge-${iso}`}>
                                <Icon name="alert-triangle" className="h-3 w-3 shrink-0" />
                                <span>Overlap</span>
                              </Badge>
                            )}
                          </div>
                          <div className="cal-allday">
                            {dayItems.slice(0, mode === "day" ? 6 : 3).map((it, idx) => (
                              <button
                                key={`ci-${idx}`}
                                type="button"
                                onClick={() => openItemTarget(it)}
                                className="border border-[var(--eh-border-subtle)] bg-[var(--eh-bg)] hover:bg-[var(--eh-hover)]"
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
                                style={{
                                  background: `color-mix(in srgb, ${calendarColor(eventHue(accounts, ev.calendar))} 26%, var(--eh-bg))`,
                                }}
                              >
                                <span className="truncate">{ev.title}</span>
                              </button>
                            ))}
                          </div>
                        </div>
                      );
                    })}
                  </div>

                  <div ref={scrollRef} className="cal-scroll">
                    <div className="relative flex w-full" style={{ height: `${24 * HOUR_HEIGHT_PX}px` }}>
                      <div className="cal-hours">
                        {Array.from({ length: 23 }, (_, i) => i + 1).map((hour) => (
                          <span key={hour} style={{ top: `${hour * HOUR_HEIGHT_PX}px` }}>
                            {hourLabel(hour)}
                          </span>
                        ))}
                      </div>
                      {shownDays.map((day) => {
                        const iso = formatIsoDay(day);
                        const placed = layoutDayEvents(visibleEvents, day);
                        const now = new Date();
                        const showNowLine = iso === todayIso && !demo;
                        const nowTopPx = (now.getHours() + now.getMinutes() / 60) * HOUR_HEIGHT_PX;
                        return (
                          <div key={iso} className="cal-day">
                            {Array.from({ length: 23 }, (_, i) => i + 1).map((h) => (
                              <div key={h} className="cal-line" style={{ top: `${h * HOUR_HEIGHT_PX}px` }} />
                            ))}
                            {showNowLine && <div aria-hidden="true" className="cal-now" style={{ top: `${nowTopPx}px` }} />}
                            {placed.map((p) => {
                              const startTime = new Date(p.event.start).toLocaleTimeString("en-US", {
                                hour: "numeric",
                                minute: "2-digit",
                              });
                              const suggested = p.event.kind === "suggested";
                              const fresh = p.event.kind === "new";
                              return (
                                <button
                                  key={`${p.event.id}-${iso}`}
                                  type="button"
                                  data-testid={`cal-event-${p.event.id}`}
                                  onClick={() => setSelectedEvent(p.event)}
                                  style={{
                                    ...eventStyle(p.event.calendar),
                                    top: `${p.topPx + 1}px`,
                                    height: `${p.heightPx - 4}px`,
                                    left: `calc(${p.leftPct}% + 6px)`,
                                    width: `calc(${p.widthPct}% - 12px)`,
                                  }}
                                  className={cn("cal-ev", suggested && "suggested", fresh && "new")}
                                >
                                  <b>
                                    {suggested && <span aria-hidden="true" className="wk-dot sun" />}
                                    <span className="truncate">{p.event.title}</span>
                                    {p.hasConflict && <Icon name="alert-triangle" className="h-3 w-3 shrink-0 text-[var(--eh-warn)]" />}
                                  </b>
                                  {p.heightPx >= 34 && <span>{suggested || fresh ? (p.event.notes ?? startTime) : p.event.calendar}</span>}
                                </button>
                              );
                            })}
                          </div>
                        );
                      })}
                    </div>
                  </div>
                </div>
              )}
            </div>

            {/* Reminders & check-ins, from the Calendars column */}
            {remindersOpen && (
              <div
                data-testid="calendar-reminders"
                className="flex w-[270px] shrink-0 flex-col gap-3 overflow-y-auto border-l border-[var(--eh-border-subtle)] p-3.5"
              >
                <div className="flex items-center justify-between">
                  <div className="text-list font-semibold text-[var(--eh-text)]">Reminders &amp; check-ins</div>
                  <WarmButton
                    size="sm"
                    tone="quiet"
                    icon={<Icon name="plus" className="h-3.5 w-3.5" />}
                    onClick={() => openAddDialog("reminder")}
                  >
                    Reminder
                  </WarmButton>
                </div>
                {reminders.length === 0 ? (
                  <p className="text-caption text-[var(--eh-text-muted)]">No reminders scheduled.</p>
                ) : (
                  reminders.map((rem) => (
                    <div key={rem.id} className="wk-card flex flex-col gap-1 px-3 py-2.5">
                      <div className="text-caption font-semibold text-[var(--eh-text)]">{rem.title}</div>
                      <div className="text-micro text-[var(--eh-text-muted)]">
                        {rem.nextAt
                          ? new Date(rem.nextAt).toLocaleString(undefined, { weekday: "short", hour: "numeric", minute: "2-digit" })
                          : (rem.repeat ?? "Scheduled")}
                      </div>
                      {rem.note && <div className="line-clamp-2 text-caption text-[var(--eh-text-faint)]">{rem.note}</div>}
                    </div>
                  ))
                )}
              </div>
            )}
          </div>
        </div>
      </section>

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
    </WarmPage>
  );
}
