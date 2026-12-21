import type { TeammateRole } from "@/design-system/index.ts";

/**
 * Work (W3) as the approved frames draw it, for the browser preview opened with `?demo=1`: Alex's four goals, the people
 * OpenSecond knows, Sunday's review and what it remembers. A real workspace never shows these.
 */

export interface DemoGoal {
  id: number;
  rank: number;
  title: string;
  /** "By Feb 28 · fed by Northstar space, Coder" without the "fed by" names. */
  when: string;
  fedBy: readonly string[];
  /** The teammate that feeds it most; its colour draws the ring and the bars. */
  role: TeammateRole | null;
  /** 0..1 */
  progress: number;
  /** Bar heights in px (3 is a quiet dash). */
  bars: readonly number[];
  right: string;
  drifting?: string;
}

export const W3_DEMO_GOALS: readonly DemoGoal[] = [
  {
    id: 1,
    rank: 1,
    title: "Ship the Northstar billing launch",
    when: "By Feb 28",
    fedBy: ["Northstar space", "Coder"],
    role: "coder",
    progress: 0.72,
    bars: [15, 23, 26, 18, 23, 7, 5],
    right: "14 tasks done this week",
  },
  {
    id: 2,
    rank: 2,
    title: "Pass the CPA exam, FAR section",
    when: "Jan 19",
    fedBy: ["Personal space", "#study"],
    role: null,
    progress: 0.18,
    bars: [3, 3, 3, 3, 3, 3, 3],
    right: "No activity in 9 days",
    drifting: "Drifting · 9 days quiet",
  },
  {
    id: 3,
    rank: 3,
    title: "Run the Seattle half marathon",
    when: "May 17",
    fedBy: ["Calendar", "Everyday"],
    role: "everyday",
    progress: 0.45,
    bars: [13, 3, 15, 3, 18, 3, 26],
    right: "4 runs this week",
  },
  {
    id: 4,
    rank: 4,
    title: "Save $8,000 by summer",
    when: "Target $8,000",
    fedBy: ["Everyday", "#home"],
    role: "guard",
    progress: 0.58,
    bars: [3, 7, 3, 3, 10, 3, 3],
    right: "$4,640 of $8,000",
  },
];

export const W3_DEMO_DRIFT = {
  title: "CPA exam prep hasn’t moved in 9 days, and the exam is 30 days away.",
  detail: "31 of your 38 working hours this week went to the Northstar launch.",
  yes: "Block 2 hours tomorrow",
  ask: "Ask Scout for a plan",
} as const;

export interface DemoPerson {
  id: string;
  name: string;
  line: string;
}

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

export const W3_DEMO_REVIEW = {
  date: "Sunday, December 20",
  written: "Written at 9:00 PM · updates as the day goes",
  brief: [
    "A calm Sunday. Scout ",
    { b: "held a SEA → YYZ seat" },
    " for $248 until midnight, waiting on your yes. Coder has ",
    { b: "PR #419" },
    " on its last test run. Maya moved the roadmap review to ",
    { b: "Thursday at 10 AM" },
    ", and you said you were tired after the dentist, so I kept the evening clear.",
  ] as const,
  notes: [
    { at: "8:40 PM", text: "Tired after the dentist. Sam was great, promised pizza Friday.", tag: "Home" },
    { at: "2:05 PM", text: "Idea: the launch email should come from me, not the product.", tag: "Northstar" },
    { at: "11:30 AM", text: "Maya prefers updates on Mondays, async.", tag: "→ remembered" },
    { at: "8:15 AM", text: "Slept badly. Keep mornings light this week.", tag: "Home" },
  ] as const,
  range: "Dec 14 – 20",
  stats: [
    { label: "Tasks finished", value: "23", note: "+6 on last week" },
    { label: "Time saved", value: "5h 40m", note: "estimated" },
    { label: "Approvals", value: "9", note: "all answered" },
    { label: "Money saved", value: "$84", note: "2 subscriptions cut" },
  ] as const,
  goals: [
    { rank: 1, title: "Northstar billing launch", role: "coder", pct: 0.82, right: "31h · 14 tasks" },
    { rank: 2, title: "CPA exam, FAR", role: null, pct: 0, right: "0h · drifting", drifting: true },
    { rank: 3, title: "Seattle half marathon", role: "everyday", pct: 0.22, right: "4h · 4 runs" },
    { rank: 4, title: "Save $8,000", role: "guard", pct: 0.12, right: "1h · +$520" },
  ] as const satisfies readonly {
    rank: number;
    title: string;
    role: TeammateRole | null;
    pct: number;
    right: string;
    drifting?: boolean;
  }[],
  nudge: { text: "Your #2 goal got nothing. Block 2 hours Tue and Thu?", yes: "Yes, block them" },
  done: [
    { title: "Moved the roadmap review to Thursday", who: "Everyday" },
    { title: "Merged billing fix PR #417", who: "Coder" },
    { title: "Held SEA → YYZ seat until midnight", who: "Scout" },
    { title: "Paid the water bill, $64", who: "You" },
  ] as const,
} as const;

export const W3_DEMO_MEMORY = {
  confirm: [
    { id: "c1", text: "The team offsite moves to March 12", from: "From Maya’s email · today" },
    { id: "c2", text: "You’ll present the launch at the offsite", from: "From Priya in #calico-launch · yesterday" },
  ],
  always: [
    { id: "a1", label: "You", text: "Product lead at Northstar, lives in Seattle", pinned: true },
    { id: "a2", label: "Home", text: "Partner Sam. Rent $1,850, due the 1st", pinned: true },
    { id: "a3", label: "Work", text: "Prefers short replies, numbers after the trend", pinned: false },
    { id: "a4", label: "Now", text: "Billing launch ships Feb 28", pinned: false },
  ],
  learned: [
    { id: 1, role: "everyday", text: "Shorter replies before 10 AM", from: "From how you answered last week", day: 9 },
    { id: 2, role: "scout", text: "Ask before booking anything over $200", from: "From your correction on the Toronto hotel", day: 3 },
  ] as const satisfies readonly { id: number; role: TeammateRole; text: string; from: string; day: number }[],
  week: "Learned 6 new things and used your memory in 41 replies. 2 things need a check.",
  teammates: [
    { role: "coder", name: "Coder", notes: 12 },
    { role: "scout", name: "Scout", notes: 8 },
    { role: "everyday", name: "Everyday", notes: 15 },
    { role: "guard", name: "Guard", notes: 4 },
  ] as const satisfies readonly { role: TeammateRole; name: string; notes: number }[],
  privateChat: "#private",
} as const;
