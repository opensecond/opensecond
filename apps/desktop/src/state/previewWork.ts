import type { TaskArtifact } from "@/api/types.ts";
import type { Issue, PlanStep, TaskPage } from "@/api/types.ts";

/** A local ISO day some days from a base day (local calendar, like the Tasks page's "today"). */
function localDay(offset: number, base: Date): string {
  const d = new Date(base.getFullYear(), base.getMonth(), base.getDate() + offset, 12);
  const mm = String(d.getMonth() + 1).padStart(2, "0");
  const dd = String(d.getDate()).padStart(2, "0");
  return `${d.getFullYear()}-${mm}-${dd}`;
}

function personal(id: number, title: string, extra: Partial<Issue>, base: Date): Issue {
  return {
    id,
    key: `E-${id}`,
    title,
    owner: "owner",
    status: "todo",
    section: "not_started",
    priority: 2,
    today: false,
    updated: new Date(base.getTime() - (id % 17) * 3_600_000).toISOString(),
    ...extra,
  };
}

/** Preview Mode's own list: a realistic spread over Today, Upcoming, Anytime and Done, dated from today. */
export function previewPersonalTasks(base = new Date()): Issue[] {
  const day = (n: number) => localDay(n, base);
  const at = (hoursAgo: number) => new Date(base.getTime() - hoursAgo * 3_600_000).toISOString();
  return [
    personal(
      310,
      "Renew the developer membership before it lapses",
      { pid: 13, project: "Release Pipeline", size: "S", deadline: day(-1), priority: 1 },
      base,
    ),
    personal(
      311,
      "Review the onboarding copy before the beta invite",
      { pid: 11, project: "Design System", size: "M", deadline: day(0), priority: 1 },
      base,
    ),
    personal(312, "Reply to Maya about the launch interview", { size: "S", today: true }, base),
    personal(313, "Sketch the pricing page layout", { pid: 11, project: "Design System", size: "L", today: true }, base),
    personal(314, "Prepare the December investor update", { size: "M", deadline: day(1) }, base),
    personal(315, "Book flights for the design offsite", { size: "S", deadline: day(3) }, base),
    personal(316, "Record the desktop walkthrough video", { pid: 13, project: "Release Pipeline", size: "L", deadline: day(5) }, base),
    personal(318, "Read the local-first sync paper", { size: "M" }, base),
    personal(319, "Try the tablet layout on a real device", { pid: 10, project: "Desktop Shell", size: "M" }, base),
    personal(321, "Pick the beta tester list", { size: "S", status: "done", section: "done", doneAt: at(3) }, base),
  ];
}

/**
 * Preview Mode's assistant threads in the Design System room: one running, one waiting on you, one ready for review and
 * one not started. `idle` stops the running one, so nothing is live.
 */
