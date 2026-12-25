import { useState, type FormEvent } from "react";
import { Button, CastTile, Icon, IconButton, Input, Textarea, cn, useToast } from "@/design-system/index.ts";
import { resolveThreadPhase, type ThreadPhase } from "@/features/tasks/threadState.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { roleForWho } from "./castWho.ts";
import { patchRoomPreviewEdits, setRoomSidebarFilter, setRoomSidebarSearch, type ThreadFilterMode } from "./roomSidebarStore.ts";
import { tryThreadRoute } from "./sendToThread.ts";
import { filterAndGroupThreads, type ChannelThreadItem, type ThreadGroupKey } from "./threadModel.ts";

export interface ThreadsListViewProps {
  roomId: number;
  threads: readonly ChannelThreadItem[];
  searchQuery: string;
  filterMode: ThreadFilterMode;
  creating: boolean;
  onCancelCreate: () => void;
  onOpenThread: (threadId: string) => void;
  onOpenExternal: (url: string) => void;
  onCreated?: () => void;
  /** The thread open beside the list (W1.2), drawn selected. */
  activeThreadId?: string | null;
  /** Shows a New thread button beside the search (the W1 layout, where the sidebar has no tab bar). */
  onStartCreate?: () => void;
  /** When `true`, shows Space-wide `# issues` wording ("Up next", "Search issues"). */
  issuesMode?: boolean;
  /** Optional scope toggle between this chat's threads and all Space issues. */
  scopeMode?: "room" | "issues";
  onScopeChange?: (scope: "room" | "issues") => void;
  hideScopeToggle?: boolean;
}

const SECTION_META: readonly { key: ThreadGroupKey; label: string }[] = [
  { key: "waiting", label: "Waiting on you" },
  { key: "working", label: "Working" },
  { key: "paused", label: "Paused" },
  { key: "idle", label: "Idle" },
  { key: "resolved", label: "Resolved" },
];

const ISSUES_SECTION_META: readonly { key: ThreadGroupKey; label: string }[] = [
  { key: "waiting", label: "Waiting on you" },
  { key: "working", label: "Working" },
  { key: "paused", label: "Paused" },
  { key: "idle", label: "Up next" },
  { key: "resolved", label: "Resolved" },
];

const FILTER_OPTIONS: readonly { value: ThreadFilterMode; label: string }[] = [
  { value: "all", label: "All" },
  { value: "waiting", label: "Waiting" },
  { value: "working", label: "Working" },
  { value: "paused", label: "Paused" },
  { value: "idle", label: "Idle" },
  { value: "resolved", label: "Resolved" },
];

function ThreadStatusPill({ phase }: { phase: ThreadPhase }) {
  const palette =
    phase.kind === "waiting"
      ? { bg: "var(--eh-pill-waiting-bg)", ink: "var(--eh-pill-waiting-ink)", dot: "var(--eh-pill-waiting-dot)" }
      : phase.kind === "blocked"
        ? { bg: "var(--eh-pill-blocked-bg)", ink: "var(--eh-pill-blocked-ink)", dot: "var(--eh-pill-blocked-dot)" }
        : phase.kind === "ci"
          ? { bg: "var(--eh-pill-ci-bg)", ink: "var(--eh-pill-ci-ink)", dot: "var(--eh-pill-ci-dot)" }
          : phase.kind === "merging"
            ? { bg: "var(--eh-pill-merging-bg)", ink: "var(--eh-pill-merging-ink)", dot: "var(--eh-pill-merging-dot)" }
            : { bg: "var(--eh-pill-running-bg)", ink: "var(--eh-pill-running-ink)", dot: "var(--eh-pill-running-dot)" };

  const progress = phase.progress ?? 0.5;
  const r = 4.5;
  const circ = 2 * Math.PI * r;

  return (
    <span
      data-testid="thread-status-pill"
      data-phase={phase.kind}
      style={{ backgroundColor: palette.bg, color: palette.ink }}
      className="inline-flex h-[22px] shrink-0 items-center gap-[5px] rounded-full px-2 text-micro font-semibold leading-none whitespace-nowrap"
    >
      {phase.kind === "running" && (
        <span aria-hidden="true" style={{ backgroundColor: palette.dot }} className="eh-breathe-dot h-[6px] w-[6px] rounded-full" />
      )}
      {phase.kind === "waiting" && (
        <span aria-hidden="true" style={{ backgroundColor: palette.dot }} className="h-[6px] w-[6px] rounded-full" />
      )}
      {phase.kind === "ci" && (
        <svg viewBox="0 0 12 12" width={12} height={12} aria-hidden="true" className="-rotate-90 shrink-0">
          <circle cx="6" cy="6" r={r} fill="none" stroke="currentColor" strokeOpacity="0.22" strokeWidth="1.6" />
          <circle
            cx="6"
            cy="6"
            r={r}
            fill="none"
            stroke="currentColor"
            strokeWidth="1.6"
            strokeLinecap="round"
            strokeDasharray={circ.toFixed(2)}
            strokeDashoffset={(circ * (1 - progress)).toFixed(2)}
          />
        </svg>
      )}
      {phase.kind === "merging" && (
        <span aria-hidden="true" className="inline-flex items-center gap-[2px]">
          <span style={{ backgroundColor: palette.dot }} className="eh-merging-dot h-[4.5px] w-[4.5px] rounded-full" />
          <span style={{ backgroundColor: palette.dot }} className="eh-merging-dot h-[4.5px] w-[4.5px] rounded-full" />
        </span>
      )}
      {phase.kind === "blocked" && (
        <svg viewBox="0 0 10 10" width={10} height={10} aria-hidden="true" className="shrink-0">
          <circle cx="5" cy="5" r="4" fill="none" stroke="currentColor" strokeWidth="1.25" />
          <path d="M2.6 7.4L7.4 2.6" stroke="currentColor" strokeWidth="1.25" strokeLinecap="round" />
        </svg>
      )}
      <span>{phase.label}</span>
    </span>
  );
}

