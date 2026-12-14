import type { ReactNode } from "react";
import { Icon, LivingEmberMark, Tooltip, cn } from "@/design-system/index.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { listSidebarRooms } from "./sidebarRooms.ts";
import { SPACES_RAIL_PX, TOP_STRIP_PX, useEmberBusy, type Space, type Spaces } from "./spaces.ts";

/** Pages that aren't a place to come back to in Personal. */
const NOT_A_PLACE: ReadonlySet<string> = new Set(["settings", "onboarding", "connect", "gallery"]);

interface SpaceButtonProps {
  label: string;
  active: boolean;
  /** Something in it needs you: one quiet dot, never a count. */
  alert?: boolean;
  dimmed?: boolean;
  testId: string;
  onClick: () => void;
  children: ReactNode;
}

/** One 32px squircle; the Space you are in carries a pill on the window's edge. */
function SpaceButton({ label, active, alert = false, dimmed = false, testId, onClick, children }: SpaceButtonProps) {
  return (
    <div className="relative flex w-full shrink-0 justify-center">
      {active && (
        <span
          aria-hidden="true"
          className="absolute left-0 rounded-full bg-[var(--eh-focal)]"
          style={{ top: 7, height: 18, width: 3, borderTopLeftRadius: 0, borderBottomLeftRadius: 0 }}
        />
      )}
      <Tooltip content={alert ? `${label} · Needs you` : label} side="right" delayMs={300}>
        <button
          type="button"
          aria-label={alert ? `${label}, needs you` : label}
          aria-current={active ? "true" : undefined}
          data-testid={testId}
          onClick={onClick}
          className={cn(
            "relative flex h-8 w-8 items-center justify-center rounded-[10px] border text-list font-semibold transition-colors duration-100",
            "focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-[var(--eh-focus-ring)]",
            active
              ? "border-[var(--eh-border-default)] bg-[var(--eh-surface)] text-[var(--eh-text)]"
              : "border-transparent bg-[var(--eh-control-fill)] text-[var(--eh-text-muted)] hover:bg-[var(--eh-control-fill-hover)] hover:text-[var(--eh-text)]",
            dimmed && "opacity-65",
          )}
        >
          {children}
          {alert && (
            <span
              aria-hidden="true"
              data-testid={`${testId}-alert`}
              className="absolute rounded-full bg-[var(--eh-status-warning)]"
              style={{ top: -2, right: -2, width: 8, height: 8, boxShadow: "0 0 0 2px var(--eh-desktop-sidebar)" }}
            />
          )}
        </button>
      </Tooltip>
    </div>
  );
}

export interface SpacesRailProps extends Spaces {
  /** The Space you are in (null: Personal). */
  active: Space | null;
  /** Kept mounted but out of reach while Settings covers the window. */
  hidden: boolean;
}

/**
 * The far-left Spaces rail (46px): Personal, then one Space per external agent, and a quiet + to set up another. It starts
 * below the top strip, clear of the window buttons. With the sidebar folded it is all that stays; the Space you are in
 * then opens the sidebar again.
 */
export function SpacesRail({ spaces, spaceOf, active, hidden }: SpacesRailProps) {
  const store = useWorkspaceStoreApi();
  const sidebarOpen = useWorkspace((s) => s.sidebarOpen);
  const emberBusy = useEmberBusy();

  // Personal comes back where you left it; an agent's Space opens on its chat.
  const toPersonal = () => {
    const s = store.getState();
    const left = s.history.findLast((r) => !NOT_A_PLACE.has(r.kind) && spaceOf(r) === null);
    s.navigate(left ?? { kind: "room", roomId: listSidebarRooms(s.state?.rooms ?? [], s.state?.agents).mainRoom?.id ?? 1 });
  };
  const openSidebar = () => store.getState().setSidebarOpen(true);

  return (
    <nav
      aria-label="Spaces"
      data-testid="spaces-rail"
      inert={hidden || undefined}
      style={{ width: SPACES_RAIL_PX }}
      className={cn("flex h-full shrink-0 flex-col", hidden && "invisible")}
    >
      <div className="eh-drag-region shrink-0" style={{ height: TOP_STRIP_PX }} aria-hidden="true" />
      <div
        className={cn("flex min-h-0 flex-1 flex-col items-center gap-2 pb-2", sidebarOpen && "border-r border-[var(--eh-border-light)]")}
      >
        <div className="flex min-h-0 w-full flex-1 flex-col gap-2 overflow-y-auto pt-2" style={{ scrollbarWidth: "none" }}>
          <SpaceButton label="Personal" testId="space-personal" active={!active} onClick={active ? toPersonal : openSidebar}>
            <LivingEmberMark size={18} state={emberBusy ? "working" : "idle"} />
          </SpaceButton>
          {spaces.map(({ agent, room, needs, blocked }) => {
            const current = active?.agent.id === agent.id;
            return (
              <SpaceButton
                key={agent.id}
                label={agent.name}
                testId={`space-${agent.id}`}
                active={current}
                alert={needs > 0 || blocked}
                dimmed={!agent.enabled}
                onClick={current ? openSidebar : () => store.getState().navigate({ kind: "room", roomId: room.id })}
              >
                {(Array.from(agent.name.trim())[0] ?? "?").toUpperCase()}
              </SpaceButton>
            );
          })}
        </div>
        <Tooltip content="Add an agent" side="right" delayMs={300}>
          <button
            type="button"
            aria-label="Add an agent"
            data-testid="space-add"
            onClick={() => store.getState().navigate({ kind: "settings", pane: "agents" })}
            className="flex h-8 w-8 shrink-0 items-center justify-center rounded-[10px] text-[var(--eh-text-faint)] transition-colors duration-100 hover:bg-[var(--eh-nav-hover)] hover:text-[var(--eh-text)] focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-[var(--eh-focus-ring)]"
          >
            <Icon name="plus" className="h-4 w-4" aria-hidden="true" />
          </button>
        </Tooltip>
      </div>
    </nav>
  );
}
