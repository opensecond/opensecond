import { describe, expect, it } from "vitest";
import type { ConnectionView, SpaceView } from "@/api";
import {
  accountsNote,
  appDot,
  appLine,
  appName,
  connectionStatus,
  connectorIcon,
  groupConnections,
  localOnlyTag,
  matchApps,
  privacyLine,
  privateChatsTitle,
  withSpaceShared,
} from "./model";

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

  it("counts an app's accounts after its name, only when there is more than one", () => {
    expect(accountsNote(1)).toBeNull();
    expect(accountsNote(2)).toBe("· 2 accounts");
  });

  it("gives one account its sign-in, and several how they stand together", () => {
    expect(appLine([conn("slack:acme", "slack", "acme", [2])])).toBe("acme");
    expect(appLine([conn("gmail", "gmail", "maya@example.com", [1], { state: "read_only" })])).toBe("maya@example.com · Read only");
    expect(appLine([conn("slack:home", "slack", "family", [1]), conn("slack:acme", "slack", "acme", [2])])).toBe("All connected");
    expect(
      appLine([
        conn("slack:home", "slack", "family", [1]),
        conn("slack:acme", "slack", "acme", [2], { state: "needs_you", auth: "expired" }),
      ]),
    ).toBe("1 of 2 waits on you");
  });

  it("puts the sun on an app while an account waits, green while one works, grey while all rest", () => {
    expect(appDot([conn("a", "slack", "x", [1]), conn("b", "slack", "y", [1], { state: "needs_you", auth: "expired" })])).toBe("waits");
    expect(appDot([conn("a", "slack", "x", [1], { state: "paused" }), conn("b", "slack", "y", [1])])).toBe("ok");
    expect(appDot([conn("a", "slack", "x", [1], { state: "asleep" })])).toBe("quiet");
  });

  it("draws each app's tile from what it is for, a kind's glyph for one it doesn't know", () => {
    expect(connectorIcon("github")).toBe("git-branch-outline");
    expect(connectorIcon("Slack")).toBe("hash");
    expect(connectorIcon("claude", "ai")).toBe("sparkles-outline");
    expect(connectorIcon("northwind")).toBe("grid-outline");
  });

  it("names the private-chat apps you have on the privacy wall, else private chats at large", () => {
    expect(privateChatsTitle([{ connector: "imessage" }, { connector: "gmail" }, { connector: "whatsapp" }])).toBe("WhatsApp / iMessage");
    expect(privateChatsTitle([{ connector: "gmail" }])).toBe("Private chats");
  });

  it("tags the wall Local only while it is on", () => {
    expect(localOnlyTag(true)).toBe("Local only");
    expect(localOnlyTag(false)).toMatch(/Hosted/);
    expect(localOnlyTag(null)).toMatch(/Not on this server/);
  });

  it("finds an app by its name or an account, every word", () => {
    const apps = groupConnections(all, spaces, "app");
    expect(matchApps(apps, "").length).toBe(3);
    expect(matchApps(apps, "sla").map((s) => s.title)).toEqual(["Slack"]);
    expect(matchApps(apps, "slack acme").map((s) => s.title)).toEqual(["Slack"]);
    expect(matchApps(apps, "northwind")).toEqual([]);
  });
});
