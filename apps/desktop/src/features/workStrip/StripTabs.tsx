import { useEffect, useLayoutEffect, useRef, useState, type CSSProperties, type MouseEvent, type ReactNode } from "react";
import { CircularProgressRing, ContextMenu, DropdownMenu, Icon, cn, type MenuEntry } from "@/design-system/index.ts";
import { TOP_STRIP_PX } from "@/features/shell/spaces.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { NEW_TAB_ID, closeNewTab, openNewTab } from "./newTab.ts";
import { CLOSE_TAB_EVENT } from "./WorkStrip.tsx";
import { useFocusAvailable, type StripItem } from "./workStripItems.ts";
import {
  closeSplit,
  dismissFromStrip,
  openSplit,
  pinToStrip,
  setFocusOpen,
  setFocusPeek,
  useRoomStrip,
  workStripStore,
} from "./workStripStore.ts";

// The active tab melts into the card below: the card's surface, a hairline on three sides and no bottom edge, sitting
// 1px over the card's top hairline; two concave feet carry that hairline round into the card's top edge. The feet are
// filled with the sidebar ground (hiding the card's hairline under them), so only one hairline is ever drawn.
// The leftmost tab (Chat, or the Chat ◫ Task capsule) sits flush on the card's left edge: active, it has no left foot and
// the card squares its top-left corner, so one straight line runs from the tab down the card.
const ACTIVE: CSSProperties = {
  zIndex: 3,
  height: 29,
  margin: "0 9px -1px",
  paddingBottom: 3,
  border: "1px solid var(--eh-border-default)",
  borderBottom: 0,
  borderRadius: "9px 9px 0 0",
  background: "var(--eh-surface)",
  color: "var(--eh-text)",
};
const IDLE_TAB: CSSProperties = { height: 26, marginBottom: 2, borderRadius: 7 };
const FOOT: CSSProperties = {
  position: "absolute",
  bottom: 0,
  width: 10,
  height: 10,
  pointerEvents: "none",
  background: "var(--eh-desktop-sidebar)",
};
const HAIRLINE = "1px solid var(--eh-border-default)";
const FOOT_L: CSSProperties = {
  ...FOOT,
  left: -10,
  borderRight: HAIRLINE,
  borderBottom: HAIRLINE,
  borderBottomRightRadius: 10,
  boxShadow: "4px 4px 0 4px var(--eh-surface)",
};
const FOOT_R: CSSProperties = {
  ...FOOT,
  left: "100%",
  borderLeft: HAIRLINE,
  borderBottom: HAIRLINE,
  borderBottomLeftRadius: 10,
  boxShadow: "-4px 4px 0 4px var(--eh-surface)",
};

const TAB = "group eh-no-drag relative inline-flex shrink-0 items-center gap-1.5 text-caption";
const TAB_IDLE = "font-medium text-[var(--eh-text-muted)] hover:bg-[var(--eh-nav-hover)] hover:text-[var(--eh-text)]";
const TAB_HIT = "inline-flex h-full min-w-0 items-center gap-1.5 focus-visible:outline-2 focus-visible:outline-[var(--eh-focus-ring)]";
const MINI =
  "inline-flex h-5 w-5 shrink-0 items-center justify-center rounded-[var(--eh-radius-sm)] text-[var(--eh-text-faint)] hover:bg-[var(--eh-nav-hover)] hover:text-[var(--eh-text)]";
const REVEAL = "opacity-0 transition-opacity group-hover:opacity-100 focus-visible:opacity-100";

/**
 * A middle click closes a closable tab, as in a browser (only the tab: never the task behind it). The press itself is
 * swallowed so Chromium doesn't start its autoscroll on the strip.
 */
function middleClose(close: (() => void) | null) {
  return {
    onMouseDown: (e: MouseEvent) => {
      if (e.button === 1) e.preventDefault();
    },
    onAuxClick: (e: MouseEvent) => {
      if (e.button !== 1) return;
      e.preventDefault();
      e.stopPropagation();
      close?.();
    },
  };
}

/** Rough width of a tab, to decide what fits before the overflow menu. */
function tabWidth(item: StripItem): number {
  return 64 + Math.min(150, item.title.length * 6.6) + (item.label ? 50 : 0) + (item.total || item.waiting ? 30 : 0);
}

function countOf(item: StripItem): string | null {
  if (item.waiting) return "you";
  return item.total ? `${item.done ?? 0}/${item.total}` : null;
}

