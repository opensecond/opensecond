import type { Note } from "@/api/types.ts";

/** The Notes frame's own content (W5.2), shown only with `?demo=1`. Folders, pins, privacy and read-by are not served yet. */

export interface DemoNoteMeta {
  group: "Pinned" | "Today" | "Earlier";
  when: string;
  preview?: string;
  folder: string;
}

export interface DemoFolder {
  id: string;
  label: string;
  count: number;
  icon: "file-text" | "pin" | "message" | "folder" | "lock" | "sparkles";
  detail?: string;
}

const at = (day: number, h: number, m: number) => new Date(2026, 11, day, h, m).toISOString();
const note = (uid: string, day: number, h: number, m: number, text: string): Note => ({
  uid,
  who: "owner",
  day: `2026-12-${String(day).padStart(2, "0")}`,
  at: at(day, h, m),
  text,
  created: at(day, h, m),
  updated: at(day, h, m),
});

export const DEMO_NOTES: readonly Note[] = [
  note(
    "demo-studio",
    20,
    10,
    40,
    [
      "Toronto studio: tiles and dates",
      "Tiles: matte white, 6×6 in, about 95 sq ft. Dana needs the order confirmed by Friday so the crew can start on Jan 4. Budget for tile is **$1,400**.",
      "To do",
      "- [x] Pick the tile color",
      "- [ ] Confirm the order with Dana",
      "- [ ] Ask if the tiles arrive before Jan 4",
      "- [ ] Book a dumpster for the old cabinets",
    ].join("\n"),
  ),
  note(
    "demo-half",
    20,
    7,
    30,
    "Seattle half: training plan\nLong run Sundays, 6 → 11 miles by race week. Tempo on Wednesdays, easy otherwise.",
  ),
  note("demo-launch", 21, 14, 5, "Launch email\nShould come from me, not the product team. Short, one link, no feature list."),
  note("demo-groceries", 21, 9, 12, "Groceries\nOat milk, eggs, pizza dough for Friday"),
  note("demo-q4", 12, 16, 20, "Q4 numbers to check\nChurn by plan, not overall. Ask Maya for the November export."),
  note("demo-sam", 9, 19, 45, "Things Sam said\n“Clouds are just sky that’s tired”"),
];

export const DEMO_NOTE_META: Readonly<Record<string, DemoNoteMeta>> = {
  "demo-studio": {
    group: "Pinned",
    when: "10:40 AM",
    preview: "Tiles: matte white, 6×6 in. Dana needs the order confirmed",
    folder: "Toronto studio",
  },
  "demo-half": { group: "Pinned", when: "Yesterday", preview: "Long run Sundays, 6 → 11 miles…", folder: "Home" },
  "demo-launch": { group: "Today", when: "2:05 PM", preview: "Should come from me, not the product…", folder: "Northstar" },
  "demo-groceries": { group: "Today", when: "9:12 AM", folder: "Home" },
  "demo-q4": { group: "Earlier", when: "Dec 12", preview: "Churn by plan, not overall. Ask Maya…", folder: "Northstar" },
  "demo-sam": { group: "Earlier", when: "Dec 9", folder: "Home" },
};

export const DEMO_NOTE_VIEWS: readonly DemoFolder[] = [
  { id: "all", label: "All notes", count: 48, icon: "file-text" },
  { id: "pinned", label: "Pinned", count: 3, icon: "pin" },
  { id: "saved", label: "Saved from chats", count: 4, icon: "message" },
];

export const DEMO_NOTE_FOLDERS: readonly DemoFolder[] = [
  { id: "home", label: "Home", count: 12, icon: "folder" },
  { id: "northstar", label: "Northstar", count: 18, icon: "folder" },
  { id: "studio", label: "Toronto studio", count: 7, icon: "folder" },
  { id: "recipes", label: "Recipes", count: 5, icon: "folder" },
  { id: "private", label: "Private", count: 6, icon: "lock", detail: "Your teammates can’t read this folder" },
];

/** A teammate's read of the open note: what it found, and the to-do it would tick. */
export const DEMO_NOTE_SUGGESTION = {
  uid: "demo-studio",
  todo: "Ask if the tiles arrive before Jan 4",
  lead: "Scout read this note.",
  text: "Dana said the tiles ship on Dec 28, so they’ll arrive before Jan 4.",
  source: "From Dana’s email, yesterday · only a suggestion, nothing changed",
} as const;

export const DEMO_NOTE_READ_BY = "Read by Scout 2h ago for the studio quotes · by Everyday this morning for your brief";
