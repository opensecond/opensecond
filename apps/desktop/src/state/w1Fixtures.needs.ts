import type { Approval, Issue, OpenSecondState, WorkRow } from "@/api/types.ts";

const MIN = 60_000;

/** Tonight at 11:59 PM local time: the fare Scout is holding lets go at midnight. */
function tonight(now: number): string {
  const d = new Date(now);
  d.setHours(23, 59, 0, 0);
  return d.toISOString();
}

/**
 * The W1 demo's "Waiting for your yes" (W1.4): Scout's studio fit-out pick (Northstar Build or Maple Ridge), the fare
 * Scout is holding to Toronto, and the Lead's note to Maya Patel. Three things, each one tap (or one hold) away.
 */
export function w1NeedsState(now: number): Partial<OpenSecondState> {
  const at = (minutes: number) => new Date(now - minutes * MIN).toISOString();

  const issues: Issue[] = [
    {
      id: 9401,
      key: "#9401",
      title: "Who should do the studio fit-out?",
      owner: "owner",
      status: "waiting",
      project: "Home & Reno",
      priority: 1,
      today: true,
      updated: at(8),
      agent: "scout",
      decision: {
        question: "Who should do the studio fit-out?",
        kind: "choose",
        options: ["Northstar Build", "Maple Ridge"],
        recommend: 0,
        asked: at(8),
        choices: [
          {
            label: "Northstar Build",
            badge: "$14k",
            summary: "Scout\u2019s pick. Everything is in the price.",
            fields: [
              { k: "Permits", v: "Included" },
              { k: "Drywall", v: "Included" },
              { k: "Can start", v: "March 1" },
            ],
          },
          {
            label: "Maple Ridge",
            badge: "$11k",
            summary: "Closer to $15k once the extras are added.",
            fields: [
              { k: "Permits", v: "$2,400 extra" },
              { k: "Drywall", v: "$1,600 extra" },
              { k: "Can start", v: "February 22" },
            ],
          },
        ],
      },
    },
    {
      id: 9402,
      key: "#9402",
      title: "Seattle to Toronto, Thursday",
      owner: "assistant",
      status: "working",
      project: "Toronto trip",
      priority: 1,
      today: true,
      updated: at(10),
      agent: "scout",
    },
    {
      id: 9403,
      key: "#9403",
      title: "Thursday roadmap review",
      owner: "assistant",
      status: "working",
      project: "Roadmap review",
      priority: 1,
      today: true,
      updated: at(14),
      agent: "main",
    },
  ];

  const working: WorkRow[] = [
    {
      id: "w1-studio",
      kind: "task",
      task: 9401,
      title: "Who should do the studio fit-out?",
      who: "scout",
      state: "needs_you",
      need: "choose",
      ask: "Who should do the studio fit-out?",
      options: ["Northstar Build", "Maple Ridge"],
      asked: at(8),
    },
  ];

  const approvals: Approval[] = [
    {
      id: 9502,
      agent: "scout",
      agentName: "Scout",
      kind: "payment",
      target: "delta",
      summary: "Delta, Seattle \u2192 Toronto \u00b7 Thu, March 11",
      text: "Visa ending 4417. You\u2019re charged only after you hold.",
      payloadHash: "w1-fare-hold",
      approver: "owner",
      amountCents: 24_800,
      amountCurrency: "USD",
      task: 9402,
      state: "pending",
      createdAt: at(10),
      expiresAt: tonight(now),
    },
    {
      id: 9503,
      agent: "main",
      agentName: "OpenSecond",
      kind: "send",
      target: "gmail:Maya Patel",
      summary: "Send this to Maya Patel?",
      text: "Hi Maya, does Thursday at 10 work for the roadmap review? I\u2019ll bring the deck.",
      payloadHash: "w1-note-maya",
      approver: "owner",
      task: 9403,
      state: "pending",
      createdAt: at(14),
    },
  ];

  return { issues, working, approvals };
}
