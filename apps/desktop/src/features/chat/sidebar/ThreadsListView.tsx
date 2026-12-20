import { useState, type FormEvent } from "react";
import { Button, Icon, Input, Textarea, cn, useToast } from "@/design-system/index.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { patchRoomPreviewEdits, setRoomSidebarFilter, setRoomSidebarSearch, type ThreadFilterMode } from "./roomSidebarStore.ts";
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
}

const SECTION_META: readonly { key: ThreadGroupKey; label: string }[] = [
  { key: "waiting", label: "Waiting on you" },
  { key: "working", label: "Working" },
  { key: "idle", label: "Idle" },
  { key: "resolved", label: "Resolved" },
];

const FILTER_OPTIONS: readonly { value: ThreadFilterMode; label: string }[] = [
  { value: "all", label: "All" },
  { value: "waiting", label: "Waiting" },
  { value: "working", label: "Working" },
  { value: "idle", label: "Idle" },
  { value: "resolved", label: "Resolved" },
];

function ThreadStatusGlyph({ group }: { group: ThreadGroupKey }) {
  if (group === "waiting") {
    return (
      <svg width="14" height="14" viewBox="0 0 14 14" fill="none" aria-hidden="true" className="mt-[2px] shrink-0 text-[var(--eh-warn)]">
        <circle cx="7" cy="7" r="5.5" stroke="currentColor" strokeWidth="1.25" />
        <path d="M7 1.5A5.5 5.5 0 0 1 7 12.5V1.5Z" fill="currentColor" />
      </svg>
    );
  }
  if (group === "working") {
    return (
      <Icon
        name="circle-dashed"
        className="mt-[2px] h-3.5 w-3.5 shrink-0 animate-[spin_6s_linear_infinite] text-[var(--eh-text-muted)]"
        aria-hidden="true"
      />
    );
  }
  if (group === "resolved") {
    return <Icon name="check-circle" className="mt-[2px] h-3.5 w-3.5 shrink-0 text-[var(--eh-text-faint)]" aria-hidden="true" />;
  }
  return <Icon name="circle-dashed" className="mt-[2px] h-3.5 w-3.5 shrink-0 text-[var(--eh-text-faint)]" aria-hidden="true" />;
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
}: ThreadsListViewProps) {
  const store = useWorkspaceStoreApi();
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const { pushToast } = useToast();

  const [filterOpen, setFilterOpen] = useState(false);
  const [expanded, setExpanded] = useState<Record<ThreadGroupKey, boolean>>({
    waiting: true,
    working: true,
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
      const created = await client.createTask({
        title,
        ...(body ? { body } : {}),
        channelId: roomId,
      });
      setNewTitle("");
      setNewBody("");
      onCancelCreate();
      onCreated?.();
      await store
        .getState()
        .refreshRoomState()
        .catch(() => undefined);
      onOpenThread(`task:${created.id}`);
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

  const sections = SECTION_META.map((meta) => ({
    ...meta,
    items: grouped[meta.key],
  })).filter((s) => s.items.length > 0);

  return (
    <div data-testid="threads-list-view" className="flex min-h-0 flex-1 flex-col overflow-hidden">
      {/* Search row + filter toggle */}
      <div className="shrink-0 px-3 pt-3 pb-2">
        <div className="flex items-center gap-1.5">
          <div className="relative min-w-0 flex-1">
            <Icon
              name="search"
              className="pointer-events-none absolute top-1/2 left-2.5 h-3.5 w-3.5 -translate-y-1/2 text-[var(--eh-text-faint)]"
              aria-hidden="true"
            />
            <input
              type="text"
              data-testid="threads-search-input"
              aria-label="Search threads"
              value={searchQuery}
              onChange={(e) => setRoomSidebarSearch(roomId, e.target.value)}
              placeholder="Search threads"
              className="h-8 w-full rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-input-bg)] pr-2.5 pl-8 text-list text-[var(--eh-text)] placeholder:text-[var(--eh-text-faint)] focus:border-[var(--eh-border-heavy)] focus:outline-none"
            />
          </div>
          <button
            type="button"
            data-testid="threads-filter-toggle"
            aria-label="Filter threads"
            aria-expanded={filterOpen}
            onClick={() => setFilterOpen((v) => !v)}
            className={cn(
              "inline-flex h-8 w-8 shrink-0 items-center justify-center rounded-[var(--eh-radius-md)] transition-colors",
              filterOpen || filterMode !== "all"
                ? "bg-[var(--eh-selected-bg)] text-[var(--eh-text)]"
                : "text-[var(--eh-text-muted)] hover:bg-[var(--eh-hover)] hover:text-[var(--eh-text)]",
            )}
          >
            <Icon name="sliders" className="h-3.5 w-3.5" aria-hidden="true" />
          </button>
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
          className="mx-3 mb-2 flex shrink-0 flex-col gap-2 rounded-[var(--eh-radius-card)] bg-[var(--eh-surface-raised)]/65 p-3"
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

      {/* Flat grouped thread sections */}
      <div className="min-h-0 flex-1 overflow-y-auto px-2 pb-4">
        {sections.length === 0 ? (
          <div className="px-3 py-8 text-center text-caption text-[var(--eh-text-faint)]">
            {searchQuery.trim() || filterMode !== "all" ? "No threads match this filter." : "No threads in this channel yet."}
          </div>
        ) : (
          <div className="flex flex-col gap-3">
            {sections.map((section) => {
              const isOpen = expanded[section.key];
              return (
                <section key={section.key} data-testid={`threads-section-${section.key}`}>
                  <button
                    type="button"
                    data-testid={`threads-section-toggle-${section.key}`}
                    aria-expanded={isOpen}
                    onClick={() => handleToggleSection(section.key)}
                    className="flex w-full items-center gap-1.5 rounded-[var(--eh-radius-row)] px-2 py-1 text-left text-caption font-medium text-[var(--eh-text-faint)] transition-colors hover:text-[var(--eh-text-muted)]"
                  >
                    <span>
                      {section.label} · {section.items.length}
                    </span>
                    <Icon name={isOpen ? "chevron-down" : "chevron-right"} className="h-3 w-3 shrink-0" aria-hidden="true" />
                  </button>

                  {isOpen && (
                    <div className="mt-0.5 flex flex-col gap-0.5">
                      {section.items.map((thread) => (
                        <div
                          key={thread.id}
                          className="group relative rounded-[var(--eh-radius-row)] transition-colors hover:bg-[var(--eh-hover)]"
                        >
                          <button
                            type="button"
                            data-testid={`sidebar-thread-row-${thread.id}`}
                            onClick={() => onOpenThread(thread.id)}
                            className="flex w-full items-start gap-2.5 px-2 py-2 text-left"
                          >
                            {/* Left status glyph + optional L-branch connector */}
                            <div className="flex w-3.5 shrink-0 flex-col items-center">
                              <ThreadStatusGlyph group={thread.group} />
                              {thread.prNumber != null && (
                                <span
                                  aria-hidden="true"
                                  className={cn(
                                    "mt-1 ml-[6px] w-2.5 rounded-bl-[5px] border-b border-l border-[var(--eh-border)]",
                                    thread.group === "working" && thread.progressFraction != null ? "h-[30px]" : "h-[20px]",
                                  )}
                                />
                              )}
                            </div>

                            {/* Right content column */}
                            <div className="min-w-0 flex-1">
                              <div className="flex items-center justify-between gap-2">
                                <span className="flex min-w-0 items-center gap-1.5">
                                  <span className="truncate text-list font-medium text-[var(--eh-text)]">{thread.title}</span>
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
                                      className="inline-flex shrink-0 text-[var(--eh-text-faint)] transition-colors hover:text-[var(--eh-text)]"
                                    >
                                      <Icon name="external-link" className="h-3 w-3" aria-hidden="true" />
                                    </span>
                                  )}
                                </span>
                                <span className="shrink-0">
                                  {thread.unread && !thread.timeLabel ? (
                                    <span
                                      data-testid={`thread-unread-dot-${thread.id}`}
                                      aria-label="Unread"
                                      className="inline-block h-1.5 w-1.5 rounded-full bg-[var(--eh-text)]"
                                    />
                                  ) : thread.timeLabel ? (
                                    <span className="text-micro tabular-nums text-[var(--eh-text-faint)]">{thread.timeLabel}</span>
                                  ) : null}
                                </span>
                              </div>

                              <div className="mt-0.5 truncate text-caption text-[var(--eh-text-muted)]">{thread.subtitle}</div>

                              {thread.group === "working" && thread.progressFraction != null && (
                                <div
                                  data-testid="thread-progress-hairline"
                                  className="mt-1.5 h-[2px] w-32 overflow-hidden rounded-full bg-[var(--eh-border-subtle)]"
                                >
                                  <div
                                    className="h-full rounded-full bg-[var(--eh-text-muted)] transition-[width] duration-300"
                                    style={{ width: `${Math.max(4, Math.round(thread.progressFraction * 100))}%` }}
                                  />
                                </div>
                              )}

                              {thread.prNumber != null && (
                                <div
                                  data-testid={`thread-pr-branch-${thread.id}`}
                                  className="mt-1 flex items-center gap-1 pl-1 text-micro tabular-nums text-[var(--eh-text-faint)]"
                                >
                                  <Icon name="git-branch" className="h-3 w-3 shrink-0" aria-hidden="true" />
                                  <span>{`#${thread.prNumber}`}</span>
                                </div>
                              )}
                            </div>
                          </button>
                        </div>
                      ))}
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
