import { describe, expect, it } from "vitest";
import type { Status } from "../status";
import { builtIn, driving, headline, hero, initial, stepCount, tabCount, who, withSite, withoutSite } from "./view";

const base: Status = {
  paired: true,
  name: "work",
  label: "Work",
  server: "https://server.example.com:8790",
  version: "0.1.0",
  connected: true,
  error: "",
  paused: null,
  driving: false,
  handoff: null,
  notice: null,
  steps: [],
  blocked: [],
  defaults: ["1password.com"],
  tabs: [],
  offer: null,
  notifications: false,
};

const tabs = [
  { title: "Northline Air", url: "https://www.northlineair.com/book" },
  { title: "Expensify", url: "https://www.expensify.com/" },
];

describe("the popup's words", () => {
  it("names the profile and the link", () => {
    expect(headline(base)).toBe("Paired as “Work” · connected · v0.1.0");
    expect(headline({ ...base, label: null, connected: false })).toBe("Paired as “work” · not connected · v0.1.0");
    expect(headline({ ...base, paired: false })).toBe("Not paired yet");
    expect(who(base)).toBe("Work · server.example.com");
    expect(who({ ...base, server: "not a url" })).toBe("Work");
    expect(who({ ...base, paired: false })).toBe("Not paired");
  });

  it("says whether OpenSecond drives, and what is always blocked", () => {
    expect(driving({ ...base, driving: true })).toBe("OpenSecond is driving in this Chrome now.");
    expect(driving(base)).toBe("OpenSecond may work in this Chrome whenever it needs to.");
    expect(builtIn(base)).toBe("Always blocked: 1password.com, and chrome:// pages.");
  });

  it("counts the drawers", () => {
    expect(tabCount(base)).toBe("Empty");
    expect(tabCount({ ...base, tabs })).toBe("2 tabs");
    expect(tabCount({ ...base, tabs: tabs.slice(1) })).toBe("1 tab");
    expect(tabCount({ ...base, paused: { why: "you pressed Pause", until: 1, turn: false } })).toBe("Released");
    expect(stepCount(base)).toBe("None yet");
    expect(stepCount({ ...base, steps: [{ at: 1, text: "Opened a tab" }] })).toBe("1 step");
    expect(initial(tabs[0]!.title, tabs[0]!.url)).toBe("N");
    expect(initial("", "chrome://newtab")).toBe("N");
  });

  it("adds and removes the owner's blocked sites", () => {
    expect(withSite(["chase.com"], "  WellsFargo.com ")).toEqual(["chase.com", "wellsfargo.com"]);
    expect(withSite(["chase.com"], "Chase.com")).toEqual(["chase.com"]);
    expect(withSite(["chase.com"], "  ")).toEqual(["chase.com"]);
    expect(withoutSite(["chase.com", "wellsfargo.com"], "chase.com")).toEqual(["wellsfargo.com"]);
  });
});

describe("the popup's hero", () => {
  it("is ready, with Share as its action, when connected and idle", () => {
    const h = hero(base);
    expect(h.mode).toBe("idle");
    expect(h.title).toBe("Ready");
    expect(h.primary.action).toBe("share");
    expect(h.secondary?.action).toBe("pause");
  });

  it("breathes while driving, says what it does now, and offers Pause first", () => {
    const h = hero({ ...base, driving: true, tabs, steps: [{ at: 1, text: "Adding the $412.60 fare to the report" }] });
    expect(h.mode).toBe("driving");
    expect(h.halo).toBe("live");
    expect(h.sub).toBe("2 tabs in its group · Adding the $412.60 fare to the report");
    expect(h.primary).toMatchObject({ action: "pause", text: "Pause for 10 minutes", tone: "pri" });
    expect(h.secondary?.action).toBe("share");
  });

  it("hands back from a pause, or from the owner's turn, which comes first", () => {
    const paused = { ...base, paused: { why: "you pressed Pause", until: Date.UTC(2026, 11, 18, 15, 30), turn: false } };
    const p = hero(paused);
    expect(p.mode).toBe("paused");
    expect(p.halo).toBe("dim");
    expect(p.title).toMatch(/^Paused until /);
    expect(p.sub).toContain("you pressed Pause");
    expect(p.primary.action).toBe("handback");
    expect(p.secondary).toBeNull();
    const turn = hero({ ...paused, handoff: "Pick a seat on NL 758" });
    expect(turn.mode).toBe("handoff");
    expect(turn.halo).toBe("focal");
    expect(turn.sub).toBe("Pick a seat on NL 758");
    expect(turn.primary).toMatchObject({ action: "handback", tone: "cta" });
  });

  it("says why it is offline", () => {
    expect(hero({ ...base, connected: false }).title).toBe("Connecting…");
    const off = hero({ ...base, connected: false, error: "The server didn't answer" });
    expect(off.mode).toBe("offline");
    expect(off.title).toBe("Offline");
    expect(off.sub).toBe("The server didn't answer");
  });
});
