import { useMemo, useRef, useState } from "react";
import { CastGroupTile, CastTile, Icon, InitialsTile, type TeammateRole } from "@/design-system/index.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { useUnifiedRows, type UnifiedRow } from "./UnifiedSidebar.tsx";
import "./collapsedRail.css";

function PeekFace({ face }: { face: UnifiedRow["face"] }) {
  if (face.kind === "teammate") return <CastTile role={face.role} size={34} radius={10} />;
  if (face.kind === "group") return <CastGroupTile roles={face.roles} size={34} radius={10} />;
  return <InitialsTile name={face.name} size={34} radius={10} />;
}

/**
 * The folded sidebar (W5.2): a 60px rail with Show sidebar, New, Search, the Space's team and you. Resting on the team
 * peeks at the first few chats without opening the sidebar; moving away hides it, and ⌘\ pins the sidebar back.
 */
export function CollapsedSidebarRail({ isMac }: { isMac: boolean }) {
  const store = useWorkspaceStoreApi();
  const ownerName = useWorkspace((s) => s.ownerName);
  const rows = useUnifiedRows();
  const [peek, setPeek] = useState(false);
  const hideTimer = useRef<number | null>(null);
  const roles = useMemo<TeammateRole[]>(() => {
    const out: TeammateRole[] = [];
    for (const r of rows) {
      if (r.face.kind === "teammate" && r.face.role !== "lead" && !out.includes(r.face.role)) out.push(r.face.role);
    }
    return out.slice(0, 3);
  }, [rows]);
  const waiting = rows.some((r) => r.waiting > 0);
  const shortcut = isMac ? "⌘\\" : "Ctrl+\\";
  const me = (ownerName?.trim() || "You").slice(0, 1).toUpperCase();

  const show = () => {
    if (hideTimer.current !== null) window.clearTimeout(hideTimer.current);
    hideTimer.current = null;
    setPeek(true);
  };
  const hide = () => {
    if (hideTimer.current !== null) window.clearTimeout(hideTimer.current);
    hideTimer.current = window.setTimeout(() => setPeek(false), 450);
  };

  return (
    <aside data-testid="collapsed-sidebar-rail" aria-label="Sidebar" className={isMac ? "rail mac eh-no-drag" : "rail eh-no-drag"}>
      <button
        type="button"
        className="rail-ib on"
        data-testid="strip-open-sidebar"
        aria-label="Open sidebar"
        title={`Show sidebar (${shortcut})`}
        onClick={() => store.getState().setSidebarOpen(true)}
      >
        <Icon name="panel-left" aria-hidden="true" className="h-4 w-4" />
      </button>
      <button
        type="button"
        className="rail-ib"
        aria-label="New chat"
        title="New chat"
        onClick={() => store.getState().openTaskLauncher({ mode: "create" })}
      >
        <Icon name="plus" aria-hidden="true" className="h-4 w-4" />
      </button>
      <button type="button" className="rail-ib" aria-label="Search" title="Search" onClick={() => store.getState().setSpotlightOpen(true)}>
        <Icon name="search" aria-hidden="true" className="h-4 w-4" />
      </button>
      <span aria-hidden="true" className="rail-sep" />
      <div onMouseEnter={show} onMouseLeave={hide} onFocus={show} onBlur={hide}>
        <button
          type="button"
          className="rail-team"
          data-testid="rail-peek-trigger"
          aria-label={waiting ? "Peek at your chats: something waits for your yes" : "Peek at your chats"}
          aria-expanded={peek}
          onClick={() => setPeek((v) => !v)}
          onKeyDown={(e) => {
            if (e.key === "Escape") setPeek(false);
          }}
        >
          {roles.length > 0 ? <CastGroupTile roles={roles} size={34} radius={10} /> : <CastTile role="lead" size={34} radius={10} />}
          {waiting && <i aria-hidden="true" />}
        </button>
        {peek && rows.length > 0 && (
          <div role="dialog" aria-label="Peek" data-testid="rail-peek" className="peek">
            <div className="peek-h">
              <b>Peek</b>
              <span>move away to hide</span>
            </div>
            {rows.slice(0, 4).map((row) => (
              <button
                key={row.key}
                type="button"
                className="peek-row"
                onClick={() => {
                  setPeek(false);
                  store.getState().selectRoom(row.room.id);
                }}
              >
                <PeekFace face={row.face} />
                <div>
                  <b>
                    <span className="truncate">{row.label}</span>
                    {row.waiting > 0 && <i aria-label="Waits for your yes" role="img" />}
                  </b>
                  {row.subtitle && <p className={row.waiting > 0 ? "w" : undefined}>{row.subtitle}</p>}
                </div>
              </button>
            ))}
            <div className="peek-f">
              <kbd>{isMac ? "⌘\\" : "Ctrl \\"}</kbd> pins the sidebar back
            </div>
          </div>
        )}
      </div>
      <button
        type="button"
        className="rail-me"
        aria-label="You: settings"
        title="Settings"
        onClick={() => store.getState().navigate({ kind: "settings" })}
      >
        {me}
      </button>
    </aside>
  );
}
