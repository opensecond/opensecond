import { createSpacesClient } from "@opensecond/client-api/endpoints/spaces";
import { ApiError } from "../errors";
import type { OpenSecondHttp } from "../http";
import type {
  CatalogPage,
  ConnectionPatch,
  ConnectionsPage,
  ConnectionView,
  ImportedTeammate,
  InboundMemoryConfig,
  PrivacyIntake,
  SpaceComputeView,
  SpacesPage,
  SpaceView,
  SpaceWrite,
  TeammateImport,
} from "../types";

/** A route this server doesn't have yet: a 404 with no reason of its own, or a 405. */
export function isMissingRoute(error: unknown): boolean {
  return error instanceof ApiError && (error.status === 405 || (error.status === 404 && /^HTTP 404$|^not found$/i.test(error.message)));
}

/** The answer, or `null` when the server is one version behind and has no such route (the screen says so in words). */
async function orMissing<T>(request: Promise<T>): Promise<T | null> {
  try {
    return await request;
  } catch (error) {
    if (isMissingRoute(error)) return null;
    throw error;
  }
}

/** What a server one version behind says to a teammate link. */
export const IMPORT_UNSUPPORTED =
  "This server can't add shared teammates yet. Update OpenSecond on your computer, then open the link again.";

/** What a server one version behind says when creating a Space is unsupported. */
export const SPACES_CREATE_UNSUPPORTED = "This server can't create Spaces yet. Update OpenSecond on your computer to add Spaces.";

/** Spaces, the apps connected in them, what stays on your computer, and shared teammates. */
export function spaceEndpoints(http: OpenSecondHttp) {
  const spaces = createSpacesClient(http);
  return {
    /** GET /api/spaces: every Space, the Personal Space first; null from a server without Spaces. */
    list(signal?: AbortSignal): Promise<SpacesPage | null> {
      return orMissing(spaces.list(signal));
    },
    /** POST /api/spaces: creates a new shared Space. */
    async create(write: SpaceWrite): Promise<SpaceView> {
      try {
        return await spaces.create(write);
      } catch (error) {
        if (isMissingRoute(error)) throw new ApiError((error as ApiError).status, SPACES_CREATE_UNSUPPORTED, (error as ApiError).body);
        throw error;
      }
    },
    /** PATCH /api/spaces/{id}: updates a Space's fields; empty string clears optional ones. */
    patch: spaces.patch,
    /** DELETE /api/spaces/{id}: deletes a Space and its bindings. */
    delete: spaces.delete,
    /** GET /api/connections: every app account (with `space`, only those usable there); null from an older server. */
    connections(query: { space?: number; kind?: string } = {}, signal?: AbortSignal): Promise<ConnectionsPage | null> {
      const params: Record<string, string> = {};
      if (query.space !== undefined) params.space = String(query.space);
      if (query.kind !== undefined) params.kind = query.kind;
      return orMissing(http.get<ConnectionsPage>("/api/connections", params, { signal }));
    },
    /** GET /api/connections/catalog: everything you can connect, added or not; null from an older server. */
    catalog(signal?: AbortSignal): Promise<CatalogPage | null> {
      return orMissing(http.get<CatalogPage>("/api/connections/catalog", undefined, { signal }));
    },
    /** GET /api/privacy/intake: whether what comes in from your apps stays on your computer; null from an older server. */
    privacyIntake(signal?: AbortSignal): Promise<PrivacyIntake | null> {
      return orMissing(http.get<PrivacyIntake>("/api/privacy/intake", undefined, { signal }));
    },
    /** PUT /api/privacy/intake: turns Local only on or off; the answer is how it stands after. */
    setPrivacyIntake(intake: PrivacyIntake): Promise<PrivacyIntake> {
      return http.put<PrivacyIntake>("/api/privacy/intake", intake);
    },
    /** GET /api/connections/inbound/memory: external memory sharing, off until you opt in; null from an older server. */
    externalMemory(signal?: AbortSignal): Promise<InboundMemoryConfig | null> {
      return orMissing(http.get<InboundMemoryConfig>("/api/connections/inbound/memory", undefined, { signal }));
    },
    /** PUT /api/connections/inbound/memory: the switch and the Spaces opted in. */
    setExternalMemory(config: InboundMemoryConfig): Promise<InboundMemoryConfig> {
      return http.put<InboundMemoryConfig>("/api/connections/inbound/memory", config);
    },
    /** GET /api/spaces/{id}/compute: a Space's explicit and effective compute grants; null from an older server. */
    compute(spaceId: number, signal?: AbortSignal): Promise<SpaceComputeView | null> {
      return orMissing(spaces.getCompute(spaceId, signal));
    },
    /** PUT /api/spaces/{id}/compute: updates a Space's explicit compute grants and policy mappings. */
    setCompute: spaces.setCompute,
    /** PATCH /api/connections/{id}: updates a connection's label, pause state, policies, or Space bindings. */
    patchConnection(id: string, patch: ConnectionPatch): Promise<ConnectionView> {
      return http.patch<ConnectionView>(`/api/connections/${encodeURIComponent(id)}`, patch);
    },
    /** POST /api/teammates/import: a shared teammate, by its slug, joins your team. */
    async importTeammate(request: TeammateImport): Promise<ImportedTeammate> {
      try {
        return await http.post<ImportedTeammate>("/api/teammates/import", request);
      } catch (error) {
        if (isMissingRoute(error)) throw new ApiError((error as ApiError).status, IMPORT_UNSUPPORTED, (error as ApiError).body);
        throw error;
      }
    },
  };
}
