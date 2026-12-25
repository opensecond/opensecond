import type { AuthSession } from "./auth";
import type { OpenFileSliceSource } from "./chunkedUpload";
import type { Fetch, UploadFile } from "./fetch";
import { OpenSecondHttp } from "./http";
import type { ServerAddress, Slot } from "./server";

/** One server's place on this phone: its address and its session. */
export interface ServerPlace {
  address: ServerAddress;
  auth: AuthSession;
}

export interface ServerHttpOptions {
  places: Record<Slot, ServerPlace>;
  /** The server requests go to now. */
  using: () => Slot;
  fetch: Fetch;
  uploadFile?: UploadFile;
  openFileSlice?: OpenFileSliceSource;
}

/** The reserved .invalid name: a request before any server was kept fails at once. */
const nowhere = "http://server.invalid";

/**
 * The HTTP clients: `inUse` sends to whichever server `using` names at each request (its address and its session),
 * and `own` to one server whatever is in use (to revoke this phone's device there).
 */
export function createServerHttp({ places, using, fetch, uploadFile, openFileSlice }: ServerHttpOptions) {
  const place = () => places[using()];
  const inUse = new OpenSecondHttp({
    baseUrl: () => place().address.url ?? nowhere,
    fetch,
    auth: {
      accessToken: () => place().auth.accessToken(),
      currentAccess: () => place().auth.currentAccess(),
      noteResponse: (status, body) => place().auth.noteResponse(status, body),
    },
    uploadFile,
    openFileSlice,
  });
  const own = (slot: Slot) =>
    new OpenSecondHttp({
      baseUrl: () => places[slot].address.url ?? nowhere,
      fetch,
      auth: places[slot].auth,
      uploadFile,
      openFileSlice,
    });
  return { inUse, own: { server: own("server"), fallback: own("fallback") } };
}
