import { useCallback, useEffect, useMemo, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import { PHASE_ROUTE_META, type DesktopRoute, type RouteKind, type SettingsPane } from "@/app/routes.ts";
import { CastTile, Dialog, Icon, InitialsTile, cn, useTheme, type IconName } from "@/design-system/index.ts";
import { openThreadInPane } from "@/features/chat/sidebar/openThread.ts";
import { RoomIconBadge } from "@/features/notifications/RoomIconBadge.tsx";
import { useWarmDemo } from "@/state/warmDemo.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { PluginSlot } from "@/plugins/PluginSlot.tsx";
import { listSidebarRooms } from "./sidebarRooms.ts";
import type { RecallDemo, RecallDemoRow } from "./spotlightRecallDemo.ts";
import "./spotlight.css";

interface SpotlightEntry {
  id: string;
  section: "Channels" | "Commands" | "Tasks" | "Projects & Goals" | "Views";
  label: string;
  subtitle?: string;
  badge?: string;
  icon: ReactNode;
  run: () => void;
}

const SECTION_ORDER: SpotlightEntry["section"][] = ["Channels", "Commands", "Tasks", "Projects & Goals", "Views"];

/** How each group reads in Search & Recall (W4.4). */
const SECTION_LABEL: Record<SpotlightEntry["section"], string> = {
  Channels: "Chats",
  Commands: "Commands",
  Tasks: "Tasks",
  "Projects & Goals": "Projects & goals",
  Views: "Pages",
};

/** The filter pills. Notes, People and Files need Recall's own search, which only the preview draws for now. */
type RecallFilter = "all" | "chats" | "notes" | "tasks" | "people" | "files";
const LIVE_FILTERS: readonly RecallFilter[] = ["all", "chats", "tasks"];
const DEMO_FILTERS: readonly RecallFilter[] = ["all", "chats", "notes", "tasks", "people", "files"];
const FILTER_LABEL: Record<RecallFilter, string> = {
  all: "All",
  chats: "Chats",
  notes: "Notes",
  tasks: "Tasks",
  people: "People",
  files: "Files",
};

function inFilter(section: SpotlightEntry["section"], filter: RecallFilter): boolean {
  if (filter === "all") return true;
  if (filter === "chats") return section === "Channels";
  if (filter === "tasks") return section === "Tasks" || section === "Projects & Goals";
  return false;
}

function demoRowInFilter(row: RecallDemoRow, filter: RecallFilter): boolean {
  return filter === "all" || row.kind === filter;
}

/** Marks the words you typed (or the frame's phrase) in a result line. */
function Marked({ text, phrase, query }: { text: string; phrase?: string; query: string }) {
  const needles = phrase
    ? [phrase]
    : query
        .toLowerCase()
        .split(/\s+/)
        .filter((w) => w.length >= 3);
  if (needles.length === 0) return <>{text}</>;
  const escaped = needles.map((n) => n.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"));
  const parts = text.split(new RegExp(`(${escaped.join("|")})`, "gi"));
  return <>{parts.map((part, i) => (i % 2 === 1 ? <mark key={i}>{part}</mark> : part))}</>;
}

function DemoFace({ face }: { face: RecallDemoRow["face"] }) {
  if ("role" in face) return <CastTile role={face.role} size={32} radius={10} />;
  if ("initials" in face) return <InitialsTile name={face.initials.split("").join(" ")} size={32} radius={16} />;
  return (
    <span className="sp-tl" aria-hidden="true">
      <Icon name={face.icon} className="h-4 w-4" />
    </span>
  );
}

function fuzzyMatch(query: string, haystacks: readonly (string | undefined | null)[]): boolean {
  if (!query) return true;
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  const joined = haystacks.filter(Boolean).join(" ").toLowerCase();
  return words.every((w) => joined.includes(w));
}

export interface SpotlightDialogProps {
  isMac: boolean;
  devToolsEnabled?: boolean;
}

/** `Cmd/Ctrl+K` quick-jump spotlight palette across rooms, commands, tasks, projects, and views. */
export function SpotlightDialog({ isMac, devToolsEnabled = false }: SpotlightDialogProps) {
  const store = useWorkspaceStoreApi();
  const open = useWorkspace((s) => s.spotlightOpen);
  const state = useWorkspace((s) => s.state);
  const roomNotificationsByRoom = useWorkspace((s) => s.roomNotificationsByRoom);
  const busySendMode = useWorkspace((s) => s.busySendMode);
  const showContextIndicator = useWorkspace((s) => s.showContextIndicator);
  const developerMode = useWorkspace((s) => s.developerMode);
  const { scheme, setAppearance } = useTheme();

  const [query, setQuery] = useState("");
  const [selectedIdx, setSelectedIdx] = useState(0);
  const inputRef = useRef<HTMLInputElement | null>(null);
  const listRef = useRef<HTMLDivElement | null>(null);
  const [filter, setFilter] = useState<RecallFilter>("all");
  const demo = useWarmDemo();
  const [recallDemo, setRecallDemo] = useState<RecallDemo | null>(null);
  const spaces = useWorkspace((s) => s.spaces);
  const activeSpaceId = useWorkspace((s) => s.activeSpaceId);

  // The preview's Recall answer loads only when the preview asks for it.
  useEffect(() => {
    if (!demo || !open || recallDemo) return;
    let live = true;
    import("./spotlightRecallDemo.ts")
      .then((m) => {
        if (live) setRecallDemo(m.RECALL_DEMO);
      })
      .catch(() => undefined);
    return () => {
      live = false;
    };
  }, [demo, open, recallDemo]);

  useEffect(() => {
    if (!open) return undefined;
    setQuery("");
    setSelectedIdx(0);
    setFilter("all");
    const id = requestAnimationFrame(() => inputRef.current?.focus());
    return () => cancelAnimationFrame(id);
  }, [open]);

  const close = useCallback(() => store.getState().setSpotlightOpen(false), [store]);

  const allItems = useMemo<SpotlightEntry[]>(() => {
    const items: SpotlightEntry[] = [];
    for (const room of state?.rooms ?? []) {
      items.push({
        id: `room-${room.id}`,
        section: "Channels",
        label: room.name,
        subtitle: room.doing ?? (room.unread > 0 ? `${room.unread} unread` : "Channel"),
        badge: room.busy ? "Active" : undefined,
        icon: (
          <RoomIconBadge
            icon={(roomNotificationsByRoom[room.id] ?? room.notifications ?? null)?.icon}
            roomName={room.name}
            roomKey={String(room.id)}
            size="xs"
          />
        ),
        run: () => {
          store.getState().selectRoom(room.id);
          close();
        },
      });
    }

    items.push(
      {
        id: "cmd-new-task",
        section: "Commands",
        label: "New Task",
        subtitle: "Add a task to your own list",
        icon: <Icon name="plus" className="h-3.5 w-3.5 text-[var(--eh-text)]" />,
        run: () => {
          close();
          store.getState().openTaskLauncher({ mode: "create" });
        },
      },
      {
        id: "cmd-run-task-on-device",
        section: "Commands",
        label: "Run on Device",
        subtitle: "Start agent work on one of your devices, in a channel, folder or worktree",
        icon: <Icon name="laptop" className="h-3.5 w-3.5 text-[var(--eh-text)]" />,
        run: () => {
          close();
          store.getState().openTaskLauncher({ mode: "run" });
        },
      },
      {
        id: "cmd-sidebar",
        section: "Commands",
        label: "Toggle sidebar",
        subtitle: "Collapse or reveal the navigation sidebar",
        badge: isMac ? "⌘\\" : "Ctrl+\\",
        icon: <Icon name="panel-left" className="h-3.5 w-3.5 text-[var(--eh-text-muted)]" />,
        run: () => {
          store.getState().toggleSidebar();
          close();
        },
      },
      {
        id: "cmd-theme",
        section: "Commands",
        label: scheme === "dark" ? "Switch to Morning" : "Switch to Evening",
        subtitle: "Morning is light, Evening is dark",
        icon:
          scheme === "dark" ? (
            <Icon name="sun" className="h-3.5 w-3.5 text-[var(--eh-text-muted)]" />
          ) : (
            <Icon name="moon" className="h-3.5 w-3.5 text-[var(--eh-text-muted)]" />
          ),
        run: () => {
          const next = scheme === "dark" ? "light" : "dark";
          setAppearance(next);
          store
            .getState()
            .syncThemeToServer({ appearance: next })
            .catch(() => undefined);
          close();
        },
      },
      {
        id: "cmd-busy-mode",
        section: "Commands",
        label: `Message queue mode: ${busySendMode === "interrupt" ? "Switch to Queue" : "Switch to Interrupt & send"}`,
        subtitle: "Control what Enter does while an answer is streaming",
        icon: <Icon name="command" className="h-3.5 w-3.5 text-[var(--eh-text-muted)]" />,
        run: () => {
          store
            .getState()
            .setBusySendMode(busySendMode === "interrupt" ? "queue" : "interrupt")
            .catch(() => undefined);
          close();
        },
      },
      {
        id: "cmd-context-indicator",
        section: "Commands",
        label: `Context indicator: ${showContextIndicator ? "Hide" : "Show"}`,
        subtitle: "Toggle the compact context window ring in the composer",
        icon: <Icon name="command" className="h-3.5 w-3.5 text-[var(--eh-text-muted)]" />,
        run: () => {
          store
            .getState()
            .setShowContextIndicator(!showContextIndicator)
            .catch(() => undefined);
          close();
        },
      },
      {
        id: "cmd-connect",
        section: "Commands",
        label: "Connect or switch device…",
        subtitle: "Open device pairing and local service settings",
        icon: <Icon name="plug-zap" className="h-3.5 w-3.5 text-[var(--eh-text-muted)]" />,
        run: () => {
          store.getState().navigate({ kind: "connect" });
          close();
        },
      },
      ...(devToolsEnabled
        ? [
            {
              id: "cmd-gallery",
              section: "Commands" as const,
              label: "Open Design System Gallery",
              subtitle: "Inspect semantic tokens and interactive components",
              icon: <Icon name="palette" className="h-3.5 w-3.5 text-[var(--eh-text)]" />,
              run: () => {
                store.getState().navigate({ kind: "gallery" });
                close();
              },
            },
          ]
        : []),
    );

    for (const issue of state?.issues ?? []) {
      items.push({
        id: `task-${issue.id}`,
        section: "Tasks",
        label: `${issue.key} · ${issue.title}`,
        subtitle: issue.project ?? issue.status,
        badge: issue.status,
        icon: <Icon name="check-square" className="h-3.5 w-3.5 text-[var(--eh-text-muted)]" />,
        run: () => {
          openThreadInPane(store, { kind: "task", taskId: issue.id });
          close();
        },
      });
    }

    for (const project of state?.projects ?? []) {
      items.push({
        id: `project-${project.id}`,
        section: "Projects & Goals",
        label: project.name,
        subtitle: `${project.open} open tasks · ${project.status}`,
        icon: <Icon name="folder-kanban" className="h-3.5 w-3.5 text-[var(--eh-text-muted)]" />,
        run: () => {
          store.getState().navigate({ kind: "project", projectId: project.id });
          close();
        },
      });
    }

    for (const goal of state?.goals ?? []) {
      items.push({
        id: `goal-${goal.id}`,
        section: "Projects & Goals",
        label: goal.title,
        subtitle: goal.why,
        icon: <Icon name="target" className="h-3.5 w-3.5 text-[var(--eh-text-muted)]" />,
        run: () => {
          store.getState().navigate({ kind: "goal", goalId: goal.id });
          close();
        },
      });
    }

    const emberName = state?.emberName?.name?.trim() || "OpenSecond";
    items.push(
      {
        id: "view-agent-activity",
        section: "Views",
        label: `What ${emberName} is doing`,
        subtitle: "Running and scheduled agent work, across channels",
        icon: <Icon name="activity" className="h-3.5 w-3.5 text-[var(--eh-text-muted)]" />,
        run: () => {
          store.getState().navigate({ kind: "settings", pane: "activity" });
          close();
        },
      },
      {
        id: "view-my-tasks",
        section: "Views",
        label: "Today",
        subtitle: "Your tasks pinned, due today or late",
        icon: <Icon name="sun" className="h-3.5 w-3.5 text-[var(--eh-text-muted)]" />,
        run: () => {
          store.getState().navigate({ kind: "tasks", viewId: "today" });
          close();
        },
      },
    );

    // Settings panes that used to sit in the sidebar: each opens straight to its pane.
    const settingsPanes: Array<{ pane: SettingsPane; label: string; subtitle: string; icon: IconName }> = [
      {
        pane: "connections",
        label: "Connections",
        subtitle: "Connected apps, model accounts, plugins, and integrations.",
        icon: "plug-zap",
      },
      { pane: "devices", label: "Devices & servers", subtitle: "Your home device, paired computers, and pairing codes.", icon: "laptop" },
      {
        pane: "agents",
        label: "Teammates & approvals",
        subtitle: "Teammates and agents, approval policies, trusted approvers.",
        icon: "bot",
      },
      {
        pane: "aboutYou",
        label: "Memory",
        subtitle: "What OpenSecond remembers about you, lessons, and exports.",
        icon: "heart-handshake",
      },
      {
        pane: "activity",
        label: "Activity & scheduled",
        subtitle: "Background jobs, workers, services, watches, and scheduled runs.",
        icon: "activity",
      },
    ];
    for (const entry of settingsPanes) {
      items.push({
        id: entry.pane === "connections" ? "view-connections" : `settings-${entry.pane}`,
        section: "Views",
        label: entry.label,
        subtitle: entry.subtitle,
        icon: <Icon name={entry.icon} className="h-3.5 w-3.5 text-[var(--eh-text-muted)]" />,
        run: () => {
          store.getState().navigate({ kind: "settings", pane: entry.pane });
          close();
        },
      });
    }

    const simpleViews: Array<{ kind: RouteKind; route: DesktopRoute }> = [
      { kind: "needs", route: { kind: "needs" } },
      { kind: "tasks", route: { kind: "tasks" } },
      { kind: "approvals", route: { kind: "approvals" } },
      { kind: "projects", route: { kind: "projects" } },
      { kind: "goals", route: { kind: "goals" } },
      { kind: "people", route: { kind: "people" } },
      { kind: "environment", route: { kind: "environment" } },
      { kind: "report", route: { kind: "report" } },
      { kind: "calendar", route: { kind: "calendar" } },
      { kind: "diary", route: { kind: "diary" } },
      { kind: "note", route: { kind: "note" } },
      { kind: "browser", route: { kind: "browser" } },
      { kind: "onboarding", route: { kind: "onboarding" } },
      { kind: "settings", route: { kind: "settings" } },
      ...(developerMode ? [{ kind: "lab" as const, route: { kind: "lab" as const } }] : []),
    ];
    for (const view of simpleViews) {
      const meta = PHASE_ROUTE_META[view.kind];
      items.push({
        id: `view-${view.kind}`,
        section: "Views",
        label: meta.label,
        subtitle: meta.summary,
        icon:
          view.kind === "settings" ? (
            <Icon name="settings" className="h-3.5 w-3.5 text-[var(--eh-text-muted)]" />
          ) : (
            <Icon name="arrow-right" className="h-3.5 w-3.5 text-[var(--eh-text-muted)]" />
          ),
        run: () => {
          store.getState().navigate(view.route);
          close();
        },
      });
    }

    return items;
  }, [
    state,
    roomNotificationsByRoom,
    isMac,
    scheme,
    busySendMode,
    showContextIndicator,
    setAppearance,
    store,
    close,
    devToolsEnabled,
    developerMode,
  ]);

  const trimmedQuery = query.trim();
  const showRecall = Boolean(
    demo && recallDemo && trimmedQuery.length >= 3 && recallDemo.triggers.some((t) => trimmedQuery.toLowerCase().includes(t)),
  );

  const filtered = useMemo(() => {
    const trimmed = query.trim();
    if (!trimmed) {
      const preferredIds = devToolsEnabled
        ? [
            "room-1",
            "cmd-new-task",
            "cmd-run-task-on-device",
            "view-needs",
            "view-tasks",
            "settings-devices",
            "view-settings",
            "cmd-gallery",
          ]
        : [
            "room-1",
            "cmd-new-task",
            "cmd-run-task-on-device",
            "view-needs",
            "view-tasks",
            "settings-devices",
            "view-note",
            "view-settings",
          ];
      const byId = new Map(allItems.map((item) => [item.id, item]));
      const curated: SpotlightEntry[] = [];
      for (const id of preferredIds) {
        const hit = byId.get(id);
        if (hit) curated.push(hit);
      }
      if (curated.length < 8) {
        for (const item of allItems) {
          if (curated.length >= 8) break;
          if (!curated.some((c) => c.id === item.id)) {
            curated.push(item);
          }
        }
      }
      return curated.slice(0, 8).filter((item) => inFilter(item.section, filter));
    }
    const matched = allItems.filter(
      (item) => inFilter(item.section, filter) && fuzzyMatch(trimmed, [item.label, item.subtitle, item.section, item.badge]),
    );
    return matched.slice(0, 24);
  }, [allItems, devToolsEnabled, filter, query]);

  // In the preview, Recall's answer and what it found come first; the usual results follow.
  const demoRows = useMemo<{ label: string; rows: RecallDemoRow[] }[]>(
    () =>
      showRecall && recallDemo
        ? recallDemo.groups
            .map((g) => ({ label: g.label, rows: g.rows.filter((r) => demoRowInFilter(r, filter)) }))
            .filter((g) => g.rows.length > 0)
        : [],
    [filter, recallDemo, showRecall],
  );
  const demoFlat = useMemo(() => demoRows.flatMap((g) => g.rows), [demoRows]);
  const shownCount = demoFlat.length + (showRecall ? 0 : filtered.length);
  const safeIdx = shownCount === 0 ? -1 : Math.min(selectedIdx, shownCount - 1);

  useEffect(() => {
    if (!open || safeIdx < 0) return;
    const el = listRef.current?.querySelector<HTMLElement>(`[data-spotlight-idx="${safeIdx}"]`);
    el?.scrollIntoView?.({ block: "nearest" });
  }, [open, safeIdx]);

  const openDemoRow = (row: RecallDemoRow) => {
    const st = store.getState();
    if (row.open.kind === "person") st.navigate({ kind: "person", personId: row.open.personId });
    else if (row.open.kind === "room") st.selectRoom(row.open.roomId);
    else st.navigate({ kind: row.open.kind });
    close();
  };

  /** ⌘↵: ask the Lead in its own chat, with the question already written. */
  const askLead = () => {
    if (!trimmedQuery) return;
    const st = store.getState();
    const mainId = listSidebarRooms(st.state?.rooms ?? [], st.state?.agents).mainRoom?.id ?? 1;
    st.selectRoom(mainId);
    st.setDraft(mainId, trimmedQuery);
    close();
  };

  const runAt = (idx: number) => {
    if (idx < 0) return;
    if (idx < demoFlat.length) openDemoRow(demoFlat[idx]!);
    else filtered[idx - demoFlat.length]?.run();
  };

  const handleKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    if (e.key === "ArrowDown") {
      e.preventDefault();
      if (shownCount > 0) setSelectedIdx((prev) => (prev + 1) % shownCount);
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      if (shownCount > 0) setSelectedIdx((prev) => (prev - 1 + shownCount) % shownCount);
    } else if (e.key === "Enter") {
      e.preventDefault();
      if (e.metaKey || e.ctrlKey) askLead();
      else runAt(safeIdx);
    }
  };

  const filters = demo ? DEMO_FILTERS : LIVE_FILTERS;
  const scope =
    demo && recallDemo
      ? recallDemo.scope
      : activeSpaceId > 1
        ? (spaces.find((sp) => sp.id === activeSpaceId)?.name ?? "This space")
        : spaces.length > 1
          ? "All spaces"
          : null;

  let runningFlatIdx = demoFlat.length - 1;
  let demoIdx = -1;

  return (
    <Dialog
      open={open}
      onOpenChange={(next) => {
        if (!next) close();
      }}
      size="lg"
      className="eh-palette-enter sp-box"
    >
      <div onKeyDown={handleKeyDown} data-testid="spotlight-dialog" data-look="w4.4" className="flex flex-col">
        <div className="sp-q">
          <Icon name="search" className="h-[18px] w-[18px] shrink-0" aria-hidden="true" />
          <input
            ref={inputRef}
            value={query}
            onChange={(e) => {
              setQuery(e.target.value);
              setSelectedIdx(0);
            }}
            placeholder="Search or ask: chats, notes, tasks, people, files"
            aria-label="Search channels, commands, tasks, projects, and views"
            data-testid="spotlight-input"
          />
          <button type="button" className="sp-ks" aria-label="Close search" onClick={close}>
            esc
          </button>
        </div>

        <div className="sp-f">
          <div role="radiogroup" aria-label="Search in" className="sp-seg" data-testid="spotlight-filters">
            {filters.map((f) => (
              <button
                key={f}
                type="button"
                role="radio"
                aria-checked={filter === f}
                data-testid={`spotlight-filter-${f}`}
                onClick={() => {
                  setFilter(f);
                  setSelectedIdx(0);
                  inputRef.current?.focus();
                }}
              >
                {FILTER_LABEL[f]}
              </button>
            ))}
          </div>
          {scope && (
            <span className="sp-xs ml-auto" data-testid="spotlight-scope">
              {scope}
            </span>
          )}
        </div>

        {showRecall && recallDemo && filter === "all" && (
          <section aria-label="Answer" data-testid="spotlight-answer" className="sp-ans">
            <div className="flex items-center gap-2.5">
              <CastTile role="lead" size={24} radius={7} />
              <b className="text-list">Answer</b>
              <span className="sp-xs">{recallDemo.answer.from}</span>
            </div>
            <p>{recallDemo.answer.parts.map((part, i) => (part.bold ? <b key={i}>{part.text}</b> : <span key={i}>{part.text}</span>))}</p>
            <div className="mt-2.5 flex flex-wrap gap-1.5">
              {recallDemo.sources.map((src) => (
                <span key={src.label} className="sp-src">
                  <Icon name={src.icon} className="h-3.5 w-3.5" aria-hidden="true" />
                  {src.label}
                </span>
              ))}
            </div>
          </section>
        )}

        <div ref={listRef} className="sp-list" role="listbox" aria-label="Spotlight results">
          {demoRows.map((g) => (
            <div key={g.label}>
              <div className="sp-lbl">{g.label}</div>
              {g.rows.map((row) => {
                demoIdx += 1;
                const idx = demoIdx;
                const active = idx === safeIdx;
                return (
                  <button
                    key={row.id}
                    type="button"
                    role="option"
                    aria-selected={active}
                    data-spotlight-idx={idx}
                    data-testid={`spotlight-recall-${row.id}`}
                    onMouseEnter={() => setSelectedIdx(idx)}
                    onClick={() => openDemoRow(row)}
                    className="sp-row"
                  >
                    <DemoFace face={row.face} />
                    <span className="min-w-0 flex-1">
                      <b>{row.title}</b>
                      <small>
                        <Marked text={row.detail} phrase={row.hl} query="" />
                      </small>
                    </span>
                    <span className="sp-xs">{active && !row.meta ? "↵" : row.meta}</span>
                  </button>
                );
              })}
            </div>
          ))}

          {!showRecall &&
            (filtered.length === 0 ? (
              <div className="px-4 py-8 text-center text-list text-[var(--eh-text-faint)]">
                {trimmedQuery ? `No matches for “${trimmedQuery}”.` : "Nothing here yet."}
              </div>
            ) : (
              SECTION_ORDER.map((section) => {
                const entries = filtered.filter((item) => item.section === section);
                if (entries.length === 0) return null;
                return (
                  <div key={section}>
                    <div className="sp-lbl">{SECTION_LABEL[section]}</div>
                    {entries.map((item) => {
                      runningFlatIdx += 1;
                      const idx = runningFlatIdx;
                      const active = idx === safeIdx;
                      return (
                        <button
                          key={item.id}
                          type="button"
                          role="option"
                          aria-selected={active}
                          data-spotlight-idx={idx}
                          onMouseEnter={() => setSelectedIdx(idx)}
                          onClick={item.run}
                          className="sp-row"
                        >
                          <span className="sp-tl" aria-hidden="true">
                            {item.icon}
                          </span>
                          <span className="min-w-0 flex-1">
                            <b>
                              <Marked text={item.label} query={trimmedQuery} />
                            </b>
                            {item.subtitle && (
                              <small>
                                <Marked text={item.subtitle} query={trimmedQuery} />
                              </small>
                            )}
                          </span>
                          <span className="sp-xs">{item.badge ?? (active ? "↵" : "")}</span>
                        </button>
                      );
                    })}
                  </div>
                );
              })
            ))}
          {trimmedQuery.length > 0 && <PluginSlot slot="command.palette" context={{ query, onClose: close }} className="mt-2" />}
        </div>

        <div className="sp-ft">
          <span className="sp-xs flex items-center gap-1">
            <span className="sp-ks">↑</span> <span className="sp-ks">↓</span> move
          </span>
          <span className="sp-xs flex items-center gap-1">
            <span className="sp-ks">↵</span> open
          </span>
          <button
            type="button"
            data-testid="spotlight-ask"
            disabled={!trimmedQuery}
            onClick={askLead}
            className={cn("sp-xs flex items-center gap-1", trimmedQuery && "hover:text-[var(--eh-text)]")}
          >
            <span className="sp-ks">{isMac ? "⌘↵" : "Ctrl+↵"}</span> ask OpenSecond
          </button>
          <span className="sp-xs ml-auto">Recall searches chats, notes, tasks, people and files</span>
          <span className="sr-only" aria-live="polite">
            {shownCount} shown
          </span>
        </div>
      </div>
    </Dialog>
  );
}
