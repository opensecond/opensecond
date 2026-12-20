import type { DemoContextData } from "@/features/chat/sidebar/demoData.ts";
import type { TeamRoutineGroup } from "@/features/chat/sidebar/TeamRoutinesPanel.tsx";
import type { ChannelThreadItem } from "@/features/chat/sidebar/threadModel.ts";

/**
 * The W1 demo's right sidebar data: the threads of W1.2, the Context of W1.3 and Team Updates' routines of W1.5. Only the
 * (lazily loaded) right sidebar reads it, so it stays out of the entry bundle.
 */

const MIN = 60_000;
const ago = (now: number, minutes: number) => new Date(now - minutes * MIN).toISOString();

const BILLING_PR = "https://github.com/northstar/billing-app/pull/419";

/** W1.2's threads: one waiting on you, Coder's Billing PR at work, three idle and four resolved. */
export function w1SidebarThreads(roomId: number, now = Date.now()): ChannelThreadItem[] {
  const base = { parentRoomId: roomId, repliesCount: 0, unread: false } as const;
  const idle = (id: string, title: string, subtitle: string, teammate: string, minutes: number, label: string): ChannelThreadItem => ({
    ...base,
    id,
    kind: "discussion",
    group: "idle",
    title,
    subtitle,
    teammate,
    updatedAt: ago(now, minutes),
    timeLabel: label,
    planSteps: [],
  });
  const resolved = (id: string, title: string, subtitle: string, teammate: string, days: number): ChannelThreadItem => ({
    ...idle(id, title, subtitle, teammate, days * 1440, `${days}d`),
    group: "resolved",
  });
  return [
    {
      ...base,
      id: "room:412",
      kind: "discussion",
      group: "waiting",
      title: "Studio quotes",
      subtitle: "Northstar Build at $14k or Maple Ridge at $11k?",
      teammate: "scout",
      roomId: 412,
      unread: true,
      updatedAt: ago(now, 8),
      timeLabel: "8m",
      repliesCount: 2,
      planSteps: [],
      messages: [
        { id: "q-1", mine: true, author: "Alex", time: "9:02 AM", text: "Can you get two quotes for the studio fit-out?" },
        {
          id: "q-2",
          mine: false,
          author: "Scout",
          role: "Research",
          time: "9:24 AM",
          text: "Northstar Build is $14k with permits and drywall included. Maple Ridge is $11k, but both are extra, so it lands near $15k.",
        },
      ],
    },
    {
      ...base,
      id: "task:419",
      kind: "task",
      group: "working",
      title: "Billing PR #419",
      subtitle: "4 of 5 done · Running the billing tests",
      teammate: "coder",
      taskId: 419,
      roomId: 419,
      prNumber: 419,
      planDone: 4,
      planTotal: 5,
      progressFraction: 0.8,
      updatedAt: ago(now, 0),
      timeLabel: "now",
      repliesCount: 1,
      workerName: "Coder",
      workerPlace: "on Studio Mac",
      planSteps: [
        { id: 1, title: "Reproduce the double invoice", state: "done" },
        { id: 2, title: "Reuse the invoice on a retry", state: "done", linkLabel: "diff", linkUrl: `${BILLING_PR}/files` },
        { id: 3, title: "Add 12 tests for retries", state: "done", linkLabel: "tests", linkUrl: `${BILLING_PR}/checks` },
        { id: 4, title: "Open the pull request", state: "done", linkLabel: "PR #419", linkUrl: BILLING_PR },
        { id: 5, title: "Run the full billing suite", state: "doing" },
      ],
      activeToolSteps: [
        { id: "t-read", kind: "info", label: "Read 14 files in billing", durationLabel: "22s" },
        { id: "t-edit", kind: "edit", label: "invoices.ts", added: 64, removed: 12 },
        { id: "t-test", kind: "command", label: "billing tests", detail: "118 of 142 passed", durationLabel: "1m 08s" },
      ],
      messages: [
        {
          id: "b-1",
          mine: true,
          author: "Alex",
          time: "9:02 AM",
          text: "Find out why some customers get two invoices, fix it, and get it ready to ship.",
        },
        {
          id: "b-2",
          mine: false,
          author: "Coder",
          place: "on Studio Mac",
          time: "12 min",
          text: "Found it. A payment retry made a second invoice instead of reusing the first one. It is fixed, and I am making sure nothing else moved.",
        },
      ],
    },
    idle("room:413", "Thursday roadmap review", "Note to Maya is ready to send", "lead", 14, "14m"),
    idle("room:414", "Toronto trip, March", "Hotel shortlist saved · 3 options", "scout", 120, "2h"),
    idle("room:415", "Utility bill is up 38%", "Everyday asked the provider why", "everyday", 300, "5h"),
    resolved("room:416", "Rent for December", "Paid after your yes · $2,150", "everyday", 1),
    resolved("room:417", "Login page typo", "Fixed and shipped", "coder", 2),
    resolved("room:418", "Seattle hotel", "Booked at $189 a night", "scout", 3),
    resolved("room:419", "Dentist on Tuesday", "Moved to 4 PM", "everyday", 4),
  ];
}

