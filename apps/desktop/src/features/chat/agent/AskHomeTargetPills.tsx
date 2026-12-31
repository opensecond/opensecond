import { useMemo, useState } from "react";
import {
  formatDeviceLiveness,
  parseNewThreadDraftPrefs,
  serializeNewThreadDraftPrefs,
  type NewThreadDraftPrefs,
} from "@opensecond/client-sync/modelPicker";
import type { RoomRow } from "@/api/types.ts";
import { Button, Dialog, DropdownMenu, Icon, Input, cn } from "@/design-system/index.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";

export const DRAFT_PREFS_KEY = "opensecond:new-thread-prefs";

export function readDraftPrefs(): NewThreadDraftPrefs {
  return parseNewThreadDraftPrefs(typeof localStorage !== "undefined" ? localStorage.getItem(DRAFT_PREFS_KEY) : null);
}

export function writeDraftPrefs(prefs: NewThreadDraftPrefs): void {
  if (typeof localStorage !== "undefined") {
    localStorage.setItem(DRAFT_PREFS_KEY, serializeNewThreadDraftPrefs(prefs));
  }
}

const baseName = (p: string | null): string => p?.split(/[\\/]/).filter(Boolean).pop() ?? "Any folder";

export interface AskHomeTargetPillsProps {
  rooms?: readonly RoomRow[];
  buttonClass: string;
  prefs?: NewThreadDraftPrefs;
  onChange?: (next: NewThreadDraftPrefs) => void;
  /** Optional extra control placed inside the strip (for example, the draft model & effort pill). */
  trailing?: React.ReactNode;
}

/** Remembered 3-pill strip (Project · Device · Own copy) lazy-loaded out of Entry JS. */
export default function AskHomeTargetPills({ rooms, buttonClass, prefs: controlledPrefs, onChange, trailing }: AskHomeTargetPillsProps) {
  const store = useWorkspaceStoreApi();
  const huts = useWorkspace((s) => s.runtime.target?.huts);
  const machines = useWorkspace((s) => s.state?.machines);
  const stateProjects = useWorkspace((s) => s.state?.projects);
  const [localPrefs, setLocalPrefs] = useState<NewThreadDraftPrefs>(readDraftPrefs);
  const [customOpen, setCustomOpen] = useState(false);
  const [customPath, setCustomPath] = useState("");

  const prefs = controlledPrefs ?? localPrefs;
  const updatePrefs = (patch: Partial<NewThreadDraftPrefs>) => {
    const next = { ...prefs, ...patch };
    writeDraftPrefs(next);
    if (onChange) onChange(next);
    else setLocalPrefs(next);
  };

  const projects = useMemo(
    () => [
      ...new Set(
        [...(stateProjects ?? []).map((p) => p.name), ...(rooms ?? []).map((r) => r.projectName)]
          .map((v) => v?.trim())
          .filter((v): v is string => Boolean(v)),
      ),
    ],
    [rooms, stateProjects],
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

  const commitCustomPath = () => {
    const trimmed = customPath.trim();
    updatePrefs({ projectPath: trimmed || null });
    setCustomOpen(false);
  };

  return (
    <>
      <div
        data-testid="ask-home-target-pills"
        className="flex flex-wrap items-center gap-1 border-t border-[var(--eh-border-subtle)] px-[8px] py-[4px]"
      >
        <DropdownMenu
          aria-label="Choose project folder"
          items={[
            { id: "any", label: "Any folder", onSelect: () => updatePrefs({ projectPath: null }) },
            ...projects.map((p) => ({ id: p, label: p, onSelect: () => updatePrefs({ projectPath: p }) })),
            { kind: "separator" as const, id: "sep-custom" },
            {
              id: "custom-folder",
              label: "Custom folder path…",
              icon: <Icon name="folder-plus" className="h-3.5 w-3.5" />,
              onSelect: () => {
                setCustomPath(prefs.projectPath ?? "");
                setCustomOpen(true);
              },
            },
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
        {trailing}
      </div>

      <Dialog
        open={customOpen}
        onOpenChange={setCustomOpen}
        title="Folder path"
        footer={
          <div className="flex justify-end gap-2">
            <Button size="sm" variant="ghost" onClick={() => setCustomOpen(false)}>
              Cancel
            </Button>
            <Button size="sm" variant="primary" onClick={commitCustomPath}>
              Use
            </Button>
          </div>
        }
      >
        <Input
          label="Path"
          data-testid="new-thread-custom-folder-input"
          value={customPath}
          onChange={(e) => setCustomPath(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter") {
              e.preventDefault();
              commitCustomPath();
            }
          }}
          placeholder="e.g. ~/code/my-app"
        />
      </Dialog>
    </>
  );
}
