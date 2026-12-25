// Whether a client and the server it talks to work together, and what that server can do: the client's half of
// `crates/opensecond-api/src/compat.rs`. The versions change only on a break; a capability is asked for by name.

/** The contract version this client was built for. */
export const CLIENT_API_VERSION = 1;

/** The lowest contract version this client still reads. Raise it only when support for older servers is dropped. */
export const MIN_SERVER_API_VERSION = 1;

/** The version a server from before the handshake has: it doesn't state one. */
const UNSTATED_API_VERSION = 1;

/** All capabilities clients ask about by name. */
export type ServerFeature =
  | "scope_rosters"
  | "intake_privacy"
  | "browser_handback_unclaimed"
  | "agent_brain_roles"
  | "live_activities"
  | "cloud_vm"
  | "live_screen"
  | "canonical_threads";

/** Alias for the full shared server capability union. */
export type Feature = ServerFeature;

/** What the server says of itself in the state (`GET /api/state`); an older server says none of it. */
export interface ServerHandshake {
  /** The contract version the server speaks. */
  apiVersion?: number | null;
  /** The lowest contract version it still serves a client of. */
  minApiVersion?: number | null;
  /** Its capabilities by name; names this client doesn't know are skipped. */
  features?: string[] | null;
}

export type Compatibility = "ok" | "client_too_old" | "server_too_old";

const versionOf = (stated: number | null | undefined): number =>
  typeof stated === "number" && Number.isInteger(stated) && stated > 0 ? stated : UNSTATED_API_VERSION;

/**
 * Whether the client and the server work together. Only a crossed floor says they don't: a server that is merely newer or
 * older is fine, and so is one that states nothing (version 1).
 */
export function checkCompatibility(
  server: ServerHandshake | null | undefined,
  client: { apiVersion: number; minServerApiVersion: number } = {
    apiVersion: CLIENT_API_VERSION,
    minServerApiVersion: MIN_SERVER_API_VERSION,
  },
): Compatibility {
  if (client.apiVersion < versionOf(server?.minApiVersion)) return "client_too_old";
  if (versionOf(server?.apiVersion) < client.minServerApiVersion) return "server_too_old";
  return "ok";
}

/** Whether the server says it has `feature`; an older one that names none has none. */
export function hasFeature<F extends string = Feature>(server: ServerHandshake | null | undefined, feature: F): boolean {
  return server?.features?.includes(feature) ?? false;
}
