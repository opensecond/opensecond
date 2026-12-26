// License: PolyForm-Noncommercial-1.0.0

import { useEffect, useMemo, useState } from "react";
import type { Issue, ThreadSummary } from "@opensecond/api-types";
import { DEFAULT_DONE_WINDOW_DAYS, findWorkItems } from "@opensecond/client-sync/workItemSelectors";
import {
  projectLegacyOlderIssuesFallback,
  projectPr5OlderIssues,
  type Pr5OlderIssueRowView,
} from "@opensecond/client-sync/workItemPresentation";
import { Icon, IconButton, cn } from "@/design-system/index.ts";
import { useWorkspace } from "@/state/WorkspaceContext.tsx";
import { WorkItemGlyph } from "./WorkItemGlyph.tsx";

export interface OlderIssuesPanelProps {
  spaceId: number | null;
  onSelectThread: (threadId: number) => void;
  onClose: () => void;
}

/**
 * 440px right slide-over panel opened by `"Find older or cancelled"` at the end of Done (Doop `YPG1HN3X9X`).
 * Before typing: lists older Done (> 14 days) and cancelled issues, newest first.
 * When typing: searches every issue, including active board issues.
 */
export function OlderIssuesPanel({ spaceId, onSelectThread, onClose }: OlderIssuesPanelProps) {
  const client = useWorkspace((s) => s.getClient());
  const state = useWorkspace((s) => s.state);
  const [query, setQuery] = useState("");
  const [debouncedQuery, setDebouncedQuery] = useState("");
  const [threads, setThreads] = useState<ThreadSummary[]>([]);
  const [fallbackTasks, setFallbackTasks] = useState<Issue[]>([]);
  const [loading, setLoading] = useState(true);

  useEffect(() => {
    const trimmed = query.trim();
    if (trimmed === debouncedQuery) return;
    const timer = setTimeout(() => setDebouncedQuery(trimmed), 220);
    return () => clearTimeout(timer);
  }, [debouncedQuery, query]);

  useEffect(() => {
    let active = true;
    const load = async () => {
      if (!client) {
        if (active) setLoading(false);
        return;
      }
      setLoading(true);
      try {
        const [threadRes, taskRes] = await Promise.all([
          client.listThreads({ spaceId: spaceId ?? undefined, includeArchived: true, limit: 200 }).catch(() => ({ threads: [] })),
          client
            .listTasks({ spaceId: spaceId ?? undefined, closed: true, archived: true, q: debouncedQuery || undefined, limit: 100 })
            .catch(() => []),
        ]);
        if (!active) return;
        setThreads(threadRes.threads ?? []);
        setFallbackTasks(taskRes ?? []);
      } finally {
        if (active) setLoading(false);
      }
    };
    load().catch(() => undefined);
    return () => {
      active = false;
    };
  }, [client, debouncedQuery, spaceId]);

  const rows = useMemo((): Pr5OlderIssueRowView[] => {
    const hits = findWorkItems(threads, {
      spaceId: spaceId ?? undefined,
      query: query.trim() || undefined,
      doneWindowDays: DEFAULT_DONE_WINDOW_DAYS,
      includeCanceled: true,
      includeOlderDone: true,
    });
    const projected = projectPr5OlderIssues(hits, { query, doneWindowDays: DEFAULT_DONE_WINDOW_DAYS });
    if (projected.length > 0) return projected;

    return projectLegacyOlderIssuesFallback([...fallbackTasks, ...(state?.issues ?? [])], {
      spaceId,
      query,
      doneWindowDays: DEFAULT_DONE_WINDOW_DAYS,
      excludeThreadIds: new Set(projected.map((r) => r.threadId)),
    });
  }, [fallbackTasks, query, spaceId, state?.issues, threads]);

  return (
    <aside data-testid="older-issues-panel" aria-label="Older issues" className="iss-panel">
      <div className="flex h-16 shrink-0 items-center justify-between border-b border-[var(--iss-card-border)] px-6">
        <span className="text-header font-semibold tracking-[-0.015em] text-[var(--eh-text)]">Older issues</span>
        <IconButton
          size="sm"
          variant="ghost"
          data-testid="older-issues-close"
          aria-label="Close older issues"
          icon={<Icon name="x" className="h-4 w-4" />}
          onClick={onClose}
        />
      </div>

      <div className="min-h-0 flex-1 overflow-y-auto px-6 py-5">
        <div className="mb-2.5 flex h-11 items-center gap-2.5 rounded-full bg-[var(--eh-surface-raised)] px-4 text-[var(--iss-faint)]">
          <Icon name="search" className="h-[18px] w-[18px] shrink-0" />
          <input
            type="search"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="Search issues"
            aria-label="Search issues"
            data-testid="older-issues-search"
            autoFocus
            className="min-w-0 flex-1 bg-transparent text-body-lg text-[var(--eh-text)] placeholder:text-[var(--iss-faint)] focus:outline-none"
          />
        </div>

        {loading && rows.length === 0 ? (
          <p className="py-4 text-body text-[var(--iss-faint)]">Searching…</p>
        ) : rows.length === 0 ? (
          <p className="py-4 text-body text-[var(--iss-faint)]">{query.trim() ? "No matching issues" : "No older or cancelled issues"}</p>
        ) : (
          <div data-testid="older-issues-results">
            {rows.map((row, idx) => (
              <button
                key={row.threadId}
                type="button"
                data-testid={`older-issue-row-${row.threadId}`}
                onClick={() => onSelectThread(row.threadId)}
                className={cn(
                  "flex w-full items-start gap-3 py-3 text-left transition-colors hover:opacity-80",
                  idx > 0 && "border-t border-[var(--iss-card-border)]",
                )}
              >
                <WorkItemGlyph state={row.glyph} size={16} className="mt-0.5" />
                <div className="min-w-0 flex-1">
                  <div className="text-chat leading-5 font-medium text-[var(--eh-text)]">{row.title}</div>
                  <small className="mt-0.5 block text-list leading-[18px] text-[var(--eh-text-muted)]">{row.subtitle}</small>
                </div>
                <span className="mt-0.5 shrink-0 text-caption font-medium text-[var(--iss-faint)]">{row.key}</span>
              </button>
            ))}
          </div>
        )}
      </div>
    </aside>
  );
}
