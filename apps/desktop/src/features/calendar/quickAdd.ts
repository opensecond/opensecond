import { addDays, formatIsoDay } from "./calendarLayout.ts";

/** What a quick-add line says: "Lunch with Sam Thursday 12:30 at Tilikum Place". */
export interface QuickAddParse {
  title: string;
  /** The day it lands on (`YYYY-MM-DD`), when the line names one. */
  day: string | null;
  /** `HH:MM`, 24-hour, when the line names a time. */
  start: string | null;
  /** One hour after the start. */
  end: string | null;
  place: string | null;
}

const WEEKDAYS = ["sunday", "monday", "tuesday", "wednesday", "thursday", "friday", "saturday"] as const;
const DAY_RE = /\b(today|tomorrow|sun(?:day)?|mon(?:day)?|tue(?:s|sday)?|wed(?:nesday)?|thu(?:rs|rsday)?|fri(?:day)?|sat(?:urday)?)\b/i;
const TIME_RE = /\b(?:at\s+)?(\d{1,2})(?::(\d{2}))?\s*(am|pm)\b|\b(?:at\s+)?(\d{1,2}):(\d{2})\b/i;
const PLACE_RE = /\s+at\s+([A-Z][^,]*)$/;

const pad = (n: number) => String(n).padStart(2, "0");

/**
 * Reads a quick-add line on this device: the day (a weekday on or after `from`, today or tomorrow), the time (12:30,
 * 3pm; a bare 1–7 o'clock is the afternoon) and the place after a final "at". Whatever is left is the title.
 */
export function parseQuickAdd(text: string, from: Date): QuickAddParse {
  let rest = ` ${text.trim()} `;
  let day: string | null = null;
  let start: string | null = null;
  let place: string | null = null;

  const placeMatch = PLACE_RE.exec(rest.trimEnd());
  if (placeMatch?.[1] && !/^\d/.test(placeMatch[1])) {
    place = placeMatch[1].trim();
    rest = rest.trimEnd().slice(0, placeMatch.index) + " ";
  }

  const timeMatch = TIME_RE.exec(rest);
  if (timeMatch) {
    const meridiem = timeMatch[3]?.toLowerCase();
    let hour = Number.parseInt(timeMatch[1] ?? timeMatch[4] ?? "0", 10);
    const minute = Number.parseInt(timeMatch[2] ?? timeMatch[5] ?? "0", 10);
    if (meridiem === "pm" && hour < 12) hour += 12;
    if (meridiem === "am" && hour === 12) hour = 0;
    if (!meridiem && hour >= 1 && hour <= 7) hour += 12;
    if (hour <= 23 && minute <= 59) {
      start = `${pad(hour)}:${pad(minute)}`;
      rest = rest.replace(timeMatch[0], " ");
    }
  }

  const dayMatch = DAY_RE.exec(rest);
  if (dayMatch?.[1]) {
    const word = dayMatch[1].toLowerCase();
    const base = new Date(from.getFullYear(), from.getMonth(), from.getDate());
    if (word === "today") day = formatIsoDay(base);
    else if (word === "tomorrow") day = formatIsoDay(addDays(base, 1));
    else {
      const target = WEEKDAYS.findIndex((w) => w.startsWith(word.slice(0, 3)));
      const delta = (target - base.getDay() + 7) % 7;
      day = formatIsoDay(addDays(base, delta));
    }
    rest = rest.replace(dayMatch[0], " ");
  }

  const end = start ? `${pad((Number.parseInt(start.slice(0, 2), 10) + 1) % 24)}:${start.slice(3)}` : null;
  const title = rest.replace(/\s+/g, " ").trim();
  return { title, day, start, end, place };
}

/** "Thu Dec 24 · 12:30–1:30 PM": the chip that shows what the line was read as. */
export function quickAddWhen(parse: QuickAddParse): string | null {
  if (!parse.day) return null;
  const [y, m, d] = parse.day.split("-").map((n) => Number.parseInt(n, 10));
  const date = new Date(y ?? 2000, (m ?? 1) - 1, d ?? 1);
  const dayLabel = date.toLocaleDateString("en-US", { weekday: "short", month: "short", day: "numeric" }).replace(",", "");
  if (!parse.start || !parse.end) return dayLabel;
  const fmt = (hm: string, withMeridiem: boolean) => {
    const h = Number.parseInt(hm.slice(0, 2), 10);
    const label = `${h % 12 === 0 ? 12 : h % 12}:${hm.slice(3)}`;
    return withMeridiem ? `${label} ${h < 12 ? "AM" : "PM"}` : label;
  };
  const sameHalf = Number.parseInt(parse.start, 10) < 12 === Number.parseInt(parse.end, 10) < 12;
  return `${dayLabel} · ${fmt(parse.start, !sameHalf)}–${fmt(parse.end, true)}`;
}
