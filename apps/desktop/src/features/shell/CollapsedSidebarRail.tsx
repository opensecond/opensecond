import { Suspense, lazy, useMemo, useRef, useState } from "react";
import { CastGroupTile, CastTile, Icon, InitialsTile, type TeammateRole } from "@/design-system/index.ts";
import { IssueEmblem, TeammateFaceRing } from "@/features/issues/IssueIcons.tsx";
import { buildTeammateRings, type RingIssue } from "@/features/issues/ringsModel.ts";
import { openRoomSidebarThread } from "@/features/chat/sidebar/roomSidebarStore.ts";
import { ProviderGlyph } from "@/features/providers/ProviderGlyph.tsx";
import { DecoratedAvatarHost, useAvatarDecorators, type DesktopAvatarDecoratorContext } from "@/plugins/contributionSockets.tsx";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { useWorkspaceSpaces } from "./spaces.ts";
import { useUnifiedRows, type UnifiedRow } from "./UnifiedSidebar.tsx";
import "./collapsedRail.css";

const LazyTeammateIssuesPopover = lazy(() =>
  import("@/features/issues/TeammateIssuesPopover.tsx").then((m) => ({ default: m.TeammateIssuesPopover })),
);

function PeekFace({ face }: { face: UnifiedRow["face"] }) {
  if (face.kind === "issues") {
    return (
      <span
        aria-hidden="true"
        className="grid h-[34px] w-[34px] shrink-0 place-items-center rounded-[10px] bg-[var(--eh-tile)] text-[var(--eh-room-sky)]"
      >
        <IssueEmblem size={19} />
      </span>
    );
  }
  if (face.kind === "model") {
    return (
      <span
        aria-hidden="true"
        className="grid h-[34px] w-[34px] shrink-0 place-items-center rounded-full bg-[var(--eh-tile)] text-[var(--eh-text)]"
      >
        <ProviderGlyph kind={face.provider === "generic" ? "agent" : face.provider} className="h-4 w-4" />
      </span>
    );
  }
  if (face.kind === "teammate") return <CastTile role={face.role} size={34} radius={999} />;
  if (face.kind === "group") return <CastGroupTile roles={face.roles} size={34} radius={10} />;
  return <InitialsTile name={face.name} size={34} radius={10} />;
}

/**
 * The folded sidebar (W5.2): a 60px rail with Show sidebar, New, Search, the Space's team and you. Resting on the team
 * peeks at the first few chats without opening the sidebar; moving away hides it, and ⌘\ pins the sidebar back.
 */
