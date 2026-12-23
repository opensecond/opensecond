import { describe, expect, it } from "vitest";
import type { ChatMsg } from "@/api";
import { handleOf, insertMention, mentionAt, mentionCandidates, replyingTo } from "./mentions";

const agents = [
  { id: "scribe", name: "Scribe", principal: "", room: 5, enabled: true, pendingApprovals: 0 },
  { id: "client-a", name: "Client Desk", principal: "", room: 6, enabled: true, pendingApprovals: 0 },
  { id: "off", name: "Off Agent", principal: "", room: 7, enabled: false, pendingApprovals: 0 },
];

describe("mentions", () => {
  it("finds the @ being typed, not one inside an address", () => {
    expect(mentionAt("hey @scr")).toEqual({ start: 4, query: "scr" });
    expect(mentionAt("@")).toEqual({ start: 0, query: "" });
    expect(mentionAt("mail dana@exa")).toBeNull();
    expect(mentionAt("@scribe done")).toBeNull();
  });

  it("offers the Scope's own first, then the Space's other enabled Agents", () => {
    const all = mentionCandidates(
      "",
      [{ agent: "scribe", mode: "active", lanePolicy: "per_channel", role: "member" }],
      [{ id: 1, room: 3, address: "dana@example.com", name: "Dana Lee", role: "thread_guest", createdAt: "" }],
      agents,
      "Your assistant",
    );
    expect(all.map((c) => [c.name, c.here, c.handle])).toEqual([
      ["Scribe", true, "Scribe"],
      ["Dana Lee", true, "Dana-Lee"],
      ["Your assistant", false, "main"],
      ["Client Desk", false, "Client-Desk"],
    ]);
    expect(mentionCandidates("desk", [], [], agents, "Juniper").map((c) => c.id)).toEqual(["client-a"]);
  });

  it("writes the picked handle in place of what was typed", () => {
    expect(insertMention("ask @cl", 4, "Client-Desk")).toBe("ask @Client-Desk ");
    expect(handleOf(" Client  Desk ")).toBe("Client-Desk");
  });

  it("says an Agent's reply answers you when your message just before mentioned it", () => {
    const chat: ChatMsg[] = [
      { id: 1, mine: true, text: "@Scribe can you summarise?", time: "", at: "2026-01-01T00:00:00Z" },
      { id: 2, mine: false, text: "Sure.", time: "", at: "2026-01-01T00:01:00Z" },
      { id: 3, mine: true, text: "thanks", time: "", at: "2026-01-01T00:02:00Z" },
      { id: 4, mine: false, text: "Welcome.", time: "", at: "2026-01-01T00:03:00Z" },
    ];
    expect(replyingTo(chat, 1, ["Scribe", "scribe"])).toBe("you");
    expect(replyingTo(chat, 3, ["Scribe"])).toBeNull();
    expect(replyingTo(chat, 0, ["Scribe"])).toBeNull();
  });
});
