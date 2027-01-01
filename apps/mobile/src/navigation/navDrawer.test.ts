import { describe, expect, it } from "vitest";
import { createMobileKernel } from "@/plugins/kernel";
import { navDrawerGroups } from "./navDrawer";

describe("navigation drawer", () => {
  it("opens with only the flat primary group (no Tools group) in static Core and Settings at the foot", () => {
    const { groups, footer } = navDrawerGroups();
    expect(groups.map((g) => g.title ?? null)).toEqual([null]);
    expect(groups[0]!.items.map((i) => i.label)).toEqual(["Home", "Chat", "Channels", "Apps"]);
    expect(footer).toMatchObject({ label: "Settings", target: { kind: "screen", screen: "Settings" } });
  });

  it("omits hardcoded Diary and Browser from the static Core drawer and keeps each static row once", () => {
    const { groups, footer } = navDrawerGroups();
    const items = [...groups.flatMap((g) => g.items), footer];
    expect(new Set(items.map((i) => i.id)).size).toBe(items.length);
    expect(items.filter((i) => i.target.kind === "tab").map((i) => i.target)).toEqual([{ kind: "tab", tab: "Home" }]);
    expect(items.find((i) => i.id === "chat")?.target).toEqual({ kind: "screen", screen: "Chat" });
    // No Needs you, Waiting, Tasks, Diary, or Browser row is statically wired in Core drawer.
    expect(items.map((i) => i.label)).not.toContain("Needs you");
    expect(items.map((i) => i.label)).not.toContain("Waiting");
    expect(items.map((i) => i.label)).not.toContain("Tasks");
    expect(items.map((i) => i.label)).not.toContain("Diary");
    expect(items.map((i) => i.label)).not.toContain("Browser");
    expect(groups.find((g) => g.id === "tools")).toBeUndefined();
  });

  it("dynamically includes Diary and Browser in Tools and omits Tools completely when both are disabled", () => {
    const kernel = createMobileKernel();
    const read = () => navDrawerGroups({ isPluginEnabled: (id) => kernel.isPluginEnabled(id) });

    const bothEnabled = read();
    expect(bothEnabled.groups.map((g) => g.title ?? null)).toEqual([null, "Tools"]);
    const enabledTools = bothEnabled.groups.find((g) => g.id === "tools")!.items;
    expect(enabledTools.map((i) => i.id)).toEqual(["diary", "browser"]);
    expect(enabledTools.find((i) => i.id === "diary")?.target).toEqual({ kind: "screen", screen: "Diary" });
    expect(enabledTools.find((i) => i.id === "browser")?.target).toEqual({ kind: "screen", screen: "Browser" });

    expect(kernel.disablePlugin("diary")).toBe(true);
    const browserOnly = read();
    expect(browserOnly.groups.find((g) => g.id === "tools")!.items.map((i) => i.id)).toEqual(["browser"]);

    expect(kernel.disablePlugin("browser")).toBe(true);
    const noneEnabled = read();
    expect(noneEnabled.groups.map((g) => g.title ?? null)).toEqual([null]);
    expect(noneEnabled.groups.find((g) => g.id === "tools")).toBeUndefined();

    expect(kernel.enablePlugin("diary")).toBe(true);
    const diaryOnly = read();
    expect(diaryOnly.groups.find((g) => g.id === "tools")!.items.map((i) => i.id)).toEqual(["diary"]);

    expect(kernel.enablePlugin("browser")).toBe(true);
    const reenabledBoth = read();
    expect(reenabledBoth.groups.find((g) => g.id === "tools")!.items.map((i) => i.id)).toEqual(["diary", "browser"]);
  });

  it("keeps memory, agents and devices in Settings, not in the drawer", () => {
    const { groups, footer } = navDrawerGroups();
    const labels = [...groups.flatMap((g) => g.items), footer].map((i) => i.label);
    for (const gone of ["About you & memory", "Agents", "Devices", "Activity", "Connections", "Goals", "Approvals"]) {
      expect(labels).not.toContain(gone);
    }
  });
});
