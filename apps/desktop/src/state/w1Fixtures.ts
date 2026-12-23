import type { AgentRow, ChatMsg, OpenSecondState, RoomRow, SpaceView } from "@/api/types.ts";
import { w1AppsState } from "./w1Fixtures.apps.ts";
import { w1ContextState } from "./w1Fixtures.context.ts";
import { w1NeedsState } from "./w1Fixtures.needs.ts";

/**
 * `?demo=1` (and `?demo=w1`, or a `w1-…` variant that opens one screen): the desktop as the approved W1 frames draw it. Alex's Personal space with the Lead
 * (OpenSecond), four teammates (Coder, Scout, Everyday, Guard), two channels and a chat with Maya Patel; Calico and
 * Northstar as the other Spaces. Times are relative to now, so the sidebar always reads "12m", "20m", "1h".
 */
export function isW1Demo(mode: string | null | undefined): boolean {
  const m = mode?.trim().toLowerCase();
  return m === "1" || m === "w1" || m === "true" || Boolean(m?.startsWith("w1-"));
}

/** The W1 demo greets by the look it opens in: Morning in the light, Evening in the dark. */
export function w1Evening(): boolean {
  if (typeof window === "undefined") return false;
  const theme = new URLSearchParams(window.location.search).get("theme");
  if (theme === "dark" || theme === "light") return theme === "dark";
  return typeof window.matchMedia === "function" && window.matchMedia("(prefers-color-scheme: dark)").matches;
}

/** Who the demo greets. */
export const W1_OWNER_NAME = "Alex";

const MIN = 60_000;
const ago = (now: number, minutes: number) => new Date(now - minutes * MIN).toISOString();

/** The Spaces on the pill switcher: Personal, then Calico and Northstar. */
export function w1Spaces(): SpaceView[] {
  const at = "2026-11-02T15:00:00Z";
  return [
    { id: 1, name: "Personal", kind: "personal", personal: true, createdAt: at, description: "Home, family and the everyday" },
    { id: 2, name: "Calico", kind: "team", personal: false, createdAt: at, description: "Work, the product team" },
    { id: 3, name: "Northstar", kind: "client", personal: false, createdAt: at, description: "Client work with Maya Patel" },
  ];
}

export const W1_AGENTS: readonly AgentRow[] = [
  { id: "coder", name: "Coder", principal: "Alex", room: 11, enabled: true, pendingApprovals: 0 },
  { id: "scout", name: "Scout", principal: "Alex", room: 12, enabled: true, pendingApprovals: 1 },
  { id: "everyday", name: "Everyday", principal: "Alex", room: 13, enabled: true, pendingApprovals: 0 },
  { id: "guard", name: "Guard", principal: "Alex", room: 14, enabled: true, pendingApprovals: 0 },
];

export function w1Rooms(now = Date.now()): RoomRow[] {
  const base = { unread: 0, needs: 0, busy: false, active: true, space: 1 } as const;
  return [
    { ...base, id: 1, name: "OpenSecond", needs: 1, ask: "Send this to Maya Patel?", lastAt: ago(now, 1), visibility: "private" },
    {
      ...base,
      id: 2,
      name: "Team Updates",
      project: 20,
      kind: "ongoing",
      visibility: "public",
      last: "Everyday: rent is ready to go",
      lastAt: ago(now, 12),
      agents: [
        { agent: "coder", name: "Coder", mode: "active", lanePolicy: "per_channel", role: "member" },
        { agent: "scout", name: "Scout", mode: "active", lanePolicy: "per_channel", role: "member" },
        { agent: "everyday", name: "Everyday", mode: "active", lanePolicy: "per_channel", role: "member" },
      ],
    },
    { ...base, id: 11, name: "Coder", busy: true, doing: "Billing PR #419 · 4 of 5 done", lastAt: ago(now, 14) },
    { ...base, id: 12, name: "Scout", needs: 1, ask: "Studio crew? · Delta $248?", lastAt: ago(now, 16) },
    { ...base, id: 13, name: "Everyday", last: "3 replies drafted for you", lastAt: ago(now, 20) },
    { ...base, id: 14, name: "Guard", last: "All quiet today", lastAt: ago(now, 60) },
    {
      ...base,
      id: 5,
      name: "Home & Reno",
      project: 21,
      kind: "ongoing",
      visibility: "private",
      last: "Studio fit-out, Toronto",
      lastAt: ago(now, 120),
      agents: [
        { agent: "main", mode: "active", lanePolicy: "per_channel", role: "member" },
        { agent: "scout", name: "Scout", mode: "active", lanePolicy: "per_channel", role: "member" },
      ],
    },
    {
      ...base,
      id: 6,
      name: "Maya Patel",
      project: 22,
      kind: "ongoing",
      visibility: "private",
      last: "Roadmap deck looks great",
      lastAt: ago(now, 180),
      externalConnections: [
        { id: 1, room: 6, address: "maya@northstar.example.com", name: "Maya Patel", role: "member", createdAt: "2026-12-02T08:00:00Z" },
      ],
    },
    // Calico and Northstar each keep a channel of their own.
    {
      ...base,
      id: 30,
      name: "Product",
      space: 2,
      project: 30,
      kind: "ongoing",
      visibility: "public",
      last: "Spec review at 2",
      lastAt: ago(now, 45),
    },
    {
      ...base,
      id: 40,
      name: "Roadmap",
      space: 3,
      project: 40,
      kind: "ongoing",
      visibility: "private",
      last: "Q1 deck shared",
      lastAt: ago(now, 90),
    },
  ];
}

