import { hasFeature as sharedHasFeature, type ServerFeature, type ServerHandshake } from "@opensecond/client-api/compat";

export {
  CLIENT_API_VERSION,
  MIN_SERVER_API_VERSION,
  checkCompatibility,
  type Compatibility,
  type ServerHandshake,
} from "@opensecond/client-api/compat";

/** The capabilities desktop asks about. */
export type Feature = Extract<
  ServerFeature,
  "scope_rosters" | "intake_privacy" | "browser_handback_unclaimed" | "cloud_vm" | "live_screen" | "canonical_threads"
>;

/** Whether the server says it has `feature`; an older one that names none has none. */
export function hasFeature(server: ServerHandshake | null | undefined, feature: Feature): boolean {
  return sharedHasFeature(server, feature);
}
