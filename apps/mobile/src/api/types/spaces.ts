/** One Space (`GET /api/spaces`): the Personal Space (id 1, always there) and the shared ones. */
export interface SpaceView {
  id: number;
  name: string;
  /** `personal`, `shared` or `agent`. */
  kind: string;
  personal: boolean;
  slug?: string | null;
  description?: string | null;
  /** Its colour, `#rrggbb`. */
  accent?: string | null;
  /** Its home Channel's room. */
  home?: number | null;
}

export interface SpacesPage {
  spaces: SpaceView[];
}

/** What a connection is: an outside app, an MCP server, an AI account, or one of your devices. */
export type ConnectionKind = "app" | "mcp" | "ai" | "device";

/** A connection's state: working, waiting on you (an expired sign-in), read-only, paused, or a device asleep. */
export type ConnectionState = "connected" | "needs_you" | "read_only" | "paused" | "asleep";

/** One connection (`GET /api/connections`): an app account, signed in as someone, usable from some Spaces. */
export interface ConnectionView {
  /** `slack:acme`, `github`, `chrome:3`. */
  id: string;
  kind: ConnectionKind;
  /** The connector behind it (`github`, `slack`, `gmail`): accounts of one app share it. */
  connector: string;
  label: string;
  /** The account it is signed in as. */
  account?: string | null;
  /** The Spaces it is usable from. */
  spaces: number[];
  /** Bound to every Space there is. */
  allSpaces?: boolean;
  state: ConnectionState;
  /** `connected`, `expired`, `needs_setup` or `unknown`. */
  auth: string;
  /** Actions it took in the last 7 days. */
  actionsThisWeek?: number;
}

export interface ConnectionsPage {
  connections: ConnectionView[];
}

/** One thing you can connect (`GET /api/connections/catalog`): an app, an MCP server, an AI account or a device. */
export interface CatalogEntry {
  /** `gmail`, `linear`, `claude`. */
  id: string;
  title: string;
  /** What it does, in a sentence. */
  description: string;
  kind: ConnectionKind;
  /** Its category's id (`mail_calendar`). */
  category: string;
  /** Words it is found by. */
  tags?: string[];
  /** It has a connection usable from the Space asked for. */
  connected: boolean;
  /** Those connections' ids. */
  connectionIds: string[];
}

export interface CatalogCategory {
  id: string;
  label: string;
  count: number;
}

/** Everything you can connect, by category, in the order Browse shows it. */
export interface CatalogPage {
  categories: CatalogCategory[];
  entries: CatalogEntry[];
}

/**
 * Local only (`GET` / `PUT /api/privacy/intake`): with it on, what comes in from your apps is read and routed on your
 * own computer, never by a hosted model.
 */
export interface PrivacyIntake {
  localOnly: boolean;
}

/** External memory (`GET` / `PUT /api/connections/inbound/memory`): off, and no Spaces in it, until you opt in. */
export interface InboundMemoryConfig {
  externalMemoryEnabled: boolean;
  allowedSpaces: number[];
}

/** `POST /api/teammates/import`: a shared teammate, by its slug, joins your team. */
export interface TeammateImport {
  slug: string;
}

/** The teammate that joined: its agent's id and name, and its room when it has one. */
export interface ImportedTeammate {
  id: string;
  name: string;
  room?: number | null;
}
