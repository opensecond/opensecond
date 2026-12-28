import { describe, expect, it } from "vitest";
import type { FocusExtractionStatusView } from "@/api";
import {
  builtinAiLinkLabel,
  builtinAiPlace,
  focusHealthLine,
  focusOn,
  focusStatusLine,
  modeLabel,
  readingMode,
  readingNotice,
  toggleUpdate,
  turnOnFocus,
} from "@opensecond/ext-focus";

const status = (over: Partial<FocusExtractionStatusView>): FocusExtractionStatusView => ({
  enabled: true,
  mode: "auto_lite",
  configuredMode: "auto_lite",
  label: "Ember Lite",
  perceiveReady: false,
  structuredConfigured: false,
  abstainedTurns: 0,
  ...over,
});

describe("Focus's switch", () => {
  it("sends on or off, and nothing else", () => {
    expect(toggleUpdate(true)).toEqual({ enabled: true });
    expect(toggleUpdate(false)).toEqual({ enabled: false });
    expect(turnOnFocus).toBe("Turn on Focus");
  });

  it("is on only when the config and its status both say so", () => {
    expect(focusOn({ enabled: true, status: status({}) })).toBe(true);
    expect(focusOn({ enabled: false, status: status({}) })).toBe(false);
    expect(focusOn({ enabled: true, status: status({ enabled: false }) })).toBe(false);
  });

  it("links to the Built-in AI section of Privacy", () => {
    expect(builtinAiLinkLabel).toBe("Uses Built-in AI & Privacy settings →");
    expect(builtinAiPlace).toEqual({ group: "privacy", focus: "builtin-ai" });
  });
});

describe("Focus's status line", () => {
  it("says what reads messages now", () => {
    expect(focusStatusLine(status({}))).toEqual({ text: "Using Ember Lite", tone: "done", hint: null });
    expect(focusStatusLine(status({ mode: "perceive_local", configuredMode: "perceive_local", label: "Local on this device" })).text).toBe(
      "Using Local on this device",
    );
    expect(
      focusStatusLine(status({ mode: "manual_and_tasks_only", configuredMode: "manual_and_tasks_only", label: "Manual only" })),
    ).toEqual({ text: "Manual only · task plans and pins", tone: "muted", hint: null });
  });

  it("says Off when Focus is turned off", () => {
    expect(focusStatusLine(status({ enabled: false, label: "Off" }))).toEqual({ text: "Off", tone: "muted", hint: null });
  });

  it("warns, with the server's plain hint, when what was picked isn't running", () => {
    const hint = "Sign in to use Ember Lite";
    expect(focusStatusLine(status({ mode: "manual_and_tasks_only", label: "Manual only", hint }))).toEqual({
      text: "Manual only · task plans and pins",
      tone: "warning",
      hint,
    });
  });

  it("reads an older server's names", () => {
    expect(readingMode("llm_structured")).toBe("custom_endpoint");
    expect(modeLabel("llm_structured")).toBe("Your own model");
    expect(focusStatusLine(status({ mode: "llm_structured", configuredMode: undefined, label: "" })).text).toBe("Using Your own model");
  });

  it("never says hut", () => {
    for (const mode of ["auto_lite", "perceive_local", "custom_endpoint", "manual_and_tasks_only"] as const) {
      expect(modeLabel(mode)).not.toMatch(/\bhuts?\b/i);
    }
    expect(builtinAiLinkLabel).not.toMatch(/\bhuts?\b/i);
  });
});

describe("Focus's health line", () => {
  it("counts the messages passed over, with the last reason", () => {
    expect(focusHealthLine({ abstainedTurns: 0 })).toBeNull();
    expect(focusHealthLine({ abstainedTurns: 1 })).toBe("Passed over 1 message");
    expect(focusHealthLine({ abstainedTurns: 3, lastAbstainReason: " too short " })).toBe("Passed over 3 messages · last: too short");
  });
});

describe("Focus's reading notice", () => {
  const signedOut = status({
    mode: "manual_and_tasks_only",
    label: "Manual only",
    hint: "Sign in to enable automatic Focus with Ember Lite",
  });

  it("asks for a sign-in while Ember Lite waits for one, and goes to Account", () => {
    expect(readingNotice(signedOut, true)).toEqual({
      title: "Sign in to turn on automatic Focus via Ember Lite",
      line: "Until then, Focus follows task plans and anything you pin.",
      action: { label: "Sign in", to: "Account" },
    });
  });

  it("sends a build without the account, or another model that can't run, to Built-in AI", () => {
    expect(readingNotice(signedOut, false)?.action).toEqual({ label: "Built-in AI settings", to: builtinAiPlace });
    const custom = readingNotice({ ...signedOut, configuredMode: "custom_endpoint", hint: "Add your model's address to use it" }, true);
    expect(custom?.title).toBe("Add your model's address to use it");
    expect(custom?.action.to).toEqual(builtinAiPlace);
  });

  it("stays away when something reads messages, Focus is off, or nothing was picked that can't run", () => {
    expect(readingNotice(status({}), true)).toBeNull();
    expect(readingNotice({ ...signedOut, mode: "perceive_local" }, true)).toBeNull();
    expect(readingNotice({ ...signedOut, enabled: false }, true)).toBeNull();
    expect(readingNotice({ ...signedOut, configuredMode: "manual_and_tasks_only", hint: null }, true)).toBeNull();
  });
});