function Lead({ item }: { item: StripItem }) {
  if (item.kind === "report") return <Icon name="file-text" className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />;
  if (item.ring === "idle" && !item.total) {
    return (
      <Icon name={item.pinned ? "pin" : "circle-dashed"} className="h-3 w-3 shrink-0 text-[var(--eh-text-faint)]" aria-hidden="true" />
    );
  }
  return <CircularProgressRing done={item.done ?? 0} total={item.total ?? 0} state={item.ring} size={13} />;
}

function Feet({ left = true }: { left?: boolean }) {
  return (
    <>
      {left && <span aria-hidden="true" style={FOOT_L} />}
      <span aria-hidden="true" style={FOOT_R} />
    </>
  );
}

const COUNT = "text-micro font-medium tabular-nums text-[var(--eh-text-faint)]";

function ItemText({ item, withCount = true }: { item: StripItem; withCount?: boolean }) {
  const count = withCount ? countOf(item) : null;
  return (
    <>
      <Lead item={item} />
      {item.label && <span className="font-mono text-micro font-semibold text-[var(--eh-text-faint)]">{item.label}</span>}
      <span className="truncate" style={{ maxWidth: 150 }}>
        {item.title}
      </span>
      {count && <span className={COUNT}>{count}</span>}
    </>
  );
}

/** Where the strip should take you for an item, and what its ◫ and × do. */
function useStripActions(roomId: number) {
  const store = useWorkspaceStoreApi();
  const sidebar = () => {
    const s = store.getState();
    return { open: s.sidebarOpen, setOpen: (open: boolean) => s.setSidebarOpen(open) };
  };
  const toRoom = () => {
    const s = store.getState();
    if (s.route.kind !== "room" || s.activeRoom !== roomId) s.selectRoom(roomId);
  };
  const split = (taskId: number) => {
    openSplit(roomId, taskId, sidebar());
    toRoom();
  };
  const open = (item: StripItem, e?: MouseEvent) => {
    const s = store.getState();
    if (item.taskId != null && item.kind === "task") {
      if (e?.altKey) split(item.taskId);
      else s.navigate({ kind: "task", taskId: item.taskId });
    } else if (item.kind === "session" && item.sessionId) {
      s.navigate({ kind: "session", sessionId: item.sessionId });
    } else if (item.kind === "report" && item.url) {
      toRoom();
      s.openReport(item.title, item.url).catch(() => undefined);
    } else {
      toRoom();
      if (workStripStore.getState().rooms[roomId]?.split != null) setFocusPeek(true);
      else setFocusOpen(true);
    }
  };
  const dismiss = (item: StripItem) => {
    dismissFromStrip(roomId, item.id, item.waiting);
    const s = store.getState();
    if (s.route.kind === "task" && s.route.taskId === item.taskId) s.selectRoom(roomId);
  };
  const unsplit = () => closeSplit(roomId, (o) => store.getState().setSidebarOpen(o));
  const openFull = (taskId: number) => {
    unsplit();
    store.getState().navigate({ kind: "task", taskId });
  };
  return { open, split, dismiss, unsplit, openFull, toRoom };
}

type StripActions = ReturnType<typeof useStripActions>;

/**
 * A tab's right-click menu: split it beside Chat (or, once docked, close the split or open it full), and close the tab.
 * Close tab only takes it off the strip; the task itself is never finished or deleted from here.
 */
function tabMenu(item: StripItem, docked: boolean, actions: StripActions, isMac: boolean): MenuEntry[] {
  const taskId = item.kind === "task" ? item.taskId : null;
  const icon = (name: "columns" | "maximize" | "x") => <Icon name={name} className="h-3.5 w-3.5" />;
  const splitEntries: MenuEntry[] =
    taskId == null
      ? []
      : docked
        ? [
            { id: "close-split", label: "Close split", icon: icon("columns"), onSelect: actions.unsplit },
            { id: "open-full", label: "Open full view", icon: icon("maximize"), onSelect: () => actions.openFull(taskId) },
          ]
        : [
            {
              id: "split",
              label: "Split beside Chat",
              shortcut: isMac ? "⌥-click" : "Alt-click",
              icon: icon("columns"),
              onSelect: () => actions.split(taskId),
            },
          ];
  return [
    ...splitEntries,
    ...(splitEntries.length ? [{ kind: "separator" as const, id: "sep" }] : []),
    { id: "close-tab", label: "Close tab", icon: icon("x"), onSelect: () => actions.dismiss(item) },
  ];
}

