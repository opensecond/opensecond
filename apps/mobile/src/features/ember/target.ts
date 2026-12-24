/**
 * Room execution target logic (`GET`/`POST /api/rooms/{id}/target`, state's `roomTarget`).
 * Kept pure for vitest coverage.
 */

import type { FolderListing, FolderRoots, RoomTargetChange, RoomTargetPage, TargetBadge } from "@/api";
import type { IconName } from "@/ui";

export interface TargetChipLook {
  label: string;
  tone: "muted" | "own" | "warning";
  icon?: IconName;
  accessibilityLabel: string;
}

/** The chip for a room's execution target; none from an older server without `roomTarget`. */
export function targetChip(badge: TargetBadge | null | undefined): TargetChipLook | null {
  if (!badge) return null;
  const hasHut = badge.machine != null && badge.machine !== "";
  const offline = hasHut && !badge.online;
  const whose = badge.own ? "this channel's own" : "automatic";
  const status = offline ? ", offline" : "";
  return {
    label: badge.label,
    tone: offline ? "warning" : badge.own ? "own" : "muted",
    icon: offline ? "alert-circle" : badge.own ? "pin" : hasHut ? "laptop-outline" : "server-outline",
    accessibilityLabel: `Target: ${badge.label}, ${whose}${status}`,
  };
}

/** Whether the offline hut banner should show for this room's target badge. */
export function isTargetOffline(badge: TargetBadge | null | undefined): boolean {
  if (!badge || !badge.machine || badge.online) return false;
  return badge.waiting === true || badge.own;
}

/** Label for the Auto row in the target sheet. */
export function autoTargetLabel(page: Pick<RoomTargetPage, "current">): string {
  return page.current.own ? "Auto (Server)" : `Auto (${page.current.label})`;
}

/** Deduplicated folder paths returned by `GET /api/runner/folders`. */
export function folderSuggestions(roots: FolderRoots | FolderListing | undefined): string[] {
  if (!roots) return [];
  const candidates: string[] = [];
  if ("recent" in roots) {
    for (const r of roots.recent) candidates.push(r.path);
    for (const p of roots.projects) candidates.push(p.path);
  } else {
    for (const f of roots.folders) candidates.push(f.path);
  }
  const seen = new Set<string>();
  const out: string[] = [];
  for (const raw of candidates) {
    const trimmed = raw.trim();
    if (trimmed !== "" && !seen.has(trimmed)) {
      seen.add(trimmed);
      out.push(trimmed);
    }
  }
  return out;
}

export function autoTargetChange(): RoomTargetChange {
  return { target: "auto", serverOnce: false };
}

export function pinTargetChange(machine: string, cwd: string, worktree: boolean): RoomTargetChange | null {
  const trimmed = cwd.trim();
  if (machine === "" || trimmed === "") return null;
  return {
    target: { machine, cwd: trimmed, ...(worktree ? { worktree: true } : {}) },
    serverOnce: false,
  };
}
