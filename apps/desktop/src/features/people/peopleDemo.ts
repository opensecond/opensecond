import type { TeammateRole } from "@/design-system/index.ts";

export interface DemoPerson {
  id: string;
  name: string;
  line: string;
}

/** Demo people fixtures for browser preview (`?demo=1`). A real workspace never shows these. */
export const W3_DEMO_PEOPLE: readonly DemoPerson[] = [
  { id: "maya", name: "Maya Patel", line: "Manager at Northstar · 1:1 Tuesdays" },
  { id: "sam", name: "Sam Rivera", line: "Partner · dinner Friday at 7" },
  { id: "dana", name: "Dana Brooks", line: "Contractor · Toronto studio quote pending" },
  { id: "jordan", name: "Jordan Lee", line: "Friend · birthday Jan 3" },
  { id: "priya", name: "Priya Shah", line: "Calico · design partner" },
  { id: "emily", name: "Dr. Emily Chen", line: "Dentist · check-up in April" },
  { id: "marcus", name: "Marcus Ortiz", line: "Landlord · rent due the 1st" },
];

export const W3_DEMO_PEOPLE_COUNT = 38;

export const W3_DEMO_MAYA = {
  about: "Your manager at Northstar · maya@northstar.example.com · Seattle",
  remember:
    "Prefers short summaries with the trend first. Meets you Tuesdays at 10 AM. Asked for the Q4 billing numbers by Friday, and likes decks under 10 slides.",
  together: [
    ["Open tasks", "Roadmap deck for Thursday"],
    ["Next meeting", "Tue Dec 22, 10:00 AM"],
    ["Last email", "“Roadmap deck looks great” · yesterday"],
    ["Shared space", "Northstar"],
  ] as const,
  teammates: [
    { role: "coder", name: "Coder", did: "Prepped the billing numbers for her deck" },
    { role: "everyday", name: "Everyday", did: "Drafted 2 replies to her, both sent by you" },
    { role: "scout", name: "Scout", did: "Found 3 venues for the team offsite in Seattle" },
  ] as const satisfies readonly { role: TeammateRole; name: string; did: string }[],
  note: { title: "Birthday on Feb 9", text: "Everyday will remind you a week before, and can suggest a gift under $60." },
} as const;
