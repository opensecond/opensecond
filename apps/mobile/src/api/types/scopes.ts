import type { Instant } from "./common";

/** A Channel's reach: `public` (`#`, every Space member can see and join it) or `private` (only its members see it). */
export type ScopeVisibility = "public" | "private";

/** `ongoing` (a Channel), `direct` (a 1:1 private Agent DM), or `bounded` (a Thread or a Task). */
export type ScopeKind = "ongoing" | "direct" | "bounded";

/** When an Agent in a Scope answers: every message, when relevant (smart/listen), or only when `@mention`ed. */
export type AgentMode = "active" | "listen" | "mention";

/** An Agent's session in a Scope: its own per Channel, or one shared across the Space's public Channels. */
export type LanePolicy = "per_channel" | "per_agent";

/** One Agent in a Scope's roster. */
export interface ScopeAgent {
  /** The Agent's id (`main` for the owner's assistant). */
  agent: string;
  /** Its name, as the apps show it. */
  name?: string | null;
  mode: AgentMode;
  lanePolicy: LanePolicy | string;
  /** `member`, or `thread_guest` (in this one Thread or Task only). */
  role: string;
}

/** A person from outside a Space, let into one of its Scopes. */
export interface ExternalConnection {
  id: number;
  /** The Scope they are in. */
  room: number;
  /** How to reach them (an address or a handle). */
  address: string;
  name?: string | null;
  /** `member` (of a Channel) or `thread_guest` (of one Thread or Task). */
  role: string;
  createdAt: Instant;
}

/** A room as a Scope (`GET /api/rooms/{id}/scope`, and every Scope route's answer). */
export interface ScopeView {
  room: number;
  name: string;
  /** Its Space (`1`: the Personal Space). */
  space: number;
  visibility: ScopeVisibility;
  kind: ScopeKind;
  task?: number | null;
  parent?: number | null;
  starred: boolean;
  agents: ScopeAgent[];
  externalConnections: ExternalConnection[];
}

/** One Agent to put in a roster, with its mode. */
export interface RosterAgent {
  agent: string;
  /** `active` when left out. */
  mode?: AgentMode;
  /** `per_channel` when left out. */
  lanePolicy?: LanePolicy;
}

/** `POST /api/channels`: a new Channel. */
export interface NewChannel {
  name: string;
  /** Private when left out (the Personal Space's default). */
  visibility?: ScopeVisibility;
  /** The owner's assistant (`active`) when empty. */
  agents: RosterAgent[];
}

/** `PUT /api/rooms/{id}/agents`: the whole roster, replacing the one there. */
export interface RosterChange {
  agents: RosterAgent[];
  visibility?: ScopeVisibility;
}

/** `POST /api/rooms/{id}/external`: let someone from outside the Space in. */
export interface NewExternalConnection {
  address: string;
  name?: string;
  /** `thread_guest` (the default, for a Thread or a Task) or `member` (of a Channel). */
  role?: "thread_guest" | "member";
}

/** What changed on a room in a live `rooms` SSE event. */
export type RoomsChangeKind = "created" | "updated" | "archived" | "restored" | "deleted" | (string & {});

/** Payload emitted on `event: rooms` (`GET /api/live`). */
export interface RoomsEvent {
  room: number;
  kind: RoomsChangeKind;
  name: string;
  project?: number | null;
  archived?: boolean;
  at: Instant;
}