export function previewAgentThreads(base = new Date(), idle = false): TaskPage[] {
  const at = (minutesAgo: number) => new Date(base.getTime() - minutesAgo * 60_000).toISOString();
  const steps = (titles: readonly string[], done: number, minutesAgo: number): PlanStep[] =>
    titles.map((title, i) => ({
      id: i + 1,
      title,
      state: i < done ? "done" : i === done ? "doing" : "todo",
      ...(i < done ? { finished: at(minutesAgo - i * 3) } : {}),
      updated: at(minutesAgo - i * 3),
    }));
  const checklist = [
    "Read the current checklist",
    "Sketch the new layout",
    "Build the checklist component",
    "Write component tests",
    "Wire it into onboarding",
    "Check both themes",
    "Open the pull request",
  ];
  const invite = ["Gather the notes", "Outline it", "Write the first draft", "Tighten to 150 words", "Check tone and links"];
  return [
    {
      id: 301,
      key: "E-301",
      title: "Ship the onboarding checklist redesign",
      owner: "assistant",
      status: idle ? "todo" : "working",
      section: idle ? "not_started" : "running",
      priority: 1,
      today: false,
      pid: 11,
      project: "Design System",
      size: "M",
      updated: at(2),
      live: idle ? { state: "todo", alarm: false } : { state: "running", alarm: false, since: at(14), doing: "Writing component tests" },
      plan: { done: 3, total: 7, current: { id: 4, title: "Write component tests", state: "doing" } },
      fullPlan: {
        steps: steps(checklist, 3, 14),
        summary: { done: 3, total: 7, current: { id: 4, title: "Write component tests", state: "doing" } },
      },
      history: [
        { at: at(16), who: "system", text: "Created by assistant" },
        { at: at(15), who: "assistant", text: "Plan set: 7 steps" },
        { at: at(14), who: "owner", text: "Keep the checklist to five items at most, and make each one skippable." },
        { at: at(12), who: "assistant", text: "Ticked: Build the checklist component" },
      ],
    },
    {
      // A run that never said it stopped, though every step is done: the page shows it ready for review, not working.
      id: 304,
      key: "E-304",
      title: "Draft the beta invite email",
      owner: "assistant",
      status: "working",
      section: "running",
      priority: 1,
      today: false,
      pid: 11,
      project: "Design System",
      size: "S",
      updated: at(6),
      live: { state: "running", alarm: false, since: at(52), doing: "Starting worker…" },
      plan: { done: 5, total: 5 },
      fullPlan: { steps: steps(invite, 5, 50), summary: { done: 5, total: 5 } },
      history: [
        { at: at(55), who: "system", text: "Created by assistant" },
        { at: at(54), who: "assistant", text: "Plan set: 5 steps" },
        { at: at(53), who: "owner", text: "Keep it under 150 words, warm, and say what testers get first." },
        { at: at(30), who: "assistant", text: "Ticked: Write the first draft" },
        { at: at(18), who: "assistant", text: "Ticked: Tighten to 150 words" },
        {
          at: at(6),
          who: "assistant",
          text: [
            "The invite is ready: 138 words, warm, and it leads with what testers get first.",
            "",
            "**Subject:** You're in — try it before anyone else",
            "",
            "> Hi {first name}, you're one of the first forty people invited to the beta. You get the new features a week early, and your notes shape what ships.",
            "",
            "- [confirm] The beta opens on Monday — is that still the date?",
            "- [confirm] Should replies go to the team inbox or to you?",
          ].join("\n"),
        },
      ],
      artifacts: [{ id: 3401, kind: "file", name: "beta-invite.md", caption: "Final draft", url: "/uploads/beta-invite.md", at: at(6) }],
    },
    {
      id: 302,
      key: "E-302",
      title: "Choose the empty-state illustration style",
      owner: "assistant",
      status: "waiting",
      section: "needs_you",
      priority: 2,
      today: false,
      pid: 11,
      project: "Design System",
      size: "S",
      updated: at(48),
      action: "Pick one of the three styles",
      plan: { done: 2, total: 4, current: { id: 3203, title: "Wait for a style pick", state: "doing" } },
    },
    {
      id: 303,
      key: "E-303",
      title: "Audit colour contrast in the light theme",
      owner: "assistant",
      status: "todo",
      section: "not_started",
      priority: 3,
      today: false,
      pid: 11,
      project: "Design System",
      size: "S",
      updated: at(180),
      plan: { done: 0, total: 4 },
    },
  ];
}

/** A sample screen for preview result rounds: a dark mock window with a sidebar, a panel and the step's name. */
function previewScreen(label: string, variant: number): string {
  const bars = Array.from(
    { length: 4 + (variant % 3) },
    (_, i) => `<rect x="300" y="${150 + i * 34}" width="${420 - ((i * 47 + variant * 31) % 180)}" height="14" rx="7" fill="#2a2a2a"/>`,
  ).join("");
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 960 600"><rect width="960" height="600" fill="#141414"/><rect width="220" height="600" fill="#0e0e0e"/>${[0, 1, 2, 3, 4, 5].map((i) => `<rect x="24" y="${60 + i * 30}" width="${120 + ((i * 23) % 50)}" height="10" rx="5" fill="#262626"/>`).join("")}<rect x="270" y="${70 + (variant % 2) * 20}" width="620" height="${330 + (variant % 3) * 30}" rx="14" fill="#1c1c1c" stroke="#2e2e2e"/><text x="300" y="120" fill="#e6e6e6" font-family="Inter, sans-serif" font-size="22" font-weight="600">${label}</text>${bars}<rect x="320" y="520" width="520" height="44" rx="14" fill="#1f1f1f" stroke="#2e2e2e"/></svg>`;
  return `data:image/svg+xml;utf8,${encodeURIComponent(svg)}`;
}

const PREVIEW_ROUNDS: { round: number; label: string; screens: string[]; hoursAgo: number }[] = [
  { round: 1, label: "First try", screens: ["Search"], hoursAgo: 72 },
  { round: 2, label: "Recall answer", screens: ["Search", "Recall answer"], hoursAgo: 48 },
  { round: 3, label: "Scopes and chips", screens: ["Search", "Scopes", "Chips"], hoursAgo: 26 },
  { round: 4, label: "Sentence search", screens: ["Search", "Sentence"], hoursAgo: 24 },
  { round: 5, label: "Plain box", screens: ["Search", "Typed", "People preview", "Recall answer"], hoursAgo: 1 },
];

export const PREVIEW_ROUND_ARTIFACTS: TaskArtifact[] = PREVIEW_ROUNDS.flatMap(({ round, label, screens, hoursAgo }) =>
  screens.map((screen, position) => {
    const url = previewScreen(screen, round * 7 + position);
    return {
      id: 9000 + round * 10 + position,
      kind: "image",
      name: `${String(position + 1).padStart(2, "0")}-${screen.toLowerCase().replace(/\s+/g, "-")}.png`,
      url,
      thumb: url,
      at: new Date(Date.now() - hoursAgo * 3_600_000 + position * 1000).toISOString(),
      round,
      roundLabel: label,
      position,
    } satisfies TaskArtifact;
  }),
);
