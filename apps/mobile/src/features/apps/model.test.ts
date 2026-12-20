import { describe, expect, it } from "vitest";
import type { ConnectionView, SpaceView } from "@/api";
import { appName, connectionStatus, groupConnections, privacyLine, withSpaceShared } from "./model";

const space = (id: number, name: string): SpaceView => ({ id, name, kind: id === 1 ? "personal" : "shared", personal: id === 1 });
const conn = (id: string, connector: string, account: string, spaces: number[], extra: Partial<ConnectionView> = {}): ConnectionView => ({
  id,
  kind: "app",
  connector,
  label: appName(connector),
  account,
  spaces,
  state: "connected",
  auth: "connected",
  ...extra,
});

const spaces = [space(1, "Personal"), space(2, "Work")];
const all = [
  conn("slack:home", "slack", "family", [1]),
  conn("slack:acme", "slack", "acme", [2]),
  conn("github", "github", "me", [], { allSpaces: true }),
  conn("notion", "notion", "old", [9]),
];

describe("the Apps screen", () => {
  it("groups accounts by Space, an all-Spaces one under each, the rest in no Space", () => {
    const sections = groupConnections(all, spaces, "space");
    expect(sections.map((s) => [s.title, s.connections.map((c) => c.id)])).toEqual([
      ["Personal", ["github", "slack:home"]],
      ["Work", ["github", "slack:acme"]],
      ["In no Space", ["notion"]],
    ]);
  });

  it("groups accounts by app, so two of one app sit together", () => {
    const sections = groupConnections(all, spaces, "app");
    expect(sections.map((s) => s.title)).toEqual(["GitHub", "Notion", "Slack"]);
    expect(sections.find((s) => s.title === "Slack")!.connections.map((c) => c.account)).toEqual(["acme", "family"]);
  });

  it("lists everything as Your apps on a server without Spaces", () => {
    expect(groupConnections(all, null, "space").map((s) => s.title)).toEqual(["Your apps"]);
  });

  it("marks an account that waits on you, in words", () => {
    expect(connectionStatus({ state: "needs_you", auth: "expired" })).toEqual({ text: "Sign in again", waits: true });
    expect(connectionStatus({ state: "connected", auth: "connected" })).toEqual({ text: "Connected", waits: false });
    expect(connectionStatus({ state: "paused", auth: "connected" }).waits).toBe(false);
  });

  it("opts one Space in or out of external memory, keeping the rest", () => {
    const config = { externalMemoryEnabled: true, allowedSpaces: [3] };
    expect(withSpaceShared(config, 1, true).allowedSpaces).toEqual([1, 3]);
    expect(withSpaceShared(config, 3, false).allowedSpaces).toEqual([]);
    expect(withSpaceShared(config, 3, true).allowedSpaces).toEqual([3]);
  });

  it("says a switch needs a newer OpenSecond where the server hasn't it", () => {
    expect(privacyLine("local", null)).toMatch(/newer OpenSecond/);
    expect(privacyLine("local", true)).toMatch(/on your computer only/);
    expect(privacyLine("memory", false)).toMatch(/^Off/);
  });
});
