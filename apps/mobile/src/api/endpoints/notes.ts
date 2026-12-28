import { createNotesClient } from "@opensecond/client-api/endpoints/notes";
import type { OpenSecondHttp } from "../http";

export function noteEndpoints(http: OpenSecondHttp) {
  return createNotesClient(http);
}
