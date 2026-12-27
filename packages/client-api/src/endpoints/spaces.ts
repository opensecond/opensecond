// License: PolyForm-Noncommercial-1.0.0

import type { SpaceComputeView, SpaceComputeWrite, SpacePatch, SpaceView, SpaceWrite, SpacesPage } from "@opensecond/api-types";
import type { OpenSecondHttp } from "../http";

/** Structural HTTP surface required by the Spaces client helpers. */
export type SpacesHttp = Pick<OpenSecondHttp, "get" | "post" | "put" | "patch" | "delete">;

/** Route for listing or creating Spaces (`GET` / `POST /api/spaces`). */
export const SPACES_PATH = "/api/spaces";

/** Path helper for `PATCH` / `DELETE /api/spaces/{id}`. */
export function spacePath(id: number): string {
  return `${SPACES_PATH}/${encodeURIComponent(String(id))}`;
}

/** Path helper for `GET` / `PUT /api/spaces/{id}/compute`. */
export function spaceComputePath(spaceId: number): string {
  return `${spacePath(spaceId)}/compute`;
}

/** Creates a typed client facade bound to `http` covering all canonical `/api/spaces*` endpoints. */
export function createSpacesClient(http: SpacesHttp) {
  return {
    /** GET /api/spaces: every Space, the Personal Space first. */
    list: (signal?: AbortSignal): Promise<SpacesPage> => http.get<SpacesPage>(SPACES_PATH, undefined, signal ? { signal } : undefined),
    /** POST /api/spaces: creates a new shared Space. */
    create: (body: SpaceWrite): Promise<SpaceView> => http.post<SpaceView>(SPACES_PATH, body),
    /** PATCH /api/spaces/{id}: updates a Space's fields; empty string clears optional ones. */
    patch: (id: number, body: SpacePatch): Promise<SpaceView> => http.patch<SpaceView>(spacePath(id), body),
    /** DELETE /api/spaces/{id}: deletes a Space and its bindings. */
    delete: (id: number): Promise<void> => http.delete<void>(spacePath(id)),
    /** GET /api/spaces/{id}/compute: reads a Space's explicit and effective compute grants. */
    getCompute: (spaceId: number, signal?: AbortSignal): Promise<SpaceComputeView> =>
      http.get<SpaceComputeView>(spaceComputePath(spaceId), undefined, signal ? { signal } : undefined),
    /** PUT /api/spaces/{id}/compute: updates a Space's explicit compute grants and policy mappings. */
    setCompute: (spaceId: number, body: SpaceComputeWrite): Promise<SpaceComputeView> =>
      http.put<SpaceComputeView>(spaceComputePath(spaceId), body),
  };
}

export type SpacesClient = ReturnType<typeof createSpacesClient>;
