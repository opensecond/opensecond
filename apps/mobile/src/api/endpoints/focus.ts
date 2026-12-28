import { createFocusClient } from "@opensecond/ext-focus/api";
import type { OpenSecondHttp } from "../http";
import type { LiteTokenReply } from "../types";
import { toHostHttp } from "./hostHttp";

export function focusEndpoints(http: OpenSecondHttp) {
  const extFocus = createFocusClient(toHostHttp(http));
  return {
    /** GET /api/plugins/focus/config: whether Focus is on, and how it stands now. */
    config: extFocus.getConfig,
    /** PUT /api/plugins/focus/config: turns Focus on or off; the answer is how it stands after. */
    setConfig: extFocus.setConfig,
    /** PUT /api/account/lite-token: the account's sign-in token for Ember Lite, held in memory there (null: signed out). */
    putLiteToken(token: string | null): Promise<LiteTokenReply> {
      return http.put<LiteTokenReply>("/api/account/lite-token", { token });
    },
  };
}