/** W1.3's Context: instructions, two pins, the billing-app folder, three memories, two of twelve files and the cast. */
export function w1ContextForRoom(roomId: number, now = Date.now()): DemoContextData {
  return {
    card: {
      room: roomId,
      summary: "Keep replies short. Use US dollars. Ask me before anything is sent, booked or paid.",
      updatedAt: ago(now, 60),
    },
    folder: "billing-app",
    device: "Studio Mac",
    mode: "Default",
    spaceName: "Personal space",
    apps: ["GitHub", "Gmail", "Google Calendar", "Google Drive"],
    appMarks: ["github", "gmail", "google-calendar", "google-drive"],
    pinned: [
      { id: "pin-roadmap", name: "Q1 roadmap.pdf", meta: "Maya Patel" },
      { id: "pin-floor", name: "Studio floor plan.pdf", meta: "2 pages" },
    ],
    facts: [
      {
        id: "w1-aisle",
        category: "preferences",
        title: "Aisle seat",
        text: "Aisle seat, flying out of Seattle.",
        source: "You said so · today",
        updated: ago(now, 3),
      },
      {
        id: "w1-budget",
        category: "decisions",
        title: "March budget",
        text: "Keep the March budget under $15k.",
        source: "You said so · today",
        updated: ago(now, 4),
      },
      {
        id: "w1-maya",
        category: "people",
        title: "Maya Patel",
        text: "Maya Patel likes morning calls.",
        source: "From your calendar",
        updated: ago(now, 1440),
      },
    ],
    notes: [
      {
        uid: "w1-n1",
        who: "assistant",
        day: "",
        at: ago(now, 30),
        text: "Northstar invoices go out on the 1st.",
        created: ago(now, 30),
        updated: ago(now, 30),
      },
      {
        uid: "w1-n2",
        who: "assistant",
        day: "",
        at: ago(now, 90),
        text: "Maple Ridge quotes leave out permits.",
        created: ago(now, 90),
        updated: ago(now, 90),
      },
      {
        uid: "w1-n3",
        who: "assistant",
        day: "",
        at: ago(now, 240),
        text: "Toronto hotels are cheaper midweek.",
        created: ago(now, 240),
        updated: ago(now, 240),
      },
    ],
    outputs: [
      { id: "w1-out-pr", kind: "pr", title: "Billing PR #419", url: BILLING_PR, updatedAt: ago(now, 0), timeLabel: "now" },
      { id: "w1-out-quotes", kind: "file", title: "Quote comparison", updatedAt: ago(now, 8), timeLabel: "8m" },
    ],
    filesTotal: 12,
    agents: [
      { id: "main", name: "Lead", mode: "active" },
      { id: "coder", name: "Coder", mode: "active" },
      { id: "scout", name: "Scout", mode: "active" },
      { id: "everyday", name: "Everyday", mode: "active" },
      { id: "guard", name: "Guard", mode: "active" },
    ],
    links: [],
  };
}

/** W1.5: what Team Updates' teammates own, and the routines each keeps. */
export const W1_TEAM_ROUTINES: readonly TeamRoutineGroup[] = [
  {
    agent: "coder",
    name: "Coder",
    owns: "Billing, tests and releases",
    routines: [
      { id: "coder-release", icon: "git-branch", when: "On GitHub release", what: "Write the notes", on: true },
      { id: "coder-errors", icon: "clock", when: "Daily 8 AM", what: "Check overnight errors", on: true },
    ],
  },
  {
    agent: "scout",
    name: "Scout",
    owns: "Prices, quotes and research",
    routines: [
      { id: "scout-fares", icon: "clock", when: "Daily 8 AM", what: "Check Toronto fares", on: true },
      { id: "scout-deals", icon: "repeat", when: "Mondays 9 AM", what: "Look for better deals", on: true },
    ],
  },
  {
    agent: "everyday",
    name: "Everyday",
    owns: "Inbox, bills and calendar",
    routines: [
      { id: "everyday-brief", icon: "clock", when: "Daily 8 AM", what: "Morning brief", on: true },
      { id: "everyday-bills", icon: "repeat", when: "Fridays 4 PM", what: "Bills due next week", on: true },
    ],
  },
];
