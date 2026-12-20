import type { ChatMsg } from "@/api/types.ts";

export function demoCenterMessages(demoMode: string | null | undefined): ChatMsg[] {
  const isWaitingVariant = demoMode?.toLowerCase() === "rc3" || demoMode?.toLowerCase() === "thread-waiting";
  return [
    {
      id: 501,
      mine: true,
      time: "10:14",
      at: "2026-12-20T10:14:00Z",
      text: "Let's get multi-account Apps & By-Space routing wired up with tests for PR #419.",
    },
    {
      id: 502,
      mine: false,
      time: "10:14",
      at: "2026-12-20T10:14:18Z",
      text: "On it — spun up Coding Worker on Linux PC to wire the per-space routing table and integration tests. Tracking the live plan in the thread.",
      threads: [
        {
          room: 401,
          task: 401,
          key: "",
          title: "Multi-account Apps",
          status: isWaitingVariant ? "waiting" : "working",
          planDone: isWaitingVariant ? 7 : 5,
          planTotal: 9,
          replies: isWaitingVariant ? 3 : 2,
          unread: isWaitingVariant ? 1 : 0,
        },
      ],
    },
    {
      id: 503,
      mine: true,
      time: "10:37",
      at: "2026-12-20T10:37:00Z",
      text: "Also, Northstar Build quoted $14k and Maple Ridge quoted $11k for the Toronto studio fit-out. Which contractor?",
    },
    {
      id: 504,
      mine: false,
      time: "10:38",
      at: "2026-12-20T10:38:08Z",
      text: "Maple Ridge looks cheaper upfront, but Budget and Research Analyst flagged missing permit and drywall items. Talking it through in a thread.",
      threads: [
        {
          room: 402,
          task: 0,
          key: "",
          title: "Pick a contractor",
          status: "todo",
          live: "All agree",
          replies: 4,
          unread: 1,
        },
      ],
    },
    {
      id: 505,
      mine: true,
      time: "10:40",
      at: "2026-12-20T10:40:00Z",
      text: "Great — remind me to send Maya the Q1 roadmap deck at 3:00 PM ET.",
    },
    {
      id: 506,
      mine: false,
      time: "10:41",
      at: "2026-12-20T10:41:02Z",
      text: "Done. Set for today at 3:00 PM ET.",
    },
  ];
}
