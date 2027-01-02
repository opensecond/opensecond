import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import {
  calledIn,
  entries,
  groupName,
  groups,
  groupStatus,
  lineOf,
  nothingKnown,
  pathOf,
  SETTINGS_SECTIONS,
  settingsSectionOf,
} from "./entries";
import { search, suggestions } from "./find";

/** The list both apps check theirs against. */
const shared = JSON.parse(readFileSync(fileURLToPath(new URL("../../../../fixtures/settings-entries.json", import.meta.url)), "utf8")) as {
  groups: string[];
  entries: { id: string }[];
};

const first = (query: string) => search(query, nothingKnown).rows[0]?.entry.id;
const titles = (now: typeof nothingKnown) => suggestions(now).map((row) => row.title);

describe("the settings' list", () => {
  it("has the desktop's ids in order and aligns groups with Desktop sections", () => {
    expect(entries.map((e) => e.id)).toEqual(shared.entries.map((e) => e.id));
    expect(groups).toHaveLength(shared.groups.length);
    expect(groups.map((g) => groupName[g])).toEqual([
      "Assistant",
      "Appearance",
      "Devices",
      "Extensions",
      "Connections",
      "Sharing",
      "Privacy",
      "System",
      "Account",
    ]);
    expect(SETTINGS_SECTIONS).toEqual(["General", "Runtime", "Safety & Memory", "System"]);
    for (const group of groups) {
      expect(SETTINGS_SECTIONS).toContain(settingsSectionOf[group]);
    }
  });

  it("says where every setting lives", () => {
    for (const entry of entries) expect(pathOf(entry).startsWith(groupName[entry.group])).toBe(true);
    expect(new Set(entries.map((e) => e.id)).size).toBe(entries.length);
  });
});

describe("Ember's status line", () => {
  it("says what it is doing, not that it is on duty", () => {
    const on = { ...nothingKnown, onDuty: true };
    expect(groupStatus("ember", on)).toBe("Ready");
    expect(groupStatus("ember", { ...on, working: true })).toBe("Working…");
    expect(groupStatus("ember", { ...on, jobs: 1 })).toBe("Ready · 1 job");
    expect(groupStatus("ember", { ...on, working: true, jobs: 2 })).toBe("Working… · 2 jobs");
    expect(groupStatus("ember", nothingKnown)).toBe("Off duty");
  });
});

describe("Ember by its name", () => {
  it("is called by it mid-sentence, else Ember", () => {
    expect(calledIn({ emberName: "Juniper" })).toBe("Juniper");
    expect(calledIn(nothingKnown)).toBe("Ember");
    expect(groupStatus("devices", { ...nothingKnown, devices: 2, emberName: "Juniper" })).toBe("2 can reach Juniper");
  });

  it("opens the Name setting on its card, ready to type", () => {
    expect(entries.find((entry) => entry.id === "ember-name")?.to).toEqual({ group: "ember", focus: "ember-name" });
  });

  it("describes sending while working in queue and interrupt modes", () => {
    const entry = entries.find((e) => e.id === "busy-send-mode");
    expect(entry?.title).toBe("Sending while working");
    expect(entry && lineOf(entry, nothingKnown)).toBe("Queue behind the current reply");
    expect(entry && lineOf(entry, { ...nothingKnown, busySendMode: "interrupt" })).toBe("Interrupt and send right away");
  });

  it("describes context usage indicator visibility", () => {
    const entry = entries.find((e) => e.id === "context-indicator");
    expect(entry?.title).toBe("Context usage indicator");
    expect(entry && lineOf(entry, nothingKnown)).toBe("Shown in channels");
    expect(entry && lineOf(entry, { ...nothingKnown, showContextIndicator: false })).toBe("Hidden in channels");
  });
});

describe("Failover pools", () => {
  it("opens Providers and reflects configured failover pools", () => {
    const entry = entries.find((e) => e.id === "pools");
    expect(entry && [entry.title, entry.group, pathOf(entry), entry.to]).toEqual([
      "Failover pools",
      "ember",
      "Assistant › What it thinks with",
      { screen: "Providers" },
    ]);
    expect(entry && lineOf(entry, nothingKnown)).toBe("Ordered failover across accounts, transcript relinking, and history");
    expect(entry && lineOf(entry, { ...nothingKnown, pools: "2 failover pools · 1 active" })).toBe("2 failover pools · 1 active");
  });
});

describe("Built-in AI & Privacy", () => {
  it("lives in Privacy and opens its section there", () => {
    const entry = entries.find((e) => e.id === "builtin-ai");
    expect(entry && [entry.title, entry.group, pathOf(entry), entry.to]).toEqual([
      "Built-in AI & Privacy",
      "privacy",
      "Privacy › Built-in AI",
      { group: "privacy", focus: "builtin-ai" },
    ]);
    expect(entry?.synonyms).toEqual(expect.arrayContaining(["focus", "ember lite", "perceive", "privacy", "built-in ai"]));
  });

  it("is found by its keywords", () => {
    for (const query of ["focus", "ember lite", "perceive", "privacy", "built-in ai"]) expect(first(query), query).toBe("builtin-ai");
  });
});

