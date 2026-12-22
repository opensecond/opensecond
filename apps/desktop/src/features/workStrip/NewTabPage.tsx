import { useEffect, useId, useMemo, useRef, useState, type CSSProperties, type KeyboardEvent } from "react";
import type { Issue } from "@/api/types.ts";
import { Icon, cn, useToast } from "@/design-system/index.ts";
import { openThreadInPane } from "@/features/chat/sidebar/openThread.ts";
import { agentTaskRoomId } from "@/features/shell/liveAgentWork.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { NEW_TAB_FOCUS_EVENT } from "./newTab.ts";
import { CLEAN_SCORE, searchTasks, shortcutGroups, taskMood, type NewTabTask } from "./newTabSearch.ts";
import { useWorkStripItems } from "./workStripItems.ts";
import { openSplit, pinToStrip, setNewTabOpen } from "./workStripStore.ts";
import "./newTab.css";

const EMPTY_ISSUES: readonly Issue[] = [];
const delay = (ms: number): CSSProperties => ({ "--d": `${ms}ms` }) as CSSProperties;
const LINE = { fill: "none", stroke: "currentColor", strokeLinecap: "round", strokeLinejoin: "round" } as const;

type Row = { kind: "task"; issue: Issue; group: string | null } | { kind: "create"; title: string };

/** A hairline emblem: two rings, a slow dashed orbit, a quarter of degree ticks and a plus at the centre. */
function NewTabEmblem() {
  let ticks = "";
  for (let i = 0; i < 24; i++) {
    const rad = (i * 15 * Math.PI) / 180;
    const r2 = i % 6 === 0 ? 45 : 43;
    ticks += `M${(40 * Math.sin(rad)).toFixed(2)} ${(-40 * Math.cos(rad)).toFixed(2)}L${(r2 * Math.sin(rad)).toFixed(2)} ${(-r2 * Math.cos(rad)).toFixed(2)}`;
  }
  return (
    <svg data-testid="new-tab-emblem" aria-hidden="true" viewBox="-52 -52 104 104" className="nt-art h-[88px] w-[88px]">
      <circle r="34" {...LINE} strokeOpacity="0.2" pathLength={1} transform="rotate(-90)" className="nt-draw" style={delay(60)} />
      <g className="nt-spin">
        <circle r="24" {...LINE} strokeOpacity="0.3" strokeDasharray="1.2 4.2" className="nt-rise" style={delay(160)} />
        <circle cy="-24" r="1.8" fill="currentColor" opacity="0.65" className="nt-rise" style={delay(420)} />
      </g>
      <path d={ticks} {...LINE} strokeOpacity="0.16" className="nt-rise" style={delay(240)} />
      <circle r="48" {...LINE} strokeOpacity="0.08" pathLength={1} transform="rotate(-90)" className="nt-draw" style={delay(120)} />
      <path d="M-6 0H6M0 -6V6" {...LINE} strokeOpacity="0.72" strokeWidth="1.3" className="nt-rise" style={delay(300)} />
    </svg>
  );
}

/** A row's quiet lead: a filled dot waits on you, a broken ring is under way, a check is done, a hollow ring rests. */
function Mood({ issue }: { issue: Issue }) {
  const mood = taskMood(issue);
  return (
    <span aria-hidden="true" className="flex h-4 w-4 shrink-0 items-center justify-center text-[var(--eh-text-muted)]">
      <svg viewBox="-8 -8 16 16" className="h-3.5 w-3.5 overflow-visible">
        {mood === "needs" && <circle r="3.4" fill="var(--eh-text)" />}
        {mood === "working" && (
          <>
            <circle r="5.5" {...LINE} strokeOpacity="0.3" strokeWidth="1.3" />
            <path d="M0 -5.5A5.5 5.5 0 0 1 5.5 0" {...LINE} stroke="var(--eh-text)" strokeWidth="1.5" />
          </>
        )}
        {mood === "done" && <path d="M-4 0.4L-1.3 3L4 -2.8" {...LINE} strokeWidth="1.4" />}
        {mood === "idle" && <circle r="5" {...LINE} strokeOpacity="0.45" strokeWidth="1.2" strokeDasharray="2 2.2" />}
      </svg>
    </span>
  );
}

