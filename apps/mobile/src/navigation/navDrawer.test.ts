import { describe, expect, it } from "vitest";
import { navDrawerGroups } from "./navDrawer";

describe("navigation drawer", () => {
  it("opens with the flat primary group, then the quiet Tools group, and Settings at the foot", () => {
    const { groups, footer } = navDrawerGroups();
    expect(groups.map((g) => g.title ?? null)).toEqual([null, "Tools"]);
    expect(groups[0]!.items.map((i) => i.label)).toEqual(["Home", "Chat", "Waiting", "Channels", "Apps"]);
    expect(footer).toMatchObject({ label: "Settings", target: { kind: "screen", screen: "Settings" } });
  });

  it("sends the tabs to their tab and everything else to a screen of its own, each row once", () => {
    const { groups, footer } = navDrawerGroups();
    const items = [...groups.flatMap((g) => g.items), footer];
    expect(new Set(items.map((i) => i.id)).size).toBe(items.length);
    expect(items.filter((i) => i.target.kind === "tab").map((i) => i.target)).toEqual([{ kind: "tab", tab: "Home" }]);
    expect(items.find((i) => i.id === "chat")?.target).toEqual({ kind: "screen", screen: "Chat" });
    expect(items.find((i) => i.id === "waiting")?.target).toEqual({ kind: "screen", screen: "Waiting" });
    // No Needs you or Tasks tab is left to send anything to.
    expect(items.map((i) => i.label)).not.toContain("Needs you");
    expect(items.map((i) => i.label)).not.toContain("Tasks");
    expect(items.find((i) => i.id === "diary")?.target).toEqual({ kind: "screen", screen: "Diary" });
  });

  it("keeps memory, agents and devices in Settings, not in the drawer", () => {
    const { groups, footer } = navDrawerGroups();
    const labels = [...groups.flatMap((g) => g.items), footer].map((i) => i.label);
    for (const gone of ["About you & memory", "Agents", "Devices", "Activity", "Connections", "Goals", "Approvals"]) {
      expect(labels).not.toContain(gone);
    }
  });
});
