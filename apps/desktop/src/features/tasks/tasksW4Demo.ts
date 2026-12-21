import type { TeammateRole } from "@/design-system/index.ts";
import type { W4Plan, W4Round } from "./TasksW4Detail.tsx";

/**
 * Tasks as the approved frame draws it (W4.1, `?demo=1` only): what waits on Alex, what the teammates are running, what
 * is due today, and the Northstar pricing page open with its three result rounds.
 */

export interface W4DemoRow {
  id: string;
  title: string;
  meta: string;
  role?: TeammateRole;
}

export const W4_DEMO_COUNTS = { today: 5, upcoming: 4, anytime: 3, done: 18 } as const;

export const W4_DEMO_WAITING: readonly W4DemoRow[] = [
  { id: "pricing", title: "Redesign the Northstar pricing page", meta: "Round 3 ready · Coder", role: "coder" },
  { id: "pr419", title: "Merge PR #419, billing fix", meta: "All 5 checks passed · Coder", role: "coder" },
  { id: "flight", title: "Book SEA → YYZ on Jan 8", meta: "$248 seat held until midnight · Scout", role: "scout" },
];

export const W4_DEMO_RUNNING: readonly W4DemoRow[] = [
  { id: "q4", title: "Summarize Q4 billing numbers for Maya", meta: "Reading 4 files · Coder", role: "coder" },
  { id: "quotes", title: "Compare 3 Toronto studio quotes", meta: "Step 2 of 4 · Scout", role: "scout" },
];

export const W4_DEMO_DUE: readonly W4DemoRow[] = [
  { id: "insurance", title: "Renew the car insurance", meta: "2 quotes in · Everyday", role: "everyday" },
  { id: "dana", title: "Reply to Dana about the start date", meta: "Home & Reno" },
];

export const W4_DEMO_DONE_WEEK = 18;

export const W4_DEMO_DETAIL = {
  id: "pricing",
  where: "Northstar · #launch",
  status: { label: "Waiting on you", tone: "sun" as const },
  published: "Round 3 published 8:40 AM · 3 rounds",
  title: "Redesign the Northstar pricing page",
  message: {
    who: "Coder",
    role: "coder" as TeammateRole,
    at: "8:40 AM",
    text: "Round 3 is one plan table with the yearly switch up top and a calmer FAQ. Three screens, click any to see it full size.",
  },
  rounds: [
    {
      key: "r1",
      n: 1,
      name: "First try",
      latest: false,
      meta: "1 screen · Dec 17",
      screens: [{ key: "s1", caption: "01 Plans · first try", mock: "plans" }],
    },
    {
      key: "r2",
      n: 2,
      name: "Two-column compare",
      latest: false,
      meta: "2 screens · yesterday",
      screens: [
        { key: "s1", caption: "01 Two plans side by side", mock: "plans" },
        { key: "s2", caption: "02 FAQ", mock: "faq" },
      ],
    },
    {
      key: "r3",
      n: 3,
      name: null,
      latest: true,
      meta: "3 screens · 8:40 AM",
      screens: [
        { key: "s1", caption: "01 Plans · yearly switch", mock: "plans" },
        { key: "s2", caption: "02 Plan table", mock: "plans" },
        { key: "s3", caption: "03 FAQ", mock: "faq" },
      ],
    },
  ] satisfies W4Round[],
  ask: {
    label: "Waiting on you · 8:40 AM",
    question: "Keep Round 3, or ask for changes?",
    yes: "Yes, keep Round 3",
    changes: "Ask for changes",
  },
  plan: {
    done: 2,
    total: 4,
    steps: [
      { key: "p1", title: "Read the current page and your notes", done: true },
      { key: "p2", title: "Design rounds until it feels right", done: true },
      { key: "p3", title: "You pick one", done: false },
      { key: "p4", title: "Coder ships it behind a flag", done: false },
    ],
  } satisfies W4Plan,
};