export function CollapsedSidebarRail({ isMac }: { isMac: boolean }) {
  const store = useWorkspaceStoreApi();
  const state = useWorkspace((s) => s.state);
  const ownerName = useWorkspace((s) => s.ownerName);
  const { sharedSpaces, activeSpaceId } = useWorkspaceSpaces();
  const rows = useUnifiedRows();
  const rings = useMemo(
    () => buildTeammateRings(state, activeSpaceId, sharedSpaces.length > 0),
    [state, activeSpaceId, sharedSpaces.length],
  );
  const orderedAgentIds = useMemo(() => rows.map((r) => r.agentId).filter((id): id is string => Boolean(id)), [rows]);
  const avatarDecorators = useAvatarDecorators();
  const [peek, setPeek] = useState(false);
  const [openDecoratorRowKey, setOpenDecoratorRowKey] = useState<string | null>(null);
  const [openRing, setOpenRing] = useState<{
    agentId: string;
    anchorRect: { top: number; left: number; right: number; bottom: number };
    visitedIds: Set<string>;
  } | null>(null);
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
    if (openRing) return;
    if (hideTimer.current !== null) window.clearTimeout(hideTimer.current);
    hideTimer.current = window.setTimeout(() => setPeek(false), 450);
  };

  const peekEdgeOf = (rect: DOMRect) => {
    const peekRight = document.querySelector<HTMLElement>("[data-testid='rail-peek']")?.getBoundingClientRect().right;
    return {
      top: rect.top,
      left: rect.left,
      right: peekRight && peekRight > 0 ? peekRight : rect.right,
      bottom: rect.bottom,
    };
  };

  const handleOpenRing = (agentId: string, rect: DOMRect) => {
    setOpenRing((cur) =>
      cur && cur.agentId === agentId
        ? null
        : {
            agentId,
            anchorRect: peekEdgeOf(rect),
            visitedIds: new Set([agentId]),
          },
    );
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
        aria-label="New thread"
        title="New thread"
        onClick={() => store.getState().navigate({ kind: "newThread", spaceId: activeSpaceId ?? undefined })}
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
            if (e.key === "Escape") {
              setOpenRing(null);
              setPeek(false);
            }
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
            {rows.slice(0, 4).map((row) => {
              const ring = row.agentId ? rings.get(row.agentId) : undefined;
              const hasTeammateRing = row.face.kind === "teammate" && Boolean(row.agentId);
              const decoratorCtx: DesktopAvatarDecoratorContext | null =
                avatarDecorators.length > 0
                  ? { roomId: row.room.id, room: row.room, agentId: row.agentId, label: row.label, surface: "collapsed_rail" }
                  : null;
              const baseFace =
                hasTeammateRing && row.face.kind === "teammate" && row.agentId ? (
                  <TeammateFaceRing
                    role={row.face.role}
                    name={row.label}
                    ring={ring}
                    size="sm"
                    interactive
                    expanded={Boolean(openRing && openRing.agentId === row.agentId)}
                    data-testid={`peek-row-ring-${row.room.id}`}
                    onClick={() => {
                      const btn = document.querySelector<HTMLElement>(`[data-testid="peek-row-ring-${row.room.id}"]`);
                      if (ring && ring.issues.length > 0 && btn) {
                        handleOpenRing(row.agentId!, btn.getBoundingClientRect());
                      } else {
                        setOpenRing(null);
                        setOpenDecoratorRowKey(null);
                        setPeek(false);
                        store.getState().selectRoom(row.room.id);
                      }
                    }}
                  />
                ) : (
                  <PeekFace face={row.face} />
                );
              return (
                <div key={row.key} className="peek-row relative">
                  <DecoratedAvatarHost
                    decorators={avatarDecorators}
                    context={decoratorCtx}
                    popoverOpen={openDecoratorRowKey === row.key}
                    onTogglePopover={() => setOpenDecoratorRowKey((cur) => (cur === row.key ? null : row.key))}
                    onFallbackClick={() => {
                      setOpenRing(null);
                      setPeek(false);
                      store.getState().selectRoom(row.room.id);
                    }}
                    testIdPrefix="peek-"
                  >
                    {baseFace}
                  </DecoratedAvatarHost>
                  <button
                    type="button"
                    data-testid={`peek-row-chat-${row.room.id}`}
                    aria-label={row.subtitle ? `${row.label}: ${row.subtitle}` : row.label}
                    onClick={() => {
                      setOpenRing(null);
                      setOpenDecoratorRowKey(null);
                      setPeek(false);
                      store.getState().selectRoom(row.room.id);
                    }}
                    className="absolute inset-0 z-[1] rounded-[13px] focus-visible:outline-2 focus-visible:outline-offset-[-2px] focus-visible:outline-[var(--eh-focus-ring)]"
                  />
                  <div className="pointer-events-none relative z-[1]">
                    <b>
                      <span className="truncate">{row.label}</span>
                      {row.waiting > 0 && <i aria-label="Waits for your yes" role="img" />}
                    </b>
                    {row.subtitle && <p className={row.waiting > 0 ? "w" : undefined}>{row.subtitle}</p>}
                  </div>
                </div>
              );
            })}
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
      {openRing && (
        <Suspense fallback={null}>
          <LazyTeammateIssuesPopover
            agentId={openRing.agentId}
            anchorRect={openRing.anchorRect}
            orderedAgentIds={orderedAgentIds}
            rings={rings}
            visitedIds={openRing.visitedIds}
            onSelectAgent={(nextAgentId) => {
              setOpenRing((cur) => {
                const visited = new Set(cur?.visitedIds ?? []);
                visited.add(nextAgentId);
                return {
                  agentId: nextAgentId,
                  anchorRect: cur?.anchorRect ?? { top: 120, left: 68, right: 324, bottom: 168 },
                  visitedIds: visited,
                };
              });
            }}
            onOpenChat={(roomId) => {
              setOpenRing(null);
              setPeek(false);
              store.getState().selectRoom(roomId);
            }}
            onOpenThread={(issue: RingIssue) => {
              setOpenRing(null);
              setPeek(false);
              store.getState().selectRoom(issue.channelId ?? issue.chatRoom);
              openRoomSidebarThread(issue.channelId ?? issue.chatRoom, `task:${issue.taskId}`);
            }}
            onClose={(restoreFocus) => {
              const prevId = openRing.agentId;
              setOpenRing(null);
              if (restoreFocus) {
                const row = rows.find((r) => r.agentId === prevId);
                if (row) document.querySelector<HTMLElement>(`[data-testid="peek-row-ring-${row.room.id}"]`)?.focus();
              }
            }}
          />
        </Suspense>
      )}
    </aside>
  );
}
