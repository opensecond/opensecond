import { describe, expect, it } from "vitest";
import { appendSaid, busySendHint, composerActions, normalizeDraftText, sendAction, slashMatches, type SlashShortcut } from "./composer";
import * as contentCore from "./index";
import { FSI, NBSP, PDI } from "./mentions";

describe("composer", () => {
  it("re-exports composer helpers from the package barrel", () => {
    expect(contentCore.appendSaid).toBe(appendSaid);
    expect(contentCore.sendAction).toBe(sendAction);
    expect(contentCore.composerActions).toBe(composerActions);
    expect(contentCore.busySendHint).toBe(busySendHint);
    expect(contentCore.slashMatches).toBe(slashMatches);
    expect(contentCore.normalizeDraftText).toBe(normalizeDraftText);
  });

  it("appends dictated words with spacing only when needed", () => {
    expect(appendSaid("", "hello")).toBe("hello");
    expect(appendSaid("hello", "")).toBe("hello");
    expect(appendSaid("so", "hello")).toBe("so hello");
    expect(appendSaid("so ", "hello")).toBe("so hello");
    expect(appendSaid("so\n", "hello")).toBe("so\nhello");
  });

  it("computes the single primary send action", () => {
    expect(sendAction({ text: " ", files: 0, sending: false, working: false })).toBe("none");
    expect(sendAction({ text: " ", files: 0, sending: false, working: true })).toBe("stop");
    expect(sendAction({ text: "hi", files: 0, sending: false, working: true })).toBe("send");
    expect(sendAction({ text: "", files: 1, sending: false, working: false })).toBe("send");
    expect(sendAction({ text: "hi", files: 1, sending: true, working: false })).toBe("wait");
  });

  it("computes single- and dual-control composer actions", () => {
    expect(composerActions({ text: "", files: 0, sending: false, working: false })).toEqual({
      showStop: false,
      showSend: true,
      sendDisabled: true,
      wait: false,
    });
    expect(composerActions({ text: "", files: 0, sending: false, working: true })).toEqual({
      showStop: true,
      showSend: false,
      sendDisabled: true,
      wait: false,
    });
    expect(composerActions({ text: "hi", files: 0, sending: false, working: true })).toEqual({
      showStop: false,
      showSend: true,
      sendDisabled: false,
      wait: false,
    });
    expect(composerActions({ text: "hi", files: 0, sending: true, working: true })).toEqual({
      showStop: false,
      showSend: true,
      sendDisabled: true,
      wait: true,
    });
    expect(composerActions({ text: "", files: 0, sending: false, working: true, keepStopVisible: true })).toEqual({
      showStop: true,
      showSend: false,
      sendDisabled: false,
      wait: false,
    });
    expect(composerActions({ text: "steer", files: 0, sending: false, working: true, keepStopVisible: true })).toEqual({
      showStop: true,
      showSend: true,
      sendDisabled: false,
      wait: false,
    });
    expect(composerActions({ text: "steer", files: 0, sending: true, working: true, keepStopVisible: true })).toEqual({
      showStop: true,
      showSend: true,
      sendDisabled: true,
      wait: true,
    });
  });

  it("returns busy send hints only while working", () => {
    expect(busySendHint(false, "queue")).toBeUndefined();
    expect(busySendHint(false, "interrupt")).toBeUndefined();
    expect(busySendHint(true, "queue")).toBe("Queue message");
    expect(busySendHint(true, "interrupt")).toBe("Interrupt & send");
  });

  it("filters slash shortcuts case-insensitively for a lone slash command", () => {
    const shortcuts: SlashShortcut[] = [
      { command: "/test", label: "Run tests", text: "Run the tests." },
      { command: "/Status", label: "Check status", text: "Where are you?" },
      { command: "/plan", label: "Plan", text: "Share the plan." },
    ];
    expect(slashMatches("/", shortcuts)).toHaveLength(3);
    expect(slashMatches("/s", shortcuts).map((s) => s.command)).toEqual(["/Status"]);
    expect(slashMatches("/T", shortcuts).map((s) => s.command)).toEqual(["/test"]);
    expect(slashMatches("/test now", shortcuts)).toEqual([]);
    expect(slashMatches("say /test", shortcuts)).toEqual([]);
    expect(slashMatches("", shortcuts)).toEqual([]);
  });

  it("normalizes draft text by stripping mention marks, converting line endings, and trimming", () => {
    expect(normalizeDraftText(`  ${FSI}@Product${NBSP}Designer${PDI}\r\nhello\rworld  `)).toBe("@Product Designer\nhello\nworld");
    expect(normalizeDraftText(` \r\n\t ${NBSP} `)).toBe("");
  });
});
