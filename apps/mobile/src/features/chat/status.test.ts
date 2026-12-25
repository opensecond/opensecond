import { describe, expect, it } from "vitest";
import type { OpenSecondState } from "@/api";
import { opensecondStatus } from "./status";

function baseState(overrides: Partial<OpenSecondState> = {}): OpenSecondState {
  return {
    on: true,
    busy: false,
    push: false,
    unread: false,
    pending: 0,
    checkins: [],
    did: [],
    chat: [],
    earlier: false,
    room: 1,
    rooms: [],
    ...overrides,
  };
}

describe("opensecondStatus", () => {
  it("reads 0-100 percentages from the active Claude runtime", () => {
    const out = opensecondStatus(baseState(), false, false, {
      driver: "claude",
      used5h: 82,
      used7d: 41,
    });
    expect(out).toEqual({ text: "Ready · 82% of 5-hour used", tone: "warning" });
  });

  it("suppresses quota warnings on non-Claude drivers such as ACP", () => {
    const out = opensecondStatus(baseState({ account: { used5h: 0.96 } }), false, false, { driver: "acp", used5h: 96, used7d: 88 });
    expect(out).toEqual({ text: "Ready", tone: "secondary" });
  });

  it("surfaces Claude cooldowns from limitedUntil", () => {
    const now = Date.parse("2026-11-30T12:00:00Z");
    const out = opensecondStatus(baseState(), false, false, { driver: "claude", limitedUntil: "2026-11-30T14:00:00Z" }, now);
    expect(out.text).toMatch(/^Out of quota until/);
    expect(out.tone).toBe("danger");
  });

  it("shows Ember Lite when running stateless fallback even while Home is asleep or unlinked", () => {
    expect(opensecondStatus(undefined, false, true, null, Date.now(), { active: true })).toEqual({
      text: "Ember Lite",
      tone: "secondary",
    });
  });

  it("shows No internet instead of Ember Lite when the device has no internet", () => {
    expect(opensecondStatus(undefined, false, true, null, Date.now(), { active: true, noInternet: true })).toEqual({
      text: "No internet",
      tone: "warning",
    });
  });

  it("shows Slow connection instead of Ember Lite on slow cellular links", () => {
    expect(opensecondStatus(undefined, false, true, null, Date.now(), { active: true, slowConnecting: true })).toEqual({
      text: "Slow connection…",
      tone: "warning",
    });
  });
});
