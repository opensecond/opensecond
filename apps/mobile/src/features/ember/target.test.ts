import { describe, expect, it } from "vitest";
import type { FolderRoots, RoomTargetPage, TargetBadge } from "@/api";
import { autoTargetChange, autoTargetLabel, folderSuggestions, isTargetOffline, pinTargetChange, targetChip } from "./target";

const pinnedBadge = (over: Partial<TargetBadge> = {}): TargetBadge => ({
  label: "Workstation · api",
  machine: "workstation",
  folder: "~/api",
  online: true,
  own: true,
  waiting: false,
  ...over,
});

describe("the room target chip", () => {
  it("describes server auto, pinned hut, and offline warning looks", () => {
    expect(targetChip({ label: "Server", online: true, own: false })).toEqual({
      label: "Server",
      tone: "muted",
      icon: "server-outline",
      accessibilityLabel: "Target: Server, automatic",
    });

    expect(targetChip(pinnedBadge())).toMatchObject({
      label: "Workstation · api",
      tone: "own",
      icon: "pin",
      accessibilityLabel: "Target: Workstation · api, this channel's own",
    });

    expect(targetChip(pinnedBadge({ online: false, waiting: true }))).toMatchObject({
      tone: "warning",
      icon: "alert-circle",
      accessibilityLabel: "Target: Workstation · api, this channel's own, offline",
    });

    expect(targetChip(pinnedBadge({ online: false, waiting: false }))).toMatchObject({
      tone: "warning",
      icon: "alert-circle",
      accessibilityLabel: "Target: Workstation · api, this channel's own, offline",
    });

    // Server and online huts never show warning look even if waiting is set.
    expect(targetChip({ label: "Server", online: true, own: false, waiting: true })).toEqual({
      label: "Server",
      tone: "muted",
      icon: "server-outline",
      accessibilityLabel: "Target: Server, automatic",
    });
    expect(targetChip({ label: "Server", machine: null, online: false, own: false, waiting: true })).toEqual({
      label: "Server",
      tone: "muted",
      icon: "server-outline",
      accessibilityLabel: "Target: Server, automatic",
    });
    expect(targetChip(pinnedBadge({ online: true, waiting: true }))).toMatchObject({
      tone: "own",
      icon: "pin",
      accessibilityLabel: "Target: Workstation · api, this channel's own",
    });

    expect(targetChip(null)).toBeNull();
  });

  it("detects when the offline hut banner should show", () => {
    expect(isTargetOffline({ label: "Server", online: true, own: false })).toBe(false);
    expect(isTargetOffline({ label: "Server", online: true, own: false, waiting: true })).toBe(false);
    expect(isTargetOffline({ label: "Server", machine: null, online: false, own: false, waiting: true })).toBe(false);
    expect(isTargetOffline(pinnedBadge({ online: true }))).toBe(false);
    expect(isTargetOffline(pinnedBadge({ online: true, waiting: true }))).toBe(false);
    expect(isTargetOffline(pinnedBadge({ online: false, own: true, waiting: false }))).toBe(true);
    expect(isTargetOffline(pinnedBadge({ online: false, own: true, waiting: true }))).toBe(true);
    expect(isTargetOffline({ label: "Box · web", machine: "box", online: false, own: false, waiting: false })).toBe(false);
    expect(isTargetOffline({ label: "Box · web", machine: "box", online: false, own: false, waiting: true })).toBe(true);
  });

  it("formats auto labels, folder suggestions, and change payloads", () => {
    const ownPage: RoomTargetPage = {
      room: 2,
      target: { machine: "workstation", cwd: "~/api" },
      current: pinnedBadge(),
      pinnable: true,
      huts: [],
    };
    expect(autoTargetLabel(ownPage)).toBe("Auto (Server)");
    expect(autoTargetLabel({ current: { label: "Box · app", online: true, own: false } })).toBe("Auto (Box · app)");

    const roots: FolderRoots = {
      machine: "workstation",
      home: "/home/user",
      recent: [
        { path: "~/api", name: "api", git: true, used: "2026-11-30T00:00:00Z" },
        { path: "~/web", name: "web", git: true, used: "2026-11-29T00:00:00Z" },
      ],
      documents: "/home/user/Documents",
      projects: [
        { name: "web", path: "~/web" },
        { name: "cli", path: "~/cli" },
      ],
    };
    expect(folderSuggestions(roots)).toEqual(["~/api", "~/web", "~/cli"]);
    expect(autoTargetChange()).toEqual({ target: "auto", serverOnce: false });
    expect(pinTargetChange("workstation", " ~/api ", true)).toEqual({
      target: { machine: "workstation", cwd: "~/api", worktree: true },
      serverOnce: false,
    });
    expect(pinTargetChange("workstation", "  ", false)).toBeNull();
  });
});
