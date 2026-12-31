import { useMemo, useState } from "react";
import {
  formatDeviceLiveness,
  parseNewThreadDraftPrefs,
  serializeNewThreadDraftPrefs,
  type NewThreadDraftPrefs,
} from "@opensecond/client-sync/modelPicker";
import type { RoomRow } from "@/api/types.ts";
import { DropdownMenu, Icon, cn } from "@/design-system/index.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";

const DRAFT_PREFS_KEY = "opensecond:new-thread-prefs";
const readDraftPrefs = (): NewThreadDraftPrefs =>
  parseNewThreadDraftPrefs(typeof localStorage !== "undefined" ? localStorage.getItem(DRAFT_PREFS_KEY) : null);
const baseName = (p: string | null): string => p?.split(/[\\/]/).filter(Boolean).pop() ?? "Any folder";

export interface AskHomeTargetPillsProps {
  rooms?: readonly RoomRow[];
  buttonClass: string;
}

/** Remembered 3-pill strip (Project · Device · Own copy) lazy-loaded out of Entry JS. */
export default function AskHomeTargetPills({ rooms, buttonClass }: AskHomeTargetPillsProps) {
  const store = useWorkspaceStoreApi();
  const huts = useWorkspace((s) => s.runtime.target?.huts);
  const machines = useWorkspace((s) => s.state?.machines);
  const [prefs, setPrefs] = useState<NewThreadDraftPrefs>(readDraftPrefs);
  const updatePrefs = (patch: Partial<NewThreadDraftPrefs>) =>
    setPrefs((prev) => {
      const next = { ...prev, ...patch };
      if (typeof localStorage !== "undefined") localStorage.setItem(DRAFT_PREFS_KEY, serializeNewThreadDraftPrefs(next));
      return next;
    });
  const projects = useMemo(
    () => [...new Set((rooms ?? []).map((r) => r.projectName?.trim()).filter((x): x is string => Boolean(x)))],
    [rooms],
  );
  const devices = useMemo(() => {
    const out = [{ id: "cloud", label: "Cloud", live: formatDeviceLiveness(true, null, true) }];
    for (const h of huts ?? []) out.push({ id: h.machine, label: h.label, live: formatDeviceLiveness(h.online, null, false) });
    for (const [id, err] of Object.entries(machines ?? {})) {
      if (!out.some((d) => d.id === id)) out.push({ id, label: id, live: formatDeviceLiveness(err === null, null, false) });
    }
    return out;
  }, [huts, machines]);
  const deviceLabel = devices.find((d) => d.id === (prefs.deviceId ?? "cloud"))?.label ?? prefs.deviceId ?? "Cloud";

  return (
    <div
      data-testid="ask-home-target-pills"
      className="flex flex-wrap items-center gap-1 border-t border-[var(--eh-border-subtle)] px-[8px] py-[4px]"
    >
      <DropdownMenu
        aria-label="Choose project folder"
        items={[
          { id: "any", label: "Any folder", onSelect: () => updatePrefs({ projectPath: null }) },
          ...projects.map((p) => ({ id: p, label: p, onSelect: () => updatePrefs({ projectPath: p }) })),
        ]}
        trigger={({ toggle, ...aria }) => (
          <button type="button" data-testid="new-thread-pill-project" onClick={toggle} className={buttonClass} {...aria}>
            <Icon name="folder" className="h-3.5 w-3.5" />
            <span className="truncate">{baseName(prefs.projectPath)}</span>
          </button>
        )}
      />
      <DropdownMenu
        aria-label="Choose device"
        items={[
          ...devices.map((d) => ({
            id: d.id,
            label: `${d.label} · ${d.live}`,
            onSelect: () => updatePrefs({ deviceId: d.id === "cloud" ? null : d.id }),
          })),
          {
            id: "add-device",
            label: "+ Add a device",
            onSelect: () => store.getState().navigate({ kind: "machines" }),
          },
        ]}
        trigger={({ toggle, ...aria }) => (
          <button type="button" data-testid="new-thread-pill-device" onClick={toggle} className={buttonClass} {...aria}>
            <Icon name={prefs.deviceId ? "laptop" : "cloud"} className="h-3.5 w-3.5" />
            <span className="truncate">{deviceLabel}</span>
          </button>
        )}
      />
      <button
        type="button"
        data-testid="new-thread-pill-worktree"
        aria-pressed={prefs.worktree}
        onClick={() => updatePrefs({ worktree: !prefs.worktree })}
        className={cn(buttonClass, prefs.worktree && "bg-[var(--eh-selected-bg)] text-[var(--eh-text)]")}
      >
        <Icon name="git-branch" className="h-3.5 w-3.5" />
        <span>Own copy</span>
      </button>
    </div>
  );
}