function localTask(title: string, issues: readonly Issue[]): Issue {
  const id = Math.max(900, ...issues.map((t) => t.id)) + 1;
  const prefix = issues[0]?.key.replace(/\d+$/, "") || "T-";
  return {
    id,
    key: `${prefix}${id}`,
    title,
    owner: "owner",
    status: "todo",
    section: "not_started",
    priority: 2,
    today: false,
    updated: new Date().toISOString(),
  };
}

export interface NewTabPageProps {
  roomId: number;
  isMac: boolean;
}

/**
 * The strip's New tab, as in a browser: one search field with the cursor already in it. Typing finds tasks across the
 * workspace by key, title or project; ↑ ↓ move, Enter opens the pick right here in place of New tab, ⌥Enter docks it
 * beside Chat, and a query that finds nothing clean becomes a new task. With nothing typed, the tasks that need you,
 * the ones working and the ones you opened lately are one click away.
 */
export function NewTabPage({ roomId, isMac }: NewTabPageProps) {
  const store = useWorkspaceStoreApi();
  const { pushToast } = useToast();
  const issues = useWorkspace((s) => s.state?.issues ?? EMPTY_ISSUES);
  const rooms = useWorkspace((s) => s.state?.rooms);
  const taskThreads = useWorkspace((s) => s.state?.taskThreads);
  const history = useWorkspace((s) => s.history);
  const { items } = useWorkStripItems(roomId);
  const inputRef = useRef<HTMLInputElement | null>(null);
  const listId = useId();
  const [query, setQuery] = useState("");
  const [picked, setPicked] = useState<number | null>(null);
  const [creating, setCreating] = useState(false);

  // This page open means the strip shows its New tab, however it was reached (⌘T, +, or Back).
  useEffect(() => setNewTabOpen(roomId, true), [roomId]);
  useEffect(() => {
    inputRef.current?.focus();
    const refocus = () => {
      inputRef.current?.focus();
      inputRef.current?.select();
    };
    window.addEventListener(NEW_TAB_FOCUS_EVENT, refocus);
    return () => window.removeEventListener(NEW_TAB_FOCUS_EVENT, refocus);
  }, []);

  const tasks = useMemo<NewTabTask[]>(
    () => issues.map((issue) => ({ issue, here: agentTaskRoomId(issue, rooms ?? [], taskThreads) === roomId })),
    [issues, roomId, rooms, taskThreads],
  );
  const recentIds = useMemo(
    () =>
      history
        .map((r) => (r.kind === "task" ? r.taskId : null))
        .filter((id): id is number => id != null)
        .reverse(),
    [history],
  );
  const trimmed = query.trim();
  const results = useMemo(() => searchTasks(tasks, trimmed), [tasks, trimmed]);
  const groups = useMemo(() => (trimmed ? [] : shortcutGroups(tasks, recentIds)), [recentIds, tasks, trimmed]);

  const rows: Row[] = trimmed
    ? [...results.map((r) => ({ kind: "task" as const, issue: r.issue, group: null })), { kind: "create", title: trimmed }]
    : groups.flatMap((g) => g.tasks.map((issue) => ({ kind: "task" as const, issue, group: g.id })));
  // Enter goes to a clean match, or else to Create task.
  const fallback = trimmed ? ((results[0]?.score ?? 0) >= CLEAN_SCORE ? 0 : rows.length - 1) : 0;
  const selected = rows.length === 0 ? -1 : Math.min(picked ?? fallback, rows.length - 1);

  const openTask = (issue: Issue, beside = false) => {
    if (!items.some((i) => i.taskId === issue.id)) {
      pinToStrip(roomId, { id: `task-${issue.id}`, kind: "task", taskId: issue.id, title: issue.title });
    }
    setNewTabOpen(roomId, false);
    const s = store.getState();
    if (beside) {
      openSplit(roomId, issue.id, { open: s.sidebarOpen, setOpen: (open) => s.setSidebarOpen(open) });
      s.selectRoom(roomId);
    } else {
      // Open directly in this channel's unified ThreadPane without leaving a stale New tab history entry.
      if (s.route.kind === "newTab") store.setState({ route: { kind: "room", roomId }, activeRoom: roomId });
      openThreadInPane(store, { kind: "thread", roomId, threadId: `task:${issue.id}` });
    }
  };

  const createTask = async (title: string, beside = false) => {
    if (!title || creating) return;
    setCreating(true);
    try {
      const s = store.getState();
      const client = s.getClient();
      let made: Issue | undefined;
      if (client && s.connectionMode !== "preview") {
        const res = await client.applySettings({ taskCreate: title });
        made = (res.issues ?? []).filter((i) => i.title === title).sort((a, b) => b.id - a.id)[0];
        await s.refreshRoomState();
      } else {
        const local = localTask(title, s.state?.issues ?? []);
        store.setState((st) => (st.state ? { state: { ...st.state, issues: [local, ...(st.state.issues ?? [])] } } : {}));
        made = local;
      }
      if (!made) throw new Error("The new task did not come back from the server.");
      openTask(made, beside);
    } catch (err: unknown) {
      pushToast({ tone: "danger", title: "Could not create the task", description: err instanceof Error ? err.message : "Server error." });
      setCreating(false);
    }
  };

  const run = (row: Row | undefined, beside = false) => {
    if (!row) return;
    if (row.kind === "task") openTask(row.issue, beside);
    else createTask(row.title, beside).catch(() => undefined);
  };

  const onKeyDown = (e: KeyboardEvent<HTMLInputElement>) => {
    if (e.nativeEvent.isComposing) return;
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      if (rows.length === 0) return;
      const step = e.key === "ArrowDown" ? 1 : -1;
      setPicked((Math.max(0, selected) + step + rows.length) % rows.length);
    } else if (e.key === "Enter") {
      e.preventDefault();
      run(rows[selected], e.altKey);
    } else if (e.key === "Escape" && query) {
      e.preventDefault();
      e.stopPropagation();
      setQuery("");
      setPicked(null);
    }
  };

  const optionId = (i: number) => `${listId}-opt-${i}`;
  const alt = isMac ? "⌥" : "Alt";

  const taskRow = (issue: Issue, i: number) => (
    <li
      key={`${issue.id}`}
      id={optionId(i)}
      role="option"
      aria-selected={i === selected}
      data-testid={`new-tab-row-${issue.id}`}
      onMouseMove={() => i !== selected && setPicked(i)}
      onMouseDown={(e) => e.preventDefault()}
      onClick={(e) => run(rows[i], e.altKey)}
      className="nt-row flex h-9 cursor-default items-center gap-2.5 rounded-[var(--eh-radius-row)] px-2.5 text-list"
    >
      <Mood issue={issue} />
      <span className="w-[62px] shrink-0 truncate font-mono text-micro font-semibold text-[var(--eh-text-faint)]">{issue.key}</span>
      <span className="min-w-0 flex-1 truncate text-[var(--eh-text)]">{issue.title}</span>
      {issue.project && <span className="max-w-[160px] shrink-0 truncate text-caption text-[var(--eh-text-faint)]">{issue.project}</span>}
      <span className="nt-enter nt-kbd shrink-0" aria-hidden="true">
        ↵
      </span>
    </li>
  );

  let index = 0;
  return (
    <div data-testid="new-tab-page" className="nt-mono flex min-h-0 flex-1 flex-col overflow-y-auto bg-[var(--eh-bg)]">
      <div
        className="mx-auto flex w-full max-w-[600px] flex-col items-center px-6 pb-16"
        style={{ paddingTop: "clamp(40px, 13vh, 128px)" }}
      >
        <NewTabEmblem />
        <div className="nt-field nt-rise mt-7 flex h-12 w-full items-center gap-3 rounded-[12px] px-4" style={delay(120)}>
          <Icon name="search" className="h-4 w-4 shrink-0 text-[var(--eh-text-muted)]" aria-hidden="true" />
          <input
            ref={inputRef}
            data-testid="new-tab-search"
            type="text"
            role="combobox"
            aria-expanded={rows.length > 0}
            aria-controls={listId}
            aria-activedescendant={selected >= 0 ? optionId(selected) : undefined}
            aria-autocomplete="list"
            aria-label="Search tasks or type a new task"
            placeholder="Search tasks by T-n or title, or type a new task…"
            autoComplete="off"
            spellCheck={false}
            value={query}
            disabled={creating}
            onChange={(e) => {
              setQuery(e.target.value);
              setPicked(null);
            }}
            onKeyDown={onKeyDown}
            className="min-w-0 flex-1 bg-transparent text-body text-[var(--eh-text)] outline-none placeholder:text-[var(--eh-text-faint)]"
          />
          {creating && <Icon name="loader" className="h-4 w-4 shrink-0 animate-spin text-[var(--eh-text-muted)]" aria-hidden="true" />}
        </div>

        <ul id={listId} role="listbox" aria-label={trimmed ? "Matching tasks" : "Shortcuts"} className="mt-5 flex w-full flex-col">
          {trimmed ? (
            <>
              {results.length === 0 && (
                <li role="presentation" className="px-2.5 pb-1 text-caption text-[var(--eh-text-faint)]">
                  No task matches “{trimmed}”.
                </li>
              )}
              {results.map((r) => taskRow(r.issue, index++))}
              <li
                id={optionId(index)}
                role="option"
                aria-selected={index === selected}
                data-testid="new-tab-create"
                onMouseMove={() => setPicked(rows.length - 1)}
                onMouseDown={(e) => e.preventDefault()}
                onClick={(e) => run(rows[rows.length - 1], e.altKey)}
                className={cn(
                  "nt-row mt-1 flex h-9 cursor-default items-center gap-2.5 rounded-[var(--eh-radius-row)] px-2.5 text-list",
                  results.length > 0 && "border-t border-[var(--eh-border-subtle)]",
                )}
              >
                <span aria-hidden="true" className="flex h-4 w-4 shrink-0 items-center justify-center text-[var(--eh-text)]">
                  <Icon name="plus" className="h-3.5 w-3.5" />
                </span>
                <span className="min-w-0 flex-1 truncate text-[var(--eh-text)]">
                  <span className="font-semibold">Create task</span>
                  <span className="text-[var(--eh-text-muted)]"> “{trimmed}”</span>
                </span>
                <span className="nt-enter nt-kbd shrink-0" aria-hidden="true">
                  ↵
                </span>
              </li>
            </>
          ) : (
            groups.map((g, gi) => (
              <li key={g.id} role="presentation" className="nt-rise flex flex-col" style={delay(200 + gi * 60)}>
                <span
                  data-testid={`new-tab-group-${g.id}`}
                  className="px-2.5 pt-3 pb-1.5 text-micro font-semibold tracking-[0.04em] text-[var(--eh-text-faint)] uppercase"
                >
                  {g.label}
                </span>
                <ul role="group" aria-label={g.label} className="flex flex-col">
                  {g.tasks.map((issue) => taskRow(issue, index++))}
                </ul>
              </li>
            ))
          )}
          {!trimmed && groups.length === 0 && (
            <li role="presentation" className="px-2.5 text-center text-caption text-[var(--eh-text-faint)]">
              No tasks yet. Type one above and press Enter to start it here.
            </li>
          )}
        </ul>

        <p
          aria-hidden="true"
          className="nt-rise mt-6 flex flex-wrap items-center justify-center gap-x-4 gap-y-1 text-micro text-[var(--eh-text-faint)]"
          style={delay(360)}
        >
          <span className="inline-flex items-center gap-1.5">
            <span className="nt-kbd">↑</span>
            <span className="nt-kbd">↓</span> move
          </span>
          <span className="inline-flex items-center gap-1.5">
            <span className="nt-kbd">↵</span> open here
          </span>
          <span className="inline-flex items-center gap-1.5">
            <span className="nt-kbd">{alt}</span>
            <span className="nt-kbd">↵</span> beside Chat
          </span>
        </p>
      </div>
    </div>
  );
}
