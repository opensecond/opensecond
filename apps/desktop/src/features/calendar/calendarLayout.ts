import type { CalendarEvent } from "@/api/types.ts";

export const HOUR_HEIGHT_PX = 58;
export const WEEKDAYS_MON_START = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"] as const;

export type CalendarMode = "day" | "week" | "month";

export interface PlacedEvent {
  event: CalendarEvent;
  startHour: number;
  endHour: number;
  column: number;
  columns: number;
  hasConflict: boolean;
  topPx: number;
  heightPx: number;
  leftPct: number;
  widthPct: number;
}

export function formatIsoDay(d: Date): string {
  const y = d.getFullYear();
  const m = String(d.getMonth() + 1).padStart(2, "0");
  const day = String(d.getDate()).padStart(2, "0");
  return `${y}-${m}-${day}`;
}

export function parseIsoDay(iso: string): Date {
  const [y, m, d] = iso.split("-").map((n) => Number.parseInt(n, 10));
  if (y === undefined || m === undefined || d === undefined || !Number.isFinite(y) || !Number.isFinite(m) || !Number.isFinite(d)) {
    return new Date();
  }
  return new Date(y, m - 1, d, 0, 0, 0, 0);
}

export function addDays(d: Date, delta: number): Date {
  const copy = new Date(d.getFullYear(), d.getMonth(), d.getDate(), 0, 0, 0, 0);
  copy.setDate(copy.getDate() + delta);
  return copy;
}

export function addMonthsClamped(d: Date, delta: number): Date {
  const targetMonth = d.getMonth() + delta;
  const first = new Date(d.getFullYear(), targetMonth, 1);
  const lastDay = new Date(first.getFullYear(), first.getMonth() + 1, 0).getDate();
  return new Date(first.getFullYear(), first.getMonth(), Math.min(d.getDate(), lastDay), 0, 0, 0, 0);
}

/** Computes Monday-start day arrays for day, week, and month calendar views. */
export function buildCalendarRange(mode: CalendarMode, anchor: Date): { days: Date[]; from: string; to: string; title: string } {
  const base = new Date(anchor.getFullYear(), anchor.getMonth(), anchor.getDate(), 0, 0, 0, 0);
  if (mode === "day") {
    const iso = formatIsoDay(base);
    return {
      days: [base],
      from: iso,
      to: iso,
      title: base.toLocaleDateString(undefined, { weekday: "long", day: "numeric", month: "long" }),
    };
  }

  if (mode === "week") {
    const monOffset = (base.getDay() + 6) % 7;
    const monday = addDays(base, -monOffset);
    const days = Array.from({ length: 7 }, (_, i) => addDays(monday, i));
    const sunday = days[6]!;
    const sameMonth = monday.getMonth() === sunday.getMonth() && monday.getFullYear() === sunday.getFullYear();
    const title = sameMonth
      ? monday.toLocaleDateString(undefined, { month: "long", year: "numeric" })
      : `${monday.toLocaleDateString(undefined, { month: "short" })} – ${sunday.toLocaleDateString(undefined, { month: "short", year: "numeric" })}`;
    return {
      days,
      from: formatIsoDay(days[0]!),
      to: formatIsoDay(sunday),
      title,
    };
  }

  const firstOfMonth = new Date(base.getFullYear(), base.getMonth(), 1);
  const lastOfMonth = new Date(base.getFullYear(), base.getMonth() + 1, 0);
  const lead = (firstOfMonth.getDay() + 6) % 7;
  const gridStart = addDays(firstOfMonth, -lead);
  const totalDaysNeeded = lead + lastOfMonth.getDate();
  const rows = Math.ceil(totalDaysNeeded / 7);
  const days = Array.from({ length: rows * 7 }, (_, i) => addDays(gridStart, i));
  return {
    days,
    from: formatIsoDay(days[0]!),
    to: formatIsoDay(days[days.length - 1]!),
    title: firstOfMonth.toLocaleDateString(undefined, { month: "long", year: "numeric" }),
  };
}

/** DST-safe local wall-clock hour placement on `[day 00:00, nextDay 00:00)`. */
export function wallClockBoundsForDay(event: CalendarEvent, day: Date): { startHour: number; endHour: number } | null {
  const dayStart = new Date(day.getFullYear(), day.getMonth(), day.getDate(), 0, 0, 0, 0);
  const dayEnd = addDays(dayStart, 1);
  const start = new Date(event.start);
  const rawEnd = new Date(event.end);
  const end = rawEnd.getTime() < start.getTime() ? start : rawEnd;

  if (start.getTime() >= dayEnd.getTime() || end.getTime() <= dayStart.getTime()) {
    return null;
  }

  const wallHour = (d: Date) => (d.getHours() * 3600 + d.getMinutes() * 60 + d.getSeconds()) / 3600;
  const startHour = start.getTime() <= dayStart.getTime() ? 0 : Math.max(0, Math.min(24, wallHour(start)));
  const endHour = end.getTime() >= dayEnd.getTime() ? 24 : Math.max(startHour + 0.1, Math.min(24, wallHour(end)));
  return { startHour, endHour };
}

/** Greedy interval column packing, returning conflict flags per overlapping cluster. */
export function layoutDayEvents(events: readonly CalendarEvent[], day: Date): PlacedEvent[] {
  const timed: Array<{ event: CalendarEvent; startHour: number; endHour: number }> = [];
  for (const event of events) {
    if (event.allDay) continue;
    const bounds = wallClockBoundsForDay(event, day);
    if (bounds) {
      timed.push({ event, ...bounds });
    }
  }
  timed.sort((a, b) => a.startHour - b.startHour || b.endHour - a.endHour);

  const clusters: Array<typeof timed> = [];
  let current: typeof timed = [];
  let clusterEnd = -1;

  for (const item of timed) {
    if (current.length > 0 && item.startHour >= clusterEnd) {
      clusters.push(current);
      current = [];
      clusterEnd = -1;
    }
    current.push(item);
    clusterEnd = Math.max(clusterEnd, item.endHour);
  }
  if (current.length > 0) clusters.push(current);

  const placed: PlacedEvent[] = [];
  for (const cluster of clusters) {
    const colEnds: number[] = [];
    const assigned: Array<{ item: (typeof timed)[number]; col: number }> = [];
    for (const item of cluster) {
      let col = colEnds.findIndex((endH) => endH <= item.startHour);
      if (col < 0) {
        col = colEnds.length;
        colEnds.push(item.endHour);
      } else {
        colEnds[col] = item.endHour;
      }
      assigned.push({ item, col });
    }
    const cols = Math.max(1, colEnds.length);
    const hasConflict = cols > 1;
    for (const { item, col } of assigned) {
      placed.push({
        event: item.event,
        startHour: item.startHour,
        endHour: item.endHour,
        column: col,
        columns: cols,
        hasConflict,
        topPx: item.startHour * HOUR_HEIGHT_PX,
        heightPx: Math.max(18, (item.endHour - item.startHour) * HOUR_HEIGHT_PX),
        leftPct: (col / cols) * 100,
        widthPct: (1 / cols) * 100,
      });
    }
  }
  return placed;
}