function StripTab({
  item,
  active,
  docked,
  isMac,
  actions,
}: {
  item: StripItem;
  active: boolean;
  docked: boolean;
  isMac: boolean;
  actions: StripActions;
}) {
  const count = countOf(item);
  return (
    <ContextMenu items={() => tabMenu(item, docked, actions, isMac)} aria-label={`${item.title} tab`} className="flex shrink-0">
      <div
        data-testid={`work-strip-tab-${item.id}`}
        data-active={active || undefined}
        title={item.kind === "task" ? `${item.title} · ⌥-click or right-click to split beside Chat` : item.title}
        {...middleClose(() => actions.dismiss(item))}
        className={cn(TAB, active ? "font-semibold" : TAB_IDLE)}
        style={active ? { ...ACTIVE, paddingLeft: 12, paddingRight: 3 } : { ...IDLE_TAB, paddingLeft: 10, paddingRight: 3 }}
      >
        {active && <Feet />}
        <button
          type="button"
          role="tab"
          aria-selected={active}
          aria-label={`${item.label ? `${item.label} ` : ""}${item.title}`}
          onClick={(e) => actions.open(item, e)}
          className={TAB_HIT}
        >
          <ItemText item={item} withCount={false} />
        </button>
        {count && <span className={COUNT}>{count}</span>}
        {/* Hover shows only ×: it closes the tab, never the task. Split lives in the right-click menu and ⌥-click. */}
        <button
          type="button"
          data-testid={`work-strip-close-${item.id}`}
          aria-label={`Close ${item.title} tab`}
          title="Close tab (keeps the task)"
          onClick={() => actions.dismiss(item)}
          className={cn(MINI, REVEAL)}
        >
          <Icon name="x" className="h-3 w-3" aria-hidden="true" />
        </button>
      </div>
    </ContextMenu>
  );
}

/** The strip's New tab: a real tab (hover ×, middle click, ⌘W) whose page searches tasks and opens one in its place. */
function NewTabTab({ active, onOpen, onClose }: { active: boolean; onOpen: () => void; onClose: () => void }) {
  return (
    <div
      data-testid={`work-strip-tab-${NEW_TAB_ID}`}
      data-active={active || undefined}
      title="New tab"
      {...middleClose(onClose)}
      className={cn(TAB, active ? "font-semibold" : TAB_IDLE)}
      style={active ? { ...ACTIVE, paddingLeft: 12, paddingRight: 3 } : { ...IDLE_TAB, paddingLeft: 10, paddingRight: 3 }}
    >
      {active && <Feet />}
      <button type="button" role="tab" aria-selected={active} aria-label="New tab" onClick={onOpen} className={TAB_HIT}>
        <Icon name="search" className="h-3 w-3 shrink-0 text-[var(--eh-text-faint)]" aria-hidden="true" />
        <span className="truncate" style={{ maxWidth: 150 }}>
          New tab
        </span>
      </button>
      <button
        type="button"
        data-testid={`work-strip-close-${NEW_TAB_ID}`}
        aria-label="Close New tab"
        title="Close tab"
        onClick={onClose}
        className={cn(MINI, REVEAL)}
      >
        <Icon name="x" className="h-3 w-3" aria-hidden="true" />
      </button>
    </div>
  );
}

export interface StripTabsProps {
  isMac: boolean;
  roomId: number;
  items: StripItem[];
  /** The room's chat is the page open now. */
  onRoom: boolean;
  /** The item open now: `chat`, `new-tab`, a task's item id, or none. */
  activeId: string | null;
  /** A New tab is open on this strip. */
  newTab: boolean;
}