function ThreadStatusGlyph({ group }: { group: ThreadGroupKey }) {
  const box = "mt-[3px] h-[18px] w-[18px] shrink-0";
  if (group === "resolved") {
    return <Icon name="check-circle" className={cn(box, "text-[var(--eh-text-faint)]")} aria-hidden="true" />;
  }
  if (group === "waiting") {
    return <span aria-hidden="true" className="mt-[8px] h-[8px] w-[8px] shrink-0 rounded-full bg-[var(--eh-sun)]" />;
  }
  if (group === "paused") {
    return (
      <svg
        data-testid="thread-glyph-paused"
        viewBox="0 0 18 18"
        fill="none"
        aria-hidden="true"
        className={cn(box, "text-[var(--eh-text-faint)]")}
      >
        <circle cx="9" cy="9" r="7" stroke="currentColor" strokeWidth="1.4" strokeDasharray="2.2 2.6" />
        <path d="M7.3 6.5v5M10.7 6.5v5" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" />
      </svg>
    );
  }
  return (
    <svg viewBox="0 0 18 18" fill="none" aria-hidden="true" className={cn(box, "text-[var(--eh-text-faint)]")}>
      <circle cx="9" cy="9" r="7" stroke="currentColor" strokeWidth="1.4" strokeDasharray="2.2 2.6" />
    </svg>
  );
}

