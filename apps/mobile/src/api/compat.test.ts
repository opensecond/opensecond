import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { CLIENT_API_VERSION, MIN_SERVER_API_VERSION, checkCompatibility, hasFeature, type Feature, type ServerHandshake } from "./compat";

const fixture = (name: string) =>
  JSON.parse(readFileSync(new URL(`../../../../crates/opensecond-api/tests/fixtures/${name}`, import.meta.url), "utf8")) as ServerHandshake;
/** The contract's own examples: today's server, and one from before the handshake. */
const today = fixture("state.json");
const older = fixture("state_older.json");

describe("checkCompatibility", () => {
  it("works with today's server and with one that states nothing", () => {
    expect(checkCompatibility(today)).toBe("ok");
    expect(older).not.toHaveProperty("apiVersion");
    expect(checkCompatibility(older)).toBe("ok");
    for (const nothing of [undefined, null, {}, { apiVersion: null, minApiVersion: null, features: null }]) {
      expect(checkCompatibility(nothing)).toBe("ok");
    }
  });

  it("minds only a crossed floor, not a newer or older version", () => {
    const client = { apiVersion: 3, minServerApiVersion: 2 };
    expect(checkCompatibility({ apiVersion: 9, minApiVersion: 3 }, client)).toBe("ok");
    expect(checkCompatibility({ apiVersion: 2, minApiVersion: 1 }, client)).toBe("ok");
    expect(checkCompatibility({ apiVersion: 9, minApiVersion: 4 }, client)).toBe("client_too_old");
    expect(checkCompatibility({ apiVersion: 1, minApiVersion: 1 }, client)).toBe("server_too_old");
  });

  it("reads a server that states nothing as version 1", () => {
    expect(checkCompatibility(older, { apiVersion: 2, minServerApiVersion: 2 })).toBe("server_too_old");
    expect(checkCompatibility(older, { apiVersion: 1, minServerApiVersion: 1 })).toBe("ok");
  });

  it("reads a malformed version as unstated", () => {
    const odd = { apiVersion: "2", minApiVersion: 1.5 } as unknown as ServerHandshake;
    expect(checkCompatibility(odd)).toBe("ok");
  });

  it("was built for the contract as it is, and reads servers no newer than itself", () => {
    expect(CLIENT_API_VERSION).toBe(today.apiVersion);
    expect(MIN_SERVER_API_VERSION).toBeLessThanOrEqual(CLIENT_API_VERSION);
  });
});

describe("hasFeature", () => {
  it("knows each feature by the name the server gives it", () => {
    const asked: Record<Feature, true> = {
      scope_rosters: true,
      intake_privacy: true,
      browser_handback_unclaimed: true,
      agent_brain_roles: true,
      live_activities: true,
      cloud_vm: true,
      live_screen: true,
      canonical_threads: true,
    };
    for (const feature of Object.keys(asked) as Feature[]) expect(hasFeature(today, feature), feature).toBe(true);
  });

  it("finds none on a server that names none, whatever its version", () => {
    for (const server of [older, undefined, null, {}, { features: null }, { apiVersion: 9, features: [] }, { features: ["other"] }]) {
      expect(hasFeature(server, "scope_rosters")).toBe(false);
    }
  });
});
