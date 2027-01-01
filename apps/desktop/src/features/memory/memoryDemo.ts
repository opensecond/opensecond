import type { TeammateRole } from "@/design-system/index.ts";

/** Demo memory fixture for browser preview (`?demo=1`). A real workspace never shows this. */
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
