import { createScreenSessionClient } from "@opensecond/ext-cloud-vm/api";
import type { OpenSecondHttp } from "../http";
import type { ScreenSessionsPage } from "../types";
import { toHostHttp } from "./hostHttp";

export function liveScreenEndpoints(http: OpenSecondHttp) {
  const screen = createScreenSessionClient(toHostHttp(http));
  return {
    list(signal?: AbortSignal): Promise<ScreenSessionsPage> {
      return http.get<ScreenSessionsPage>("/api/screen/sessions", undefined, { signal });
    },
    create: screen.createScreenSession,
    signal: screen.sendScreenSignal,
    takeover: screen.takeoverScreenSession,
    handback: screen.handbackScreenSession,
    close: screen.closeScreenSession,
  };
}
