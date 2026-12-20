import type { ChatMsg, OpenSecondState } from "@/api/types.ts";

/**
 * The chats W1.3 (Context) and W1.5 (Team Updates) open on. Their right sidebar data lives in `w1Fixtures.sidebar.ts`,
 * which only the lazily loaded sidebar reads.
 */

function w1DemoMode(): string {
  if (typeof window === "undefined") return "";
  return new URLSearchParams(window.location.search).get("demo")?.trim().toLowerCase() ?? "";
}

/** W1.3's chat: what Scout found about the studio, and two things the Lead now remembers. */
function contextChat(): ChatMsg[] {
  return [
    { id: 9301, mine: true, time: "9:23 AM", text: "What do we know about the studio fit-out so far?" },
    {
      id: 9302,
      mine: false,
      time: "9:24 AM",
      text: "Two quotes are in. Northstar Build is $14k with permits and drywall included. Maple Ridge is $11k, but both of those are extra, so it lands near $15k.",
      threads: [{ room: 12, task: 0, key: "", title: "Studio quotes", status: "waiting", live: "waiting on your pick", replies: 2 }],
    },
    { id: 9303, mine: true, time: "9:25 AM", text: "Great. Keep the March budget under $15k." },
    { id: 9304, mine: false, time: "9:26 AM", text: "Noted. I will flag anything that would push it past $15k before you say yes." },
    { id: 9305, mine: true, time: "9:27 AM", text: "And I always want an aisle seat." },
    { id: 9306, mine: false, time: "9:27 AM", text: "Got it. Aisle seats out of Seattle from now on." },
  ];
}

/** W1.5's chat in Team Updates: the morning round from Coder, Scout and Everyday. */
function teamChat(): ChatMsg[] {
  return [
    { id: 9501, mine: true, time: "8:00 AM", text: "What are the updates guys?" },
    {
      id: 9502,
      mine: false,
      time: "8:01 AM",
      text: "The double invoice bug is fixed and PR #419 is on its last test run.\nIf it passes, it ships with the next release.",
      threads: [{ room: 11, task: 419, key: "", title: "Billing PR", status: "working", planDone: 4, planTotal: 5, replies: 0 }],
    },
    {
      id: 9503,
      mine: false,
      time: "8:01 AM",
      text: "Seattle to Toronto dropped from $312 to $248, so I held a seat until midnight.\nBoth studio quotes are in and ready to compare.",
      threads: [{ room: 12, task: 0, key: "", title: "Flight and quotes", status: "waiting", live: "2 need you", replies: 2 }],
    },
    {
      id: 9504,
      mine: false,
      time: "8:02 AM",
      text: "Your inbox is down to 6, with 3 replies drafted for you to read.\nRent is due Friday, and I will ask before paying it.",
    },
  ];
}

/** The W1 demo's context data, merged over the base W1 preview state: W1.3 and W1.5 open on their own chats. */
export function w1ContextState(now: number): Partial<OpenSecondState> {
  void now;
  const mode = w1DemoMode();
  if (mode === "w1-context") return { chat: contextChat(), approvals: [], issues: [], working: [] };
  if (mode === "w1-team") return { chat: teamChat() };
  return {};
}
