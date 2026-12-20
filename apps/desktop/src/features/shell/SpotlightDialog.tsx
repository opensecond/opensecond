import { useCallback, useEffect, useMemo, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import { PHASE_ROUTE_META, type DesktopRoute, type RouteKind, type SettingsPane } from "@/app/routes.ts";
import { Badge, Dialog, Icon, IconScope, Input, cn, useTheme, type IconName } from "@/design-system/index.ts";
import { RoomIconBadge } from "@/features/notifications/RoomIconBadge.tsx";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { PluginSlot } from "@/plugins/PluginSlot.tsx";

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

  useEffect(() => {
    if (!open) return undefined;
    setQuery("");
    setSelectedIdx(0);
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
        subtitle: room.doing ?? (room.unread > 0 ? `${room.unread} unread` : "Chat room"),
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
        subtitle: "Start agent work on one of your devices, in a room, folder or worktree",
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
          store.getState().navigate({ kind: "task", taskId: issue.id });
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

    const emberName = state?.emberName?.name?.trim() || "Ember";
    items.push(
      {
        id: "view-agent-activity",
        section: "Views",
        label: `What ${emberName} is doing`,
        subtitle: "Running and scheduled agent work, across rooms",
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
      return curated.slice(0, 8);
    }
    const matched = allItems.filter((item) => fuzzyMatch(trimmed, [item.label, item.subtitle, item.section, item.badge]));
    return matched.slice(0, 24);
  }, [allItems, devToolsEnabled, query]);

  const safeIdx = filtered.length === 0 ? -1 : Math.min(selectedIdx, filtered.length - 1);

  useEffect(() => {
    if (!open || safeIdx < 0) return;
    const el = listRef.current?.querySelector<HTMLElement>(`[data-spotlight-idx="${safeIdx}"]`);
    el?.scrollIntoView?.({ block: "nearest" });
  }, [open, safeIdx]);

  const handleKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    if (e.key === "ArrowDown") {
      e.preventDefault();
      if (filtered.length > 0) setSelectedIdx((prev) => (prev + 1) % filtered.length);
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      if (filtered.length > 0) setSelectedIdx((prev) => (prev - 1 + filtered.length) % filtered.length);
    } else if (e.key === "Enter") {
      e.preventDefault();
      if (safeIdx >= 0 && filtered[safeIdx]) {
        filtered[safeIdx].run();
      }
    }
  };

  let runningFlatIdx = -1;

  return (
    <Dialog
      open={open}
      onOpenChange={(next) => {
        if (!next) close();
      }}
      size="lg"
      className="eh-palette-enter mt-[calc(20vh-1rem)] self-start shadow-2xl! [&>div:last-child]:max-h-none [&>div:last-child]:p-0"
    >
      <div onKeyDown={handleKeyDown} data-testid="spotlight-dialog" className="flex flex-col">
        <div className="border-b border-[var(--eh-border-subtle)] p-2.5">
          <Input
            ref={inputRef}
            value={query}
            onChange={(e) => {
              setQuery(e.target.value);
              setSelectedIdx(0);
            }}
            placeholder="Search channels, commands, tasks, projects, and views…"
            aria-label="Search channels, commands, tasks, projects, and views"
            leading={<Icon name="search" className="h-4 w-4 text-[var(--eh-text-muted)]" />}
            onClear={() => {
              setQuery("");
              setSelectedIdx(0);
              inputRef.current?.focus();
            }}
          />
        </div>

        <div
          ref={listRef}
          className="max-h-[min(420px,55vh)] scroll-py-2 overflow-y-auto overscroll-contain p-2"
          role="listbox"
          aria-label="Spotlight results"
        >
          {filtered.length === 0 ? (
            <div className="px-4 py-8 text-center text-list text-[var(--eh-text-faint)]">No matches for “{query.trim()}”.</div>
          ) : (
            SECTION_ORDER.map((section) => {
              const entries = filtered.filter((item) => item.section === section);
              if (entries.length === 0) return null;
              return (
                <div key={section} className="mb-2 last:mb-0">
                  <div className="px-2.5 py-1 text-micro font-semibold tracking-[0.06em] uppercase text-[var(--eh-text-faint)]">
                    {section}
                  </div>
                  <div className="flex flex-col gap-0.5">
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
                          className={cn(
                            "flex min-h-8 w-full items-center gap-3 rounded-[var(--eh-radius-field)] px-2.5 py-1.5 text-left transition-colors",
                            active
                              ? "bg-[var(--eh-selected-bg)] text-[var(--eh-text)]"
                              : "text-[var(--eh-text-muted)] hover:bg-[var(--eh-hover)] hover:text-[var(--eh-text)]",
                          )}
                        >
                          <span className="shrink-0">
                            <IconScope weight={active ? "duotone" : "regular"}>{item.icon}</IconScope>
                          </span>
                          <div className="flex min-w-0 flex-1 flex-col">
                            <span className="truncate text-list font-medium text-[var(--eh-text)]">{item.label}</span>
                            {item.subtitle && <span className="truncate text-caption text-[var(--eh-text-faint)]">{item.subtitle}</span>}
                          </div>
                          {item.badge && (
                            <Badge tone="neutral" variant="soft">
                              {item.badge}
                            </Badge>
                          )}
                        </button>
                      );
                    })}
                  </div>
                </div>
              );
            })
          )}
          {query.trim().length > 0 && <PluginSlot slot="command.palette" context={{ query, onClose: close }} className="mt-2" />}
        </div>

        <div className="flex items-center justify-between border-t border-[var(--eh-border-subtle)] px-3.5 py-2 text-micro text-[var(--eh-text-faint)]">
          <div className="flex items-center gap-3">
            <span>↑↓ Navigate</span>
            <span>↵ Open</span>
            <span>Esc Close</span>
          </div>
          <span>{filtered.length} shown</span>
        </div>
      </div>
    </Dialog>
  );
}