/** Flat borderless Threads list (`RC1`) grouped into Waiting on you, Working, Idle, and collapsed Resolved sections. */
export function ThreadsListView({
  roomId,
  threads,
  searchQuery,
  filterMode,
  creating,
  onCancelCreate,
  onOpenThread,
  onOpenExternal,
  onCreated,
  activeThreadId = null,
  onStartCreate,
  issuesMode = false,
  scopeMode = "room",
  onScopeChange,
  hideScopeToggle = false,
}: ThreadsListViewProps) {
  const store = useWorkspaceStoreApi();
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const { pushToast } = useToast();

  const [filterOpen, setFilterOpen] = useState(false);
  const [expanded, setExpanded] = useState<Record<ThreadGroupKey, boolean>>({
    waiting: true,
    working: true,
    paused: true,
    idle: true,
    resolved: false,
  });
  const [newTitle, setNewTitle] = useState("");
  const [newBody, setNewBody] = useState("");
  const [submitting, setSubmitting] = useState(false);

  const grouped = filterAndGroupThreads(threads, searchQuery, filterMode);

  const handleToggleSection = (key: ThreadGroupKey) => {
    setExpanded((prev) => ({ ...prev, [key]: !prev[key] }));
  };

  const handleCreate = async (e: FormEvent) => {
    e.preventDefault();
    const title = newTitle.trim();
    if (!title || submitting) return;
    const body = newBody.trim();
    setSubmitting(true);
    try {
      const client = store.getState().getClient();
      if (!client || connectionMode === "preview") {
        const id = `local:${Date.now()}`;
        patchRoomPreviewEdits(roomId, (prev) => ({
          ...prev,
          createdThreads: [{ id, title, body, createdAt: new Date().toISOString() }, ...prev.createdThreads],
        }));
        setNewTitle("");
        setNewBody("");
        onCancelCreate();
        onOpenThread(id);
        pushToast({ title: "Thread started", description: title, tone: "success" });
        return;
      }
      const openId = await tryThreadRoute(
        "create",
        client.createThread &&
          (() =>
            client
              .createThread({ title, ...(body ? { brief: body } : {}), channelId: roomId, start: true })
              .then((d) => (d.work?.taskId != null ? `task:${d.work.taskId}` : `room:${d.id}`))),
        () => client.createTask({ title, ...(body ? { body } : {}), channelId: roomId }).then((c) => `task:${c.id}`),
      );
      setNewTitle("");
      setNewBody("");
      onCancelCreate();
      onCreated?.();
      await store
        .getState()
        .refreshRoomState()
        .catch(() => undefined);
      onOpenThread(openId);
      pushToast({ title: "Thread started", description: title, tone: "success" });
    } catch (err) {
      pushToast({
        title: "Could not start thread",
        description: err instanceof Error ? err.message : "Request failed",
        tone: "danger",
      });
    } finally {
      setSubmitting(false);
    }
  };

  const sections = (issuesMode ? ISSUES_SECTION_META : SECTION_META)
    .map((meta) => ({
      ...meta,
      items: grouped[meta.key],
    }))
    .filter((s) => s.items.length > 0);
  const searchPlaceholder = issuesMode ? "Search issues" : "Search threads";

  return (
    <div
      data-testid="threads-list-view"
      data-issues-mode={issuesMode ? "true" : undefined}
      className="flex min-h-0 flex-1 flex-col overflow-hidden"
    >
      {/* Search pill, with the filter inside it */}
      <div className="shrink-0 px-6 pt-4 pb-1">
        {onScopeChange && !hideScopeToggle && (
          <div role="tablist" aria-label="List scope" className="mb-2.5 inline-flex rounded-full bg-[var(--eh-pressed)] p-[3px]">
            {(
              [
                { key: "room", label: "This chat" },
                { key: "issues", label: "All issues" },
              ] as const
            ).map((opt) => (
              <button
                key={opt.key}
                type="button"
                role="tab"
                aria-selected={scopeMode === opt.key}
                data-testid={`threads-scope-${opt.key}`}
                onClick={() => onScopeChange(opt.key)}
                className={cn(
                  "rounded-full px-3 py-1 text-caption transition-colors",
                  scopeMode === opt.key
                    ? "bg-[var(--eh-card-bg)] font-semibold text-[var(--eh-text)] shadow-[0_0_0_1px_var(--eh-border-subtle)]"
                    : "font-medium text-[var(--eh-text-muted)] hover:text-[var(--eh-text)]",
                )}
              >
                {opt.label}
              </button>
            ))}
          </div>
        )}
        <div className="flex items-center gap-2">
          <label className="flex h-[38px] min-w-0 flex-1 items-center gap-2.5 rounded-full border border-[var(--eh-border)] pr-1.5 pl-3.5 text-[var(--eh-text-faint)] transition-colors focus-within:border-[var(--eh-border-heavy)] hover:border-[var(--eh-border-heavy)]">
            <Icon name="search" className="h-4 w-4 shrink-0" aria-hidden="true" />
            <input
              type="text"
              data-testid="threads-search-input"
              aria-label={searchPlaceholder}
              value={searchQuery}
              onChange={(e) => setRoomSidebarSearch(roomId, e.target.value)}
              placeholder={searchPlaceholder}
              className="h-full min-w-0 flex-1 bg-transparent text-body text-[var(--eh-text)] placeholder:text-[var(--eh-text-faint)] focus:outline-none"
            />
            <button
              type="button"
              data-testid="threads-filter-toggle"
              aria-label="Filter threads"
              aria-expanded={filterOpen}
              onClick={() => setFilterOpen((v) => !v)}
              className={cn(
                "inline-flex h-7 w-7 shrink-0 items-center justify-center rounded-full transition-colors",
                filterOpen || filterMode !== "all"
                  ? "bg-[var(--eh-pressed)] text-[var(--eh-text)]"
                  : "text-[var(--eh-text-faint)] hover:bg-[var(--eh-hover)] hover:text-[var(--eh-text)]",
              )}
            >
              <Icon name="sliders" className="h-3.5 w-3.5" aria-hidden="true" />
            </button>
          </label>
          {onStartCreate && (
            <IconButton
              size="sm"
              variant="ghost"
              data-testid="sidebar-new-thread-btn"
              aria-label="New thread"
              tooltip="New thread"
              icon={<Icon name="plus" className="h-4 w-4" />}
              onClick={onStartCreate}
            />
          )}
        </div>

        {filterOpen && (
          <div data-testid="threads-filter-bar" className="mt-2 flex flex-wrap items-center gap-1">
            {FILTER_OPTIONS.map((opt) => (
              <button
                key={opt.value}
                type="button"
                data-testid={`threads-filter-${opt.value}`}
                aria-pressed={filterMode === opt.value}
                onClick={() => setRoomSidebarFilter(roomId, opt.value)}
                className={cn(
                  "rounded-full px-2.5 py-1 text-caption transition-colors",
                  filterMode === opt.value
                    ? "bg-[var(--eh-selected-bg)] font-medium text-[var(--eh-text)]"
                    : "text-[var(--eh-text-muted)] hover:bg-[var(--eh-hover)] hover:text-[var(--eh-text)]",
                )}
              >
                {opt.label}
              </button>
            ))}
          </div>
        )}
      </div>

      {/* Inline new thread form */}
      {creating && (
        <form
          data-testid="threads-create-form"
          onSubmit={(e) => {
            handleCreate(e).catch(() => undefined);
          }}
          className="mx-6 mt-3 mb-1 flex shrink-0 flex-col gap-2 rounded-[var(--eh-radius-card)] bg-[var(--eh-surface-raised)] p-3"
        >
          <Input
            data-testid="threads-create-title"
            value={newTitle}
            onChange={(e) => setNewTitle(e.target.value)}
            placeholder="Thread title"
            aria-label="Thread title"
            autoFocus
          />
          <Textarea
            value={newBody}
            onChange={(e) => setNewBody(e.target.value)}
            rows={2}
            maxRows={4}
            placeholder="Optional context or question…"
            aria-label="Thread context"
          />
          <div className="flex items-center justify-end gap-1.5">
            <Button size="sm" variant="ghost" type="button" onClick={onCancelCreate}>
              Cancel
            </Button>
            <Button size="sm" variant="primary" type="submit" loading={submitting} disabled={!newTitle.trim()}>
              Create
            </Button>
          </div>
        </form>
      )}

      {/* Grouped thread sections: Waiting on you, Working, Idle / Up next, and Resolved folded away */}
      <div className="min-h-0 flex-1 overflow-y-auto pb-4">
        {sections.length === 0 ? (
          <div className="px-6 py-8 text-center text-list text-[var(--eh-text-faint)]">
            {searchQuery.trim() || filterMode !== "all"
              ? issuesMode
                ? "No issues match this filter."
                : "No threads match this filter."
              : issuesMode
                ? "No open issues yet."
                : "No threads in this channel yet."}
          </div>
        ) : (
          <div className="flex flex-col">
            {sections.map((section) => {
              const isOpen = expanded[section.key];
              return (
                <section key={section.key} data-testid={`threads-section-${section.key}`}>
                  <button
                    type="button"
                    data-testid={`threads-section-toggle-${section.key}`}
                    aria-expanded={isOpen}
                    onClick={() => handleToggleSection(section.key)}
                    className="mx-6 mt-[22px] mb-1 flex items-center gap-1.5 text-left text-list font-medium text-[var(--eh-text-muted)] transition-colors hover:text-[var(--eh-text)]"
                  >
                    <span>{section.label}</span>
                    <span className="font-normal text-[var(--eh-text-faint)] tabular-nums">{section.items.length}</span>
                    <Icon name={isOpen ? "chevron-down" : "chevron-right"} className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
                  </button>

                  {isOpen && (
                    <div className="flex flex-col">
                      {section.items.map((thread) => {
                        const selected = thread.id === activeThreadId;
                        const showPrLine = thread.prNumber != null && !thread.title.includes(`#${thread.prNumber}`);
                        const phase = resolveThreadPhase({
                          group: thread.group,
                          subtitle: thread.subtitle,
                          progressFraction: thread.progressFraction,
                        });
                        const showPhasePill =
                          phase.kind === "waiting" ||
                          phase.kind === "running" ||
                          phase.kind === "ci" ||
                          phase.kind === "merging" ||
                          phase.kind === "blocked";
                        return (
                          <div
                            key={thread.id}
                            className={cn(
                              "group relative mx-3 rounded-[13px] transition-colors",
                              selected ? "bg-[var(--eh-surface-raised)]" : "hover:bg-[var(--eh-hover)]",
                            )}
                          >
                            <button
                              type="button"
                              data-testid={`sidebar-thread-row-${thread.id}`}
                              aria-current={selected ? "true" : undefined}
                              onClick={() => onOpenThread(thread.id)}
                              className="flex w-full items-start gap-[13px] px-3 py-[11px] text-left"
                            >
                              {!showPhasePill && <ThreadStatusGlyph group={thread.group} />}

                              <div className="min-w-0 flex-1">
                                <span className="flex min-w-0 items-center gap-1.5">
                                  <span className="truncate text-chat leading-[1.45] font-semibold tracking-[-0.012em] text-[var(--eh-text)]">
                                    {thread.title}
                                  </span>
                                  {showPhasePill && <ThreadStatusPill phase={phase} />}
                                  {thread.externalUrl && (
                                    <span
                                      role="link"
                                      tabIndex={0}
                                      aria-label={`Open external link for ${thread.title}`}
                                      onClick={(e) => {
                                        e.stopPropagation();
                                        onOpenExternal(thread.externalUrl!);
                                      }}
                                      onKeyDown={(e) => {
                                        if (e.key === "Enter" || e.key === " ") {
                                          e.preventDefault();
                                          e.stopPropagation();
                                          onOpenExternal(thread.externalUrl!);
                                        }
                                      }}
                                      className="inline-flex shrink-0 text-[var(--eh-text-faint)] opacity-0 transition group-hover:opacity-100 hover:text-[var(--eh-text)] focus:opacity-100"
                                    >
                                      <Icon name="external-link" className="h-3 w-3" aria-hidden="true" />
                                    </span>
                                  )}
                                </span>

                                <div className="truncate text-tab leading-[1.5] text-[var(--eh-text-muted)]">{thread.subtitle}</div>

                                {thread.group === "working" && thread.progressFraction != null && (
                                  <div
                                    data-testid="thread-progress-hairline"
                                    className="mt-[9px] h-[3px] w-[200px] max-w-full overflow-hidden rounded-full bg-[var(--eh-border)]"
                                  >
                                    <div
                                      className="h-full rounded-full bg-[var(--eh-text)] transition-[width] duration-300"
                                      style={{ width: `${Math.max(4, Math.round(thread.progressFraction * 100))}%` }}
                                    />
                                  </div>
                                )}

                                {showPrLine && (
                                  <div
                                    data-testid={`thread-pr-branch-${thread.id}`}
                                    className="mt-1 flex items-center gap-1 text-meta tabular-nums text-[var(--eh-text-faint)]"
                                  >
                                    <Icon name="git-branch" className="h-3 w-3 shrink-0" aria-hidden="true" />
                                    <span>{`#${thread.prNumber}`}</span>
                                  </div>
                                )}
                              </div>

                              <span className="flex shrink-0 items-center gap-[9px] self-start text-meta tabular-nums text-[var(--eh-text-faint)]">
                                {thread.unread && !thread.timeLabel ? (
                                  <span
                                    data-testid={`thread-unread-dot-${thread.id}`}
                                    aria-label="Unread"
                                    className="inline-block h-1.5 w-1.5 rounded-full bg-[var(--eh-text)]"
                                  />
                                ) : thread.timeLabel ? (
                                  <span>{thread.timeLabel}</span>
                                ) : null}
                                <CastTile role={roleForWho(thread.teammate ?? thread.workerName ?? "lead")} size={24} radius={7} />
                              </span>
                            </button>
                          </div>
                        );
                      })}
                    </div>
                  )}
                </section>
              );
            })}
          </div>
        )}
      </div>
    </div>
  );
}
