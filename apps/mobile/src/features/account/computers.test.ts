import { describe, expect, it } from "vitest";
import type { DirectoryMachine } from "@/account/directory";
import { computerLine, isHome, seenText } from "./computers";

const now = new Date("2026-12-21T12:00:00Z");
const machine = (extra: Partial<DirectoryMachine> = {}): DirectoryMachine => ({
  id: "m1",
  publicKey: "key",
  name: "Studio Mac",
  relayUrl: "wss://relay.example.com",
  connected: true,
  lastSeen: null,
  linkedAt: 0,
  role: "home",
  ...extra,
});

describe("a computer on the account's list", () => {
  it("is a Home when the directory says so (or says nothing) and it has a relay", () => {
    expect(isHome(machine())).toBe(true);
    expect(isHome(machine({ role: "" }))).toBe(true);
    expect(isHome(machine({ role: "device" }))).toBe(false);
    expect(isHome(machine({ relayUrl: "" }))).toBe(false);
  });

  it("says when it was last seen while away", () => {
    expect(seenText(machine(), now)).toBe("Connected");
    expect(seenText(machine({ connected: false, lastSeen: null }), now)).toBe("Never connected");
    expect(seenText(machine({ connected: false, lastSeen: now.getTime() - 2 * 86_400_000 }), now)).toMatch(/^Last seen 2 days ago$/);
  });

  it("names a Home's helpers, the Home a Device helps, and the one this phone uses", () => {
    const home = machine();
    const pc = machine({ id: "m2", name: "Linux PC", role: "device", homeMachineId: "m1" });
    const book = machine({ id: "m3", name: "MacBook Pro", role: "device", homeMachineId: "m1", connected: false, lastSeen: null });
    const all = [home, pc, book];
    expect(computerLine(home, all, { paired: null, connecting: null, now })).toBe("Helpers: Linux PC, MacBook Pro");
    expect(computerLine(pc, all, { paired: null, connecting: null, now })).toBe("Helps Studio Mac");
    expect(computerLine(book, all, { paired: null, connecting: null, now })).toBe("Never connected · Helps Studio Mac");
    expect(computerLine(home, [home], { paired: "m1", connecting: null, now })).toBe("This phone uses it");
    expect(computerLine(home, [home], { paired: null, connecting: "m1", now })).toBe("Connecting with your account…");
    expect(computerLine(home, [home], { paired: null, connecting: null, now })).toBe("Home computer");
  });
});
