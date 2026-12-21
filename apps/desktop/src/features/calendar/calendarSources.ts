import type { CalendarEvent, CalendarPage as CalendarPageData } from "@/api/types.ts";
import { TEAMMATE_CAST, type TeammateRole } from "@/design-system/index.ts";

/** One calendar in the Calendars column. */
export interface CalendarSource {
  /** The name events carry in `calendar`. */
  name: string;
  /** Which cast colour draws it. */
  hue: TeammateRole;
  /** A quiet word on the right: "default", "shared". */
  meta?: string;
  hiddenByDefault?: boolean;
}

/** An account and the calendars it brings ("alex@northstar.example.com · Google"). */
export interface CalendarAccount {
  id: string;
  label: string;
  provider?: string;
  icon: "globe" | "calendar" | "message";
  calendars: CalendarSource[];
}

/** The per-calendar rules the frames show. Only "show" exists on this device today; the rest are preview-only. */
export interface CalendarRules {
  show: boolean;
  busy: boolean;
  defaultTarget: boolean;
  suggest: boolean;
  workingHours: boolean;
  fridayFree: boolean;
}

const HUES: readonly TeammateRole[] = ["coder", "lead", "everyday", "guard", "scout"];

/** The colour a calendar is drawn in. */
export function calendarColor(hue: TeammateRole): string {
  return TEAMMATE_CAST[hue].disc;
}

function hueFor(name: string): TeammateRole {
  let h = 0;
  for (const ch of name) h = (h * 31 + ch.charCodeAt(0)) >>> 0;
  return HUES[h % HUES.length]!;
}

/**
 * A live workspace's calendars: every calendar name its events carry, in one group. The server does not say yet which
 * account or provider each calendar belongs to, so they are not grouped by account.
 */
export function liveCalendarAccounts(events: readonly CalendarEvent[]): CalendarAccount[] {
  const names = [...new Set(events.map((e) => e.calendar).filter(Boolean))];
  if (names.length === 0) return [];
  return [{ id: "all", label: "Your calendars", icon: "calendar", calendars: names.map((name) => ({ name, hue: hueFor(name) })) }];
}

/** The colour of the calendar an event sits on. */
export function eventHue(accounts: readonly CalendarAccount[], calendar: string): TeammateRole {
  for (const a of accounts) {
    const found = a.calendars.find((c) => c.name === calendar);
    if (found) return found.hue;
  }
  return hueFor(calendar);
}

const at = (day: number, h: number, m = 0) => new Date(2026, 11, day, h, m).toISOString();
const ev = (
  id: string,
  title: string,
  calendar: string,
  day: number,
  start: [number, number],
  end: [number, number],
  kind = "event",
  notes: string | null = null,
): CalendarEvent => ({
  id,
  title,
  calendar,
  start: at(day, start[0], start[1]),
  end: at(day, end[0], end[1]),
  allDay: false,
  people: 1,
  day: `2026-12-${String(day).padStart(2, "0")}`,
  kind,
  location: null,
  notes,
});

/** W5.1's week: Alex's three accounts and six calendars. */
export const DEMO_CALENDAR_ACCOUNTS: readonly CalendarAccount[] = [
  {
    id: "northstar",
    label: "alex@northstar.example.com",
    provider: "Google",
    icon: "globe",
    calendars: [
      { name: "Northstar", hue: "coder", meta: "default" },
      { name: "Team offsite", hue: "lead" },
    ],
  },
  {
    id: "icloud",
    label: "iCloud",
    provider: "Personal",
    icon: "calendar",
    calendars: [
      { name: "Personal", hue: "everyday" },
      { name: "Family", hue: "guard", meta: "shared" },
      { name: "Birthdays", hue: "scout", hiddenByDefault: true },
    ],
  },
  {
    id: "calico",
    label: "alex@calico.example.com",
    provider: "Outlook",
    icon: "message",
    calendars: [{ name: "Calico", hue: "scout" }],
  },
];

/** The demo opens on the week of Monday, December 21, 2026. */
export const DEMO_CALENDAR_ANCHOR = new Date(2026, 11, 21);

export const DEMO_CALENDAR_PAGE: CalendarPageData = {
  from: "2026-12-21",
  to: "2026-12-27",
  at: at(21, 8),
  note: null,
  items: [],
  events: [
    ev("d-standup", "Standup + planning", "Northstar", 21, [9, 0], [9, 55]),
    ev("d-billing", "Billing launch review", "Northstar", 21, [15, 0], [15, 55]),
    ev("d-run", "Run · 5 miles", "Personal", 21, [17, 0], [17, 55]),
    ev("d-maya", "1:1 with Maya", "Northstar", 22, [10, 0], [10, 55]),
    ev("d-sync", "Calico design sync", "Calico", 22, [14, 0], [14, 55]),
    ev("d-dana", "Walkthrough with Dana", "Family", 23, [11, 0], [11, 55]),
    ev("d-study", "Study · CPA FAR", "Personal", 23, [15, 30], [16, 55], "suggested", "Suggested by Everyday · yes?"),
    ev("d-roadmap", "Roadmap review", "Northstar", 24, [10, 0], [10, 55]),
    ev("d-lunch", "Lunch with Sam", "Personal", 24, [12, 30], [13, 25], "new", "12:30 PM · new"),
    {
      id: "d-xmas",
      title: "Christmas Day",
      calendar: "Family",
      start: at(25, 0),
      end: at(26, 0),
      allDay: true,
      people: 0,
      day: "2026-12-25",
      kind: "holiday",
    },
  ],
};

/** The rules on the Northstar calendar, as W5.1 opens them. */
export const DEMO_RULES: CalendarRules = {
  show: true,
  busy: true,
  defaultTarget: true,
  suggest: true,
  workingHours: true,
  fridayFree: false,
};

/** The line W5.1 shows typed in Quick add. */
export const DEMO_QUICK_ADD = "Lunch with Sam Thursday 12:30 at Tilikum Place";
