import type { BrowserInfo } from "@/api/types.ts";
import type { TeammateRole } from "@/design-system/index.ts";

/** The Live browser frame's own content (W5.3), shown only with `?demo=1`. The thread's steps are not served yet. */

export const DEMO_BROWSER: BrowserInfo = {
  connected: true,
  url: "https://airline.example.com/booking/seats",
  title: "Choose your seat",
  driver: "Scout",
  task: null,
  control: "agent",
  handoff: null,
  chromeUI: false,
  device: null,
  tabs: [{ id: 1, url: "https://airline.example.com/booking/seats", title: "Choose your seat", active: true }],
  fileRequest: null,
};

export const DEMO_BROWSER_THREAD = {
  role: "scout" as TeammateRole,
  subtitle: "Toronto flight · thread",
  ask: "Book me Seattle → Toronto on Jan 8, aisle seat, under $300.",
  who: "Prices, quotes and research · 9:20 AM",
  /** `**bold**` runs are drawn bold. */
  reply: "Found a nonstop at 7:05 AM for **$248** and held it. I’m picking an aisle seat now, you can watch on the right.",
  steps: [
    { text: "Search fares, Jan 8", state: "done" },
    { text: "Hold the best nonstop", state: "done" },
    { text: "Pick seat 14C, aisle", state: "now" },
    { text: "Pay with card ending 4421", state: "needs" },
  ] as const,
  turn: {
    tag: "Your turn · sign-in code",
    title: "The airline sent a 6-digit code to your phone.",
    body: "Take over to type it. Scout waits, then picks up right where you left off.",
  },
  footer: { step: "Step 3 of 4 · picking seat 14C, aisle", next: "Payment needs you next" },
} as const;
