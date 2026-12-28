import { createSettingsClient } from "@opensecond/client-api/endpoints/settings";
import type { OpenSecondHttp } from "../http";
import type { EnvironmentsPage, FactsPage } from "../types";

export function settingsEndpoints(http: OpenSecondHttp) {
  const client = createSettingsClient(http);
  return {
    /** GET /api/settings/builtin-ai: how the built-in services (Focus, Memory, Guided Setup) run, and what runs now. */
    builtinAi: client.getBuiltinAi,
    /** PUT /api/settings/builtin-ai: a new choice; a key sent is saved, never sent back. */
    setBuiltinAi: client.setBuiltinAi,
    /** POST /api/settings/builtin-ai/test: reads a sample message with `update` unsaved, or with what is saved. */
    testBuiltinAi: client.testBuiltinAi,
    /** POST /api/settings: answers the whole state of `change.room` (or Main). */
    apply: client.apply,
    facts(): Promise<FactsPage> {
      return client.getFacts();
    },
    switches: client.getSwitches,
    setSwitch: client.setSwitch,
    environments: client.getEnvironments,
    checkEnvironment(id: string, kind: string): Promise<EnvironmentsPage> {
      return client.checkEnvironment({ id, kind });
    },
    /** Every account's use checked now (at most once in 2 minutes on the server); the state brings the numbers. */
    checkUsage: client.checkUsage,
  };
}
