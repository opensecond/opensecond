import { deriveServerId as deriveServerIdCore } from "@opensecond/client-sync/serverId";
import { serverUrlFrom, slotPrefix, type Slot } from "@/api/server";

export {
  assertServerId,
  FORBIDDEN_SECRET_KEYS,
  mediaKeyHash,
  safeMirrorJson,
  serverIdHash,
  stripForbiddenSecrets,
} from "@opensecond/client-sync/serverId";

export interface DeriveServerIdInput {
  machineId?: string | null;
  serverUrl?: string | null;
  slot?: Slot | null;
}

/**
 * Derives the canonical SQLite tenant partition key (`server_id`) using the app's strict
 * server URL validator (`serverUrlFrom`) and storage slot prefixes.
 */
export function deriveServerId(input: DeriveServerIdInput): string | null {
  return deriveServerIdCore({
    ...input,
    normalizeUrl: serverUrlFrom,
    slotPrefixes: slotPrefix,
  });
}
