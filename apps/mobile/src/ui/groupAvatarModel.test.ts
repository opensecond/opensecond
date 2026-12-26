import { describe, expect, it } from "vitest";
import type { ScopeAgent } from "@/api";
import {
  GROUP_RING_BOX,
  groupAvatarAccessibilityLabel,
  groupFaceSlots,
  orderGroupMembers,
  resolveGroupFaces,
  selectGroupFaces,
} from "./groupAvatarModel";

const member = (agent: string, extra: Partial<ScopeAgent> = {}): ScopeAgent => ({
  agent,
  mode: "active",
  lanePolicy: "per_channel",
  role: "member",
  ...extra,
});

describe("groupAvatar model", () => {
  it("orders Lead first even when the Lead joined last, then join order ascending", () => {
    const members = [
      member("theo", { name: "Theo", joinedAt: "2026-12-01T10:00:00Z" }),
      member("elena", { name: "Elena", joinedAt: "2026-12-01T11:00:00Z" }),
      member("sam", { name: "Sam", isLead: true, joinedAt: "2026-12-05T09:00:00Z" }),
    ];
    expect(orderGroupMembers({ members }).map((m) => m.id)).toEqual(["sam", "theo", "elena"]);
    expect(
      orderGroupMembers({
        members: [
          member("theo", { name: "Theo", joinedAt: "2026-12-01T10:00:00Z" }),
          member("elena", { name: "Elena", joinedAt: "2026-12-01T11:00:00Z" }),
        ],
        leadAgentId: "elena",
      }).map((m) => m.id),
    ).toEqual(["elena", "theo"]);
  });

  it("falls back to roster order when joinedAt is omitted and puts dated entries ahead of undated ones", () => {
    const undated = orderGroupMembers({
      members: [member("alpha", { name: "Alpha" }), member("beta", { name: "Beta" }), member("gamma", { name: "Gamma" })],
    });
    expect(undated.map((m) => m.id)).toEqual(["alpha", "beta", "gamma"]);

    const mixed = orderGroupMembers({
      members: [
        member("undated", { name: "Undated" }),
        member("later", { name: "Later", joinedAt: "2026-12-03T00:00:00Z" }),
        member("earlier", { name: "Earlier", joinedAt: "2026-12-01T00:00:00Z" }),
      ],
    });
    expect(mixed.map((m) => m.id)).toEqual(["earlier", "later", "undated"]);
  });

  it("keeps a non-main group Lead's own character role instead of forcing the main lead face", () => {
    const faces = resolveGroupFaces({
      members: [
        member("coder-alpha", { name: "Coder Alpha", isLead: true, joinedAt: "2026-12-01T00:00:00Z" }),
        member("main", { joinedAt: "2026-12-02T00:00:00Z" }),
      ],
      assistantName: "Juniper",
    });
    expect(faces[0]).toMatchObject({ id: "coder-alpha", role: "coder", isLead: true });
    expect(faces[1]).toMatchObject({ id: "main", name: "Juniper", role: "lead", isLead: false });
  });

  it("shows all members up to 4 and skips duplicate looks past 4, backfilling if fewer than 4 distinct looks exist", () => {
    // 4 members with duplicate roles keep all 4 so group size remains accurate.
    const four = resolveGroupFaces({
      members: [
        member("dev-1", { name: "Dev One", joinedAt: "2026-12-01T00:00:00Z" }),
        member("dev-2", { name: "Dev Two", joinedAt: "2026-12-02T00:00:00Z" }),
        member("scout-1", { name: "Scout One", joinedAt: "2026-12-03T00:00:00Z" }),
        member("guard-1", { name: "Guard One", joinedAt: "2026-12-04T00:00:00Z" }),
      ],
    });
    expect(four.map((f) => f.id)).toEqual(["dev-1", "dev-2", "scout-1", "guard-1"]);

    // Past 4 members, duplicate coder look waits so a distinct fourth look appears.
    const five = resolveGroupFaces({
      members: [
        member("dev-1", { name: "Dev One", isLead: true, joinedAt: "2026-12-01T00:00:00Z" }),
        member("dev-2", { name: "Dev Two", joinedAt: "2026-12-02T00:00:00Z" }),
        member("scout-1", { name: "Scout One", joinedAt: "2026-12-03T00:00:00Z" }),
        member("guard-1", { name: "Guard One", joinedAt: "2026-12-04T00:00:00Z" }),
        member("main", { name: "Juniper", joinedAt: "2026-12-05T00:00:00Z" }),
      ],
    });
    expect(five.map((f) => f.id)).toEqual(["dev-1", "scout-1", "guard-1", "main"]);

    // When fewer than 4 distinct looks exist across 5+ members, backfill preserves original order.
    const sameLooks = resolveGroupFaces({
      members: [
        member("dev-1", { name: "Dev One", isLead: true, joinedAt: "2026-12-01T00:00:00Z" }),
        member("dev-2", { name: "Dev Two", joinedAt: "2026-12-02T00:00:00Z" }),
        member("dev-3", { name: "Dev Three", joinedAt: "2026-12-03T00:00:00Z" }),
        member("scout-1", { name: "Scout One", joinedAt: "2026-12-04T00:00:00Z" }),
        member("dev-4", { name: "Dev Four", joinedAt: "2026-12-05T00:00:00Z" }),
      ],
    });
    expect(sameLooks.map((f) => f.id)).toEqual(["dev-1", "dev-2", "dev-3", "scout-1"]);

    expect(selectGroupFaces([])).toEqual([]);
  });

  it("handles empty groups and computes normalized slot coordinates for 1 to 4 faces", () => {
    expect(resolveGroupFaces({ members: [] })).toEqual([]);
    expect(groupFaceSlots(0, GROUP_RING_BOX)).toEqual([]);
    expect(groupFaceSlots(-2, GROUP_RING_BOX)).toEqual([]);

    expect(groupFaceSlots(1, GROUP_RING_BOX)).toHaveLength(1);
    expect(groupFaceSlots(1, GROUP_RING_BOX)[0]!.size).toBeCloseTo(0.72414 * GROUP_RING_BOX, 3);
    expect(groupFaceSlots(2, GROUP_RING_BOX)).toHaveLength(2);
    expect(groupFaceSlots(3, GROUP_RING_BOX)).toHaveLength(3);
    expect(groupFaceSlots(4, GROUP_RING_BOX)).toHaveLength(4);
    expect(groupFaceSlots(9, GROUP_RING_BOX)).toHaveLength(4);
  });

  it("formats screen reader labels cleanly for 0, 1, 2, and 3+ agents with optional Space and ring status", () => {
    expect(groupAvatarAccessibilityLabel("book-club", [])).toBe("book-club, group with no agents, no open issues");
    expect(groupAvatarAccessibilityLabel("groceries", ["Maya"], "1 needs you")).toBe("groceries, group with Maya, 1 needs you");
    expect(groupAvatarAccessibilityLabel("landing-page", ["Maya", "Elena"])).toBe(
      "landing-page, group with Maya and Elena, no open issues",
    );
    expect(groupAvatarAccessibilityLabel("issues", ["Sam", "Theo", "Elena"], "2 needs you, 1 working", "Product Studio")).toBe(
      "issues in Product Studio, group with Sam, Theo and Elena, 2 needs you, 1 working",
    );
  });
});
