/**
 * Where it lives as the approved W8.4 frame draws it, for the browser preview (`?demo=1`): it lives on "Studio Mac" now,
 * Alex is renting a server of their own in Toronto, and the move is previewed.
 */
export const DEMO_HOME_COMPUTER = "Studio Mac";
export const DEMO_RENT_ACCOUNT = "alex@example.com";

export interface ServerTier {
  id: string;
  name: string;
  spec: string;
  /** What the rented server costs a month, when the provider says. */
  price?: string;
  recommended?: boolean;
}

export const DEMO_TIERS: readonly ServerTier[] = [
  { id: "small", name: "Small", spec: "1 CPU · 1 GB · chat and a few apps", price: "$6/mo" },
  {
    id: "standard",
    name: "Standard",
    spec: "1 CPU · 2 GB · memory, tasks, teammates and all your apps",
    price: "$12/mo",
    recommended: true,
  },
  { id: "power", name: "Power", spec: "2 CPU · 4 GB · several teammates coding at once", price: "$24/mo" },
];

export const DEMO_REGIONS: readonly { id: string; name: string }[] = [
  { id: "tor", name: "Toronto" },
  { id: "nyc", name: "New York" },
  { id: "sfo", name: "San Francisco" },
];

export interface MoveStep {
  id: string;
  label: string;
  state: "done" | "doing" | "waiting";
  detail?: string;
}

/** What moves, in order. */
export const MOVE_STEPS: readonly { id: string; label: string }[] = [
  { id: "chats", label: "Chats and threads" },
  { id: "memory", label: "Memory" },
  { id: "connections", label: "Connections" },
  { id: "keys", label: "Keys and sign-ins" },
  { id: "teammates", label: "Teammates and tasks" },
];

export const DEMO_MOVE: readonly MoveStep[] = [
  { id: "chats", label: "Chats and threads", state: "done", detail: "1,284 messages" },
  { id: "memory", label: "Memory", state: "done", detail: "212 facts · 18 rules" },
  { id: "connections", label: "Connections", state: "doing", detail: "Gmail, Calendar, Slack…" },
  { id: "keys", label: "Keys and sign-ins", state: "waiting", detail: "Waiting" },
  { id: "teammates", label: "Teammates and tasks", state: "waiting", detail: "Waiting" },
];

export const DEMO_MOVE_PROGRESS = 0.48;
