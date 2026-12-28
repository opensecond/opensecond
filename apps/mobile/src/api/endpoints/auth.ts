import { createAuthClient } from "@opensecond/client-api/endpoints/auth";
import type { OpenSecondHttp } from "../http";

export function authEndpoints(http: OpenSecondHttp) {
  const client = createAuthClient(http);
  return {
    /** Whether the server enforces sign-in, and whether this request came with a session. */
    status: client.status,
  };
}
