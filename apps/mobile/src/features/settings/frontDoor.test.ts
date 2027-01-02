import { describe, expect, it } from "vitest";
import { nothingKnown, type Now } from "./entries";
import { frontDoorSections } from "./frontDoor";

const now = (extra: Partial<Now> = {}): Now => ({ ...nothingKnown, ...extra });

const keys = (sections: ReturnType<typeof frontDoorSections>) => sections.flatMap((s) => s.rows.map((r) => r.key));

describe("Settings' front door", () => {
  it("labels its cards as the frames do", () => {
    expect(frontDoorSections(now(), { homeDeviceName: null, customRooms: 0 }).map((s) => s.title)).toEqual([
      "General",
      "Where it runs",
      "Memory & privacy",
      "Notifications",
      "System",
    ]);
  });

  it("keeps every Core group and screen it opened, hides Agents by default, and adds Account only in builds with one", () => {
    const without = keys(frontDoorSections(now(), { homeDeviceName: null, customRooms: 0 }));
    for (const key of [
      "ember",
      "appearance",
      "apps",
      "devices",
      "extensions",
      "connections",
      "credentials",
      "providers",
      "failover-history",
    ])
      expect(without).toContain(key);
    for (const key of ["about-you", "privacy", "sharing", "push", "notifications", "advanced"]) expect(without).toContain(key);
    expect(without).not.toContain("agents");
    expect(without).not.toContain("account");
    expect(keys(frontDoorSections(now({ hasAccount: true }), { homeDeviceName: null, customRooms: 0 }))).toContain("account");
    expect(keys(frontDoorSections(now(), { homeDeviceName: null, customRooms: 0, agentsEnabled: true }))).toContain("agents");
  });

  it("puts the light switch on Appearance, the home computer on Devices, and counts customized chats", () => {
    const sections = frontDoorSections(now(), { homeDeviceName: "Studio Mac", customRooms: 4 });
    const row = (key: string) => sections.flatMap((s) => s.rows).find((r) => r.key === key)!;
    expect(row("appearance").lightSwitch).toBe(true);
    expect(row("devices").subtitle).toMatch(/^Home: Studio Mac/);
    expect(row("notifications").meta).toBe("4");
    expect(row("notifications").subtitle).toBe("4 channels customized");
    expect(row("apps").to).toEqual({ screen: "Apps" });
  });

  it("hides the About You & Memory row when the memory plugin is disabled", () => {
    const disabled = keys(frontDoorSections(now(), { homeDeviceName: null, customRooms: 0, memoryEnabled: false }));
    expect(disabled).not.toContain("about-you");
    expect(disabled).toContain("privacy");
    expect(disabled).toContain("sharing");
  });
});
