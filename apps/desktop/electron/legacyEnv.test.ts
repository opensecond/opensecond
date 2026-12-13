// @vitest-environment node
import { describe, expect, it } from "vitest";
import { adoptLegacyEnv, legacyEnvWarning } from "./legacyEnv.ts";

describe("adoptLegacyEnv", () => {
  it("reads an EMBERHUT_* variable set alone under its OPENSECOND_* name and keeps the old one", () => {
    const env: Record<string, string | undefined> = { EMBERHUT_SERVER_BIN: "/opt/emberhut-server", PATH: "/usr/bin" };
    expect(adoptLegacyEnv(env)).toEqual([{ legacy: "EMBERHUT_SERVER_BIN", current: "OPENSECOND_SERVER_BIN" }]);
    expect(env.OPENSECOND_SERVER_BIN).toBe("/opt/emberhut-server");
    expect(env.EMBERHUT_SERVER_BIN).toBe("/opt/emberhut-server");
  });

  it("lets the new name win, even when it is empty", () => {
    const env: Record<string, string | undefined> = {
      EMBERHUT_HUT_SERVICE: "none",
      OPENSECOND_HUT_SERVICE: "",
      EMBERHUT_LITE_URL: "https://old.example",
      OPENSECOND_LITE_URL: "https://new.example",
    };
    expect(adoptLegacyEnv(env)).toEqual([]);
    expect(env.OPENSECOND_HUT_SERVICE).toBe("");
    expect(env.OPENSECOND_LITE_URL).toBe("https://new.example");
  });

  it("only looks at the prefix", () => {
    const env: Record<string, string | undefined> = { EMBERHUT_: "x", VITE_EMBERHUT_LITE_URL: "y", emberhut_log: "z" };
    expect(adoptLegacyEnv(env)).toEqual([]);
    expect(Object.keys(env).sort()).toEqual(["EMBERHUT_", "VITE_EMBERHUT_LITE_URL", "emberhut_log"]);
  });

  it("warns once, naming each variable in order", () => {
    const adopted = adoptLegacyEnv({ EMBERHUT_RUNNER_BIN: "/r", EMBERHUT_AGENT_COMMAND: "claude" });
    expect(legacyEnvWarning(adopted)).toMatch(
      /EMBERHUT_AGENT_COMMAND -> OPENSECOND_AGENT_COMMAND, EMBERHUT_RUNNER_BIN -> OPENSECOND_RUNNER_BIN$/,
    );
    expect(legacyEnvWarning([])).toBeNull();
  });
});