/** The open strip's tabs, loaded on first use: see WorkStrip. */
export function StripTabs({ isMac, roomId, items, onRoom, activeId, newTab }: StripTabsProps) {
  const store = useWorkspaceStoreApi();
  const sidebarOpen = useWorkspace((s) => s.sidebarOpen);
  const issues = useWorkspace((s) => s.state?.issues);
  const reportPane = useWorkspace((s) => s.reportPane);
  const focusOn = useFocusAvailable();
  const { split } = useRoomStrip(roomId);
  const actions = useStripActions(roomId);
  const tabsRef = useRef<HTMLDivElement | null>(null);
  const [width, setWidth] = useState(0);

  const splitIssue = split == null ? null : issues?.find((i) => i.id === split);
  const splitItem: StripItem | null =
    split == null
      ? null
      : (items.find((i) => i.taskId === split) ?? {
          id: `task-${split}`,
          kind: "task",
          taskId: split,
          sessionId: null,
          title: splitIssue?.title ?? `Task #${split}`,
          label: splitIssue?.key ?? `T-${split}`,
          done: null,
          total: null,
          ring: "idle",
          waiting: false,
          focusActive: false,
          pinned: false,
          url: null,
        });
  const paired = onRoom && splitItem != null;
  // Off the Mac's folded sidebar, where the strip has to clear the window buttons, the leftmost tab is flush with the card.
  const flush = !(isMac && !sidebarOpen);
  const flushActive = flush && (paired || activeId === "chat");
  const leftActive: CSSProperties = flush ? { ...ACTIVE, margin: "0 9px -1px 0" } : ACTIVE;

  useLayoutEffect(() => {
    const el = tabsRef.current;
    if (!el || typeof ResizeObserver === "undefined") return undefined;
    const ro = new ResizeObserver(() => setWidth(el.clientWidth));
    ro.observe(el);
    setWidth(el.clientWidth);
    return () => ro.disconnect();
  }, []);

  // ⌘W (Ctrl+W off the Mac) closes the active tab: a docked task's split, or a task page open from the strip. It never
  // finishes the task. On Chat it does nothing here, and the Mac's ⌘W closes the window as before.
  useEffect(() => {
    const closeActive = (): boolean => {
      if (activeId === NEW_TAB_ID) {
        closeNewTab(store, roomId);
        return true;
      }
      if (paired) {
        actions.unsplit();
        return true;
      }
      const item = items.find((i) => i.id === activeId);
      if (!item) return false;
      actions.dismiss(item);
      return true;
    };
    const onEvent = (e: Event) => {
      const detail = (e as CustomEvent<{ handled?: boolean }>).detail;
      if (detail && !detail.handled && closeActive()) detail.handled = true;
    };
    const onKey = (e: KeyboardEvent) => {
      if (isMac || !e.ctrlKey || e.metaKey || e.shiftKey || e.altKey || e.key.toLowerCase() !== "w") return;
      if (closeActive()) e.preventDefault();
    };
    window.addEventListener(CLOSE_TAB_EVENT, onEvent);
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener(CLOSE_TAB_EVENT, onEvent);
      window.removeEventListener("keydown", onKey);
    };
  }, [actions, activeId, isMac, items, paired, roomId, store]);

  // What fits: the active tab always shows; the rest in order until the width runs out, then "+N".
  const rest = items.filter((i) => i.taskId == null || i.taskId !== (paired ? split : null));
  const budget = Math.max(0, (width || 1200) - (paired ? 300 : 90) - (newTab ? 120 : 0) - 48);
  let used = 0;
  const shown: StripItem[] = [];
  const hidden: StripItem[] = [];
  for (const item of rest) {
    const w = tabWidth(item) + (item.id === activeId ? 18 : 0);
    if (item.id === activeId || used + w <= budget) {
      shown.push(item);
      used += w;
    } else hidden.push(item);
  }

  // The + button's right-click: the extras its old menu held (pin the open report, a new Focus frame).
  const reportId = reportPane ? `report-${reportPane.url}` : null;
  const addMenu = (): MenuEntry[] => [
    {
      id: "new-tab",
      label: "New tab",
      shortcut: isMac ? "⌘T" : "Ctrl+T",
      icon: <Icon name="plus" className="h-3.5 w-3.5" />,
      onSelect: () => openNewTab(store, roomId),
    },
    ...(reportPane && reportId && !items.some((it) => it.id === reportId)
      ? [
          {
            id: "pin-report",
            label: `Pin report: ${reportPane.title}`,
            icon: <Icon name="file-text" className="h-3.5 w-3.5" />,
            onSelect: () => pinToStrip(roomId, { id: reportId, kind: "report", title: reportPane.title, url: reportPane.url }),
          },
        ]
      : []),
    ...(focusOn
      ? [
          {
            id: "new-focus",
            label: "New Focus frame…",
            icon: <Icon name="layers" className="h-3.5 w-3.5" />,
            onSelect: () => {
              actions.toRoom();
              setFocusPeek(false);
              setFocusOpen(true);
              window.dispatchEvent(new CustomEvent("opensecond:focus-rail-open", { detail: { roomId, openCreate: true } }));
            },
          },
        ]
      : []),
  ];

  const chatTab: ReactNode = paired ? (
    <ContextMenu items={() => tabMenu(splitItem, true, actions, isMac)} aria-label="Chat and docked task" className="flex shrink-0">
      <div
        data-testid="work-strip-pair"
        data-active="true"
        {...middleClose(null)}
        className={cn(TAB, "font-semibold")}
        style={{ ...leftActive, paddingLeft: 4, paddingRight: 4, gap: 0 }}
      >
        <Feet left={!flush} />
        <button
          type="button"
          role="tab"
          aria-selected="true"
          data-testid="work-strip-tab-chat"
          onClick={actions.toRoom}
          className={cn(TAB_HIT, "rounded-[var(--eh-radius-sm)] px-2 hover:bg-[var(--eh-nav-hover)]")}
          style={{ height: 22 }}
        >
          <Icon name="message" className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
          <span>Chat</span>
        </button>
        <button
          type="button"
          data-testid="work-strip-unsplit"
          aria-label="Close the split, back to Chat and Focus"
          title="Unsplit · back to Chat and Focus"
          onClick={actions.unsplit}
          className={MINI}
          style={{ color: "var(--eh-focal)" }}
        >
          <Icon name="columns" className="h-3 w-3" aria-hidden="true" />
        </button>
        <button
          type="button"
          data-testid={`work-strip-tab-${splitItem.id}`}
          aria-label={`Open ${splitItem.title} full`}
          title={`${splitItem.title} · open full`}
          onClick={() => actions.openFull(splitItem.taskId!)}
          {...middleClose(() => actions.dismiss(splitItem))}
          className={cn(TAB_HIT, "rounded-[var(--eh-radius-sm)] px-2 hover:bg-[var(--eh-nav-hover)]")}
          style={{ height: 22 }}
        >
          <ItemText item={splitItem} />
        </button>
      </div>
    </ContextMenu>
  ) : (
    <div
      {...middleClose(null)}
      className={cn(TAB, activeId === "chat" ? "font-semibold" : TAB_IDLE)}
      style={
        activeId === "chat" ? { ...leftActive, paddingLeft: 12, paddingRight: 12 } : { ...IDLE_TAB, paddingLeft: 10, paddingRight: 10 }
      }
    >
      {activeId === "chat" && <Feet left={!flush} />}
      <button
        type="button"
        role="tab"
        aria-selected={activeId === "chat"}
        data-testid="work-strip-tab-chat"
        onClick={actions.toRoom}
        className={TAB_HIT}
      >
        <Icon name="message" className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
        <span>Chat</span>
      </button>
    </div>
  );

  return (
    <div
      data-testid="work-strip"
      data-state="open"
      data-flush-left={flushActive || undefined}
      className="eh-drag-region relative flex shrink-0 items-end gap-1"
      // With the Mac's sidebar folded, the tabs start clear of the window buttons and the button that opens it again.
      style={{ height: TOP_STRIP_PX, zIndex: 2, paddingLeft: flush ? 0 : 66 }}
    >
      <div
        ref={tabsRef}
        role="tablist"
        aria-label="Open in this room"
        className="flex h-full min-w-0 flex-1 items-end gap-0.5"
        style={{ overflowX: "clip", paddingLeft: flush ? 0 : 10 }}
      >
        {chatTab}
        {shown.map((item) => (
          <StripTab
            key={item.id}
            item={item}
            active={item.id === activeId}
            docked={item.taskId != null && item.taskId === split}
            isMac={isMac}
            actions={actions}
          />
        ))}
        {newTab && (
          <NewTabTab active={activeId === NEW_TAB_ID} onOpen={() => openNewTab(store, roomId)} onClose={() => closeNewTab(store, roomId)} />
        )}
        {hidden.length > 0 && (
          <DropdownMenu
            aria-label="More in this room"
            items={hidden.map((item) => ({
              id: item.id,
              label: `${item.label ? `${item.label} ` : ""}${item.title}${countOf(item) ? ` · ${countOf(item)}` : ""}`,
              onSelect: () => actions.open(item),
            }))}
            trigger={({ toggle, ...aria }) => (
              <button
                type="button"
                data-testid="work-strip-more"
                onClick={toggle}
                {...aria}
                className="eh-no-drag inline-flex h-6 shrink-0 items-center gap-1 rounded-full border border-[var(--eh-border-subtle)] bg-[var(--eh-control-fill)] px-2 text-micro font-semibold tabular-nums text-[var(--eh-text-secondary)] hover:text-[var(--eh-text)]"
                style={{ marginBottom: 3 }}
              >
                <Icon name="chevron-down" className="h-3 w-3" aria-hidden="true" />+{hidden.length}
              </button>
            )}
          />
        )}
      </div>
      <ContextMenu items={addMenu} aria-label="New tab and more" className="flex shrink-0">
        <button
          type="button"
          data-testid="work-strip-add"
          aria-label="New tab"
          title={`New tab · ${isMac ? "⌘T" : "Ctrl+T"}`}
          onClick={() => openNewTab(store, roomId)}
          className={cn("eh-no-drag", MINI)}
          style={{ marginBottom: 5, marginRight: 4 }}
        >
          <Icon name="plus" className="h-3.5 w-3.5" aria-hidden="true" />
        </button>
      </ContextMenu>
    </div>
  );
}