describe("search", () => {
  it("finds a setting by its other names", () => {
    for (const [query, id] of [
      ["MCP", "tools"],
      ["model", "ember-model"],
      ["neon", "ember-model"],
      ["failover", "pools"],
      ["pool", "pools"],
      ["gemini", "providers"],
      ["api key", "thinks-with"],
      ["provider", "providers"],
      ["pause", "on-duty"],
      ["theme", "ember-look"],
      ["look", "ember-look"],
      ["style", "ember-look"],
      ["dark mode", "appearance-mode"],
      ["QR", "pair"],
      ["forget", "about-you"],
      ["memory", "about-you"],
      ["hide agents", "show-agents"],
      ["agents below rooms", "agents-place"],
      ["name", "ember-name"],
      ["rename", "ember-name"],
      ["call it", "ember-name"],
      ["nickname", "ember-name"],
      ["context window", "context-indicator"],
      ["compaction", "context-indicator"],
    ] as const) {
      expect(first(query), query).toBe(id);
    }
  });

  it("ranks title matches first and marks them", () => {
    const { rows } = search("age", nothingKnown);
    expect(rows.slice(0, 2).map((r) => r.entry.id)).toEqual(["agents", "show-agents"]);
    expect(rows[0]?.marks).toEqual([[0, 3]]);
    expect(rows[1]?.icon).not.toBe(rows[0]?.icon);
    expect(first("ROOMS archived")).toBe("archived-rooms");
  });

  it("doesn't offer the Dark room", () => {
    expect(entries.some((e) => /dark room/i.test(e.title))).toBe(false);
    expect(search("dark room", nothingKnown).rows.some((r) => /dark room/i.test(r.entry.title))).toBe(false);
    expect(search("off the record", nothingKnown).rows.some((r) => /dark room/i.test(r.entry.title))).toBe(false);
  });

  it("offers the closest few when nothing matches", () => {
    const found = search("darkk", nothingKnown);
    expect(found.nothing).toBe(true);
    expect(found.rows[0]?.entry.id).toBe("appearance-mode");
    expect(search("zzzz", nothingKnown).rows).toEqual([]);
  });

  it("says how the agents sit in the channels list now", () => {
    const line = (query: string, now: typeof nothingKnown) => search(query, now).rows[0]?.line;
    expect(line("hide agents", nothingKnown)).toBe("Your agents, in the channels list");
    expect(line("hide agents", { ...nothingKnown, showAgents: false })).toBe("Hidden · open them from here");
    expect(line("agents below rooms", nothingKnown)).toBe("Below channels, after paused ones");
    expect(line("agents below rooms", { ...nothingKnown, agentsPlace: "above" })).toBe("Before paused channels");
  });

  it("finds the account only in builds with it", () => {
    expect(search("account", nothingKnown).rows.map((r) => r.entry.id)).not.toContain("account");
    expect(first("account")).not.toBe("account");
    expect(search("account", { ...nothingKnown, hasAccount: true }).rows[0]?.entry.id).toBe("account");
  });
});

describe("suggestions", () => {
  it("put lessons waiting first", () => {
    expect(suggestions({ ...nothingKnown, lessons: 3 })[0]?.title).toBe("Review 3 lessons");
    expect(titles(nothingKnown).some((t) => t.startsWith("Review"))).toBe(false);
  });

  it("suggest what needs a look, and never what is fine", () => {
    expect(titles({ ...nothingKnown, sourcesOn: 1 }).some((t) => t.startsWith("Fix") || t.startsWith("Reconnect"))).toBe(false);
    expect(titles({ ...nothingKnown, failingTools: ["linear"], sourcesToFix: ["Gmail"] }).slice(0, 2)).toEqual([
      "Reconnect linear",
      "Fix Gmail",
    ]);
  });

  it("offer the opposite of what shows, and pairing by what is paired", () => {
    expect(titles({ ...nothingKnown, dark: true, onDuty: true })).toEqual(expect.arrayContaining(["Switch to light", "Go off duty"]));
    expect(titles(nothingKnown)).toEqual(expect.arrayContaining(["Switch to dark", "Go on duty"]));
    expect(titles({ ...nothingKnown, signedIn: true })).toContain("Pair a computer");
    expect(titles({ ...nothingKnown, signedIn: true, otherDevices: true })).toContain("Add a phone or computer");
  });

  it("show the sun for Switch to light, the moon for Switch to dark", () => {
    const icon = (now: typeof nothingKnown, title: string) => suggestions(now).find((row) => row.title === title)?.icon;
    expect(icon({ ...nothingKnown, dark: true }, "Switch to light")).toBe("sunny-outline");
    expect(icon(nothingKnown, "Switch to dark")).toBe("moon-outline");
  });

  it("are never more than seven", () => {
    const busy = { ...nothingKnown, lessons: 2, failingTools: ["a"], sourcesToFix: ["b"], signedIn: true };
    expect(suggestions(busy)).toHaveLength(7);
  });

  it("omits AboutYou entries from search and suggestions when memory is disabled", () => {
    const found = search("forget", nothingKnown, { memoryEnabled: false });
    expect(found.rows.map((r) => r.entry.id)).not.toContain("about-you");
    expect(found.rows.map((r) => r.entry.id)).not.toContain("lessons");

    const suggested = suggestions({ ...nothingKnown, lessons: 3 }, { memoryEnabled: false });
    expect(suggested.map((r) => r.entry.id)).not.toContain("about-you");
    expect(suggested.map((r) => r.entry.id)).not.toContain("lessons");
  });
});