/** The Lead's chat in W1.1: the ask, two working threads, then the account question. */
export function w1LeadChat(evening: boolean): ChatMsg[] {
  const t = (m: string, e: string) => (evening ? e : m);
  return [
    {
      id: 9101,
      mine: true,
      time: t("9:13 AM", "6:57 PM"),
      at: t("2026-12-03T09:13:00Z", "2026-12-03T18:57:00Z"),
      text: "Can you get the billing fix ready to ship, and ask Maya if Thursday works for the roadmap review?",
    },
    {
      id: 9102,
      mine: false,
      time: t("9:14 AM", "6:58 PM"),
      at: t("2026-12-03T09:14:00Z", "2026-12-03T18:58:00Z"),
      text: "On it. Coder has the billing fix and is on the last test run. I also had Scout compare the two studio quotes while you were out.",
      threads: [
        { room: 11, task: 419, key: "", title: "Billing PR", status: "working", planDone: 4, planTotal: 5, replies: 0 },
        { room: 12, task: 0, key: "", title: "Studio quotes", status: "waiting", live: "2 ready", replies: 2 },
      ],
    },
    {
      id: 9103,
      mine: false,
      time: t("9:16 AM", "7:02 PM"),
      at: t("2026-12-03T09:16:00Z", "2026-12-03T19:02:00Z"),
      text: "The note to Maya is written. You email them from two accounts. Which one should I use?",
      blocks: [
        {
          kind: "account_picker",
          payload: {
            requestId: "w1-gmail-maya",
            connector: "gmail",
            connectorLabel: "Gmail",
            question: "Send from which account?",
            summary: "To Maya Patel · \u201cDoes Thursday work for the roadmap review?\u201d",
            actionVerb: "Yes, send from",
            previewLabel: "Show the email",
            previewBody:
              "Subject: Roadmap review\n\nHi Maya,\n\nDoes Thursday at 10 work for the roadmap review? I'll bring the deck.\n\nThanks,\nAlex",
            projectKey: "northstar",
            projectLabel: "Maya",
            options: [
              {
                connectionId: "gmail:northstar",
                label: "Northstar",
                account: "alex@northstar.example.com",
                reason: "Your last 2 emails to Maya",
                recommended: true,
              },
              {
                connectionId: "gmail:personal",
                label: "Personal",
                account: "alex@example.com",
                reason: "One email, last spring",
                recommended: false,
              },
            ],
          },
        },
      ],
    },
  ];
}

function w1ChatFor(roomId: number, evening: boolean): ChatMsg[] {
  if (roomId === 1) return w1LeadChat(evening);
  return [];
}

/** Every W1 room's messages, so opening a room in the demo never shows another demo's chat. */
export function w1MessagesByRoom(evening = w1Evening()): Record<number, ChatMsg[]> {
  return Object.fromEntries(w1Rooms().map((r) => [r.id, w1ChatFor(r.id, evening)]));
}

/** The whole preview state for the W1 demo. */
export function buildW1PreviewState(roomId: number, base: OpenSecondState, evening = false): OpenSecondState {
  const now = Date.now();
  const rooms = w1Rooms(now);
  return {
    ...base,
    busy: false,
    live: null,
    room: roomId,
    rooms,
    starred: [],
    externalConnections: rooms.flatMap((r) => r.externalConnections ?? []),
    chat: w1ChatFor(roomId, evening),
    earlier: false,
    pinned: [],
    queued: [],
    showContextIndicator: false,
    emberName: { name: "OpenSecond", custom: false, at: null },
    agents: W1_AGENTS.map((a) => ({ ...a })),
    needs: { total: 3, tasks: 1, sessions: 0, approvals: 2, later: 0 },
    issues: [],
    sessions: [],
    ...w1NeedsState(now),
    ...w1AppsState(now),
    ...w1ContextState(now),
  };
}
