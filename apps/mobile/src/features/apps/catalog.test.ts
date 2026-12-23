import { describe, expect, it } from "vitest";
import type { CatalogPage, ConnectionView } from "@/api";
import { appCount, browseSections, CARRIED_CATALOG, searchBrowse } from "./catalog";
import { isKnownApp } from "./knownApps";

const conn = (id: string, connector: string, extra: Partial<ConnectionView> = {}): ConnectionView => ({
  id,
  kind: "app",
  connector,
  label: connector,
  account: null,
  spaces: [1],
  state: "connected",
  auth: "connected",
  actionsThisWeek: 0,
  groups: [],
  ...extra,
});

const find = (sections: ReturnType<typeof browseSections>, id: string) => sections.flatMap((s) => s.apps).find((a) => a.id === id);
const names = (sections: ReturnType<typeof browseSections>) => sections.flatMap((s) => s.apps).map((a) => a.name);

const server: CatalogPage = {
  space: 1,
  categories: [
    { id: "mail_calendar", label: "Mail", count: 1 },
    { id: "garden", label: "Garden", count: 1 },
  ],
  entries: [
    {
      id: "gmail",
      title: "Gmail",
      description: "Long words from the server.",
      kind: "app",
      category: "mail_calendar",
      tags: [],
      authModes: [],
      capabilities: [],
      actionGroups: [],
      source: "library",
      starterPrompts: [],
      connected: true,
      connectionIds: ["gmail:1"],
    },
    {
      id: "sprinkler",
      title: "Sprinkler Pro",
      description: "Waters the lawn.",
      kind: "app",
      category: "garden",
      tags: [],
      authModes: [],
      capabilities: [],
      actionGroups: [],
      source: "library",
      starterPrompts: [],
      connected: false,
      connectionIds: [],
    },
  ],
};

describe("the catalog the app carries", () => {
  it("knows every app in it by name, once, with a line and a category Browse shows", () => {
    const ids = CARRIED_CATALOG.entries.map((e) => e.id);
    expect(new Set(ids).size).toBe(ids.length);
    for (const e of CARRIED_CATALOG.entries) {
      expect(isKnownApp(e.id), e.id).toBe(true);
      expect(e.description, e.id).not.toBe("");
      expect(CARRIED_CATALOG.categories.map((c) => c.id)).toContain(e.category);
    }
  });
});

describe("Browse's sections", () => {
  it("show the server's catalog and its categories, a new one included", () => {
    const sections = browseSections(server, []);
    expect(sections.map((s) => s.title)).toEqual(["Mail", "Garden"]);
    expect(find(sections, "gmail")).toMatchObject({ state: "added" });
    expect(find(sections, "sprinkler")).toMatchObject({ name: "Sprinkler Pro", line: "Waters the lawn.", state: "available" });
  });

  it("fall back to the carried catalog offline, on an older server and on an empty answer", () => {
    for (const none of [undefined, null, { space: 1, categories: [], entries: [] }])
      expect(appCount(browseSections(none, []))).toBe(CARRIED_CATALOG.entries.length);
  });

  it("mark an app added by any of its connector's names", () => {
    const sections = browseSections(null, [
      conn("a", "gcal"),
      conn("b", "acp", { kind: "ai" }),
      conn("c", "http", { kind: "ai" }),
      conn("mcp:linear-work", "mcp", { kind: "mcp" }),
    ]);
    for (const id of ["google-calendar", "acp", "openai-compatible", "linear"]) expect(find(sections, id)?.state, id).toBe("added");
    expect(find(sections, "mcp")?.state).toBe("available");
  });

  it("count a server of your own under MCP", () => {
    expect(find(browseSections(null, [conn("mcp:toolbox", "mcp", { kind: "mcp" })]), "mcp")?.state).toBe("added");
  });

  it("keep an app of yours the catalog doesn't list", () => {
    const sections = browseSections(null, [conn("pool:1", "pool", { kind: "ai" }), conn("imessage", "imessage")]);
    expect(find(sections, "pool")).toMatchObject({ name: "Model Pool", state: "added" });
    expect(sections.at(-1)).toMatchObject({ title: "Other apps", apps: [{ name: "iMessage" }] });
  });
});

describe("Browse's search", () => {
  const all = browseSections(null, [conn("slack:1", "slack", { account: "Northstar" })]);

  it("finds by name, category, what an app is for, or an account, every word", () => {
    expect(names(searchBrowse(all, "github"))).toEqual(["GitHub"]);
    expect(names(searchBrowse(all, "inbox google"))).toEqual(["Gmail"]);
    expect(names(searchBrowse(all, "devices"))).toEqual(["Chrome", "Mac Hands"]);
    expect(names(searchBrowse(all, "northstar"))).toEqual(["Slack"]);
    expect(names(searchBrowse(all, "codex"))).toEqual(["ChatGPT"]);
    expect(searchBrowse(all, "northwind")).toEqual([]);
  });

  it("shows everything for an empty search", () => {
    expect(appCount(searchBrowse(all, "  "))).toBe(appCount(all));
  });
});
