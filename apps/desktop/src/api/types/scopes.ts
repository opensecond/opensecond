import type { Instant } from "./common.ts";

/**
 * Channels, Threads and Tasks as Scopes (ADR 0045). Every field these add to a room is optional: a server one phase behind
 * sends none of them, and the apps then show its rooms as private Channels with no roster.
 */

/** `#` (every Space member can see it) or `🔒` (only its members know it exists). */
export type ChannelVisibility = "public" | "private";

/** `ongoing`: a Channel. `direct`: a 1:1 private Agent DM. `bounded`: a Thread or a Task. */
export type ScopeKind = "ongoing" | "direct" | "bounded";

/** When an Agent in a roster answers: every message, when relevant (smart/listen), or only when `@mention`ed. */
export type AgentMode = "active" | "listen" | "mention";

/** `per_channel`: its own session here. `per_agent`: one session across the Space's public Channels. */
export type LanePolicy = "per_channel" | "per_agent";

/** `member` of the Scope, or `thread_guest` in this one Thread or Task only. */
export type ScopeRole = "member" | "thread_guest";

/** Security boundary classification of a persistent Agent. */
export type AgentPrincipalKind = "internal_specialist" | "external_principal" | (string & {});

/** Relation of an Agent to a queried Space. */
export type AgentSpaceRelation = "home" | "guest" | (string & {});

/** One Agent in a Scope's roster. */
export interface ScopeAgent {
  /** The Agent's id (`main` for the owner's assistant). */
  agent: string;
  name?: string | null;
  mode: AgentMode;
  /** A `LanePolicy`; a newer server may send others. */
  lanePolicy: string;
  /** A `ScopeRole`; a newer server may send others. */
  role: string;
  /** Owning Space id (`1` for the Personal Space). */
  homeSpace?: number | null;
  /** Principal classification (`internal_specialist` or `external_principal`). */
  principalKind?: AgentPrincipalKind | null;
}

/** A person from outside a Space, let into one of its Scopes. */
export interface ExternalConnection {
  id: number;
  room: number;
  address: string;
  name?: string | null;
  /** A `ScopeRole`; a newer server may send others. */
  role: string;
  createdAt: Instant;
}

/** `GET /api/rooms/{id}/scope` and the answer of every Scope change. */
export interface ScopeView {
  room: number;
  name: string;
  space: number;
  visibility: ChannelVisibility;
  kind: ScopeKind;
  task?: number | null;
  parent?: number | null;
  starred: boolean;
  agents: ScopeAgent[];
  externalConnections: ExternalConnection[];
}

/** One Agent to put in a roster. */
export interface RosterAgent {
  agent: string;
  /** `active` when left out. */
  mode?: AgentMode;
  /** `per_channel` when left out. */
  lanePolicy?: LanePolicy;
  /** `member` (default) or `thread_guest` (for bounded Threads and Tasks only). */
  role?: ScopeRole;
}

/** `POST /api/rooms/{id}/guests`: invite an Agent into a bounded Thread or Task as an isolated `thread_guest`. */
export interface NewThreadGuest {
  agent: string;
  /** `mention` when left out. */
  mode?: AgentMode;
}

/** `POST /api/channels`. */
export interface NewChannel {
  name: string;
  /** Owning Space id (`1` for Personal Space when left out). */
  spaceId?: number | null;
  /** Private when left out. */
  visibility?: ChannelVisibility;
  /** The owner's assistant (`active`) when empty. */
  agents: RosterAgent[];
}

/** `PUT /api/rooms/{id}/agents`: the whole roster, replacing the one there. */
export interface RosterChange {
  agents: RosterAgent[];
  visibility?: ChannelVisibility;
}

/** `POST /api/rooms/{id}/external`. */
export interface NewExternalConnection {
  address: string;
  name?: string;
  /** `thread_guest` (the default) or `member`. */
  role?: ScopeRole;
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
