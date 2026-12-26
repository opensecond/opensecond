// License: PolyForm-Noncommercial-1.0.0

import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { IssuesBoardResponse, ThreadSummary } from "@opensecond/api-types";
import {
  buildWorkItemMetaIndex,
  computePr5BoardCounts,
  DEFAULT_DONE_WINDOW_DAYS,
  PR5_BOARD_STAGES,
  PR5_EMPTY_STAGE_COPY,
  PR5_STAGE_LABELS,
  projectPr5BoardCard,
} from "@opensecond/client-sync/workItemPresentation";
import { projectIssuesBoard } from "@opensecond/client-sync/workItemSelectors";
import { Icon } from "@/design-system/index.ts";
import { useWorkspaceSpaces } from "@/features/shell/spaces.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { IssueBoardCard } from "./IssueBoardCard.tsx";
import { IssueDetailPanel } from "./IssueDetailPanel.tsx";
import { useIssuesBoardStore } from "./issuesBoardStore.ts";
import { OlderIssuesPanel } from "./OlderIssuesPanel.tsx";
import { ReportIssueDialog } from "./ReportIssueDialog.tsx";
import "./issuesBoard.css";

export interface IssuesBoardViewProps {
  roomId: number;
}

const EMPTY_THREADS: ThreadSummary[] = [];

/**
 * Lazy-loaded Mac Issues PR 5 Board view (`C37X2i8KBN`, `YPG1HN3X9X`, `l_vvZ0M47M`).
 * Renders strictly 4 stages (`To do`, `Working`, `In review`, `Done`), real stage counts,
 * NO Backlog drawer, NO drag-and-drop, NO GitHub/PR/build labels, and a 440px slide-over panel.
 */
export function IssuesBoardView({ roomId }: IssuesBoardViewProps) {
  const store = useWorkspaceStoreApi();
  const client = useWorkspace((s) => s.getClient());
  const state = useWorkspace((s) => s.state);
  const activeUrl = useWorkspace((s) => s.activeUrl);
  const { activeSpaceId } = useWorkspaceSpaces();
  const scopeKey = `${activeUrl}:${activeSpaceId ?? "all"}`;

  const panel = useIssuesBoardStore((s) => s.panel);
  const reportDialogOpen = useIssuesBoardStore((s) => s.reportDialogOpen);
  const boardRevision = useIssuesBoardStore((s) => s.boardRevision);
  const openIssuePanel = useIssuesBoardStore((s) => s.openIssuePanel);
  const openOlderIssuesPanel = useIssuesBoardStore((s) => s.openOlderIssuesPanel);
  const closeIssuesPanel = useIssuesBoardStore((s) => s.closeIssuesPanel);
  const setReportDialogOpen = useIssuesBoardStore((s) => s.setReportDialogOpen);
  const setBoardCounts = useIssuesBoardStore((s) => s.setBoardCounts);
  const bumpBoardRevision = useIssuesBoardStore((s) => s.bumpBoardRevision);

  const [fetched, setFetched] = useState<{ scopeKey: string; board: IssuesBoardResponse; threads: ThreadSummary[] } | null>(null);
  const [loadingScopeKey, setLoadingScopeKey] = useState<string | null>(scopeKey);
  const fetchSeqRef = useRef(0);
  const activeScopeKeyRef = useRef(scopeKey);
  activeScopeKeyRef.current = scopeKey;

  const fetchBoard = useCallback(async () => {
    const reqSeq = ++fetchSeqRef.current;
    const reqScopeKey = scopeKey;
    if (!client?.workItems) {
      if (fetchSeqRef.current === reqSeq && activeScopeKeyRef.current === reqScopeKey) {
        setLoadingScopeKey(null);
      }
      return;
    }
    setLoadingScopeKey(reqScopeKey);
    try {
      const [board, threadList] = await Promise.all([
        client.workItems.getBoard({
          spaceId: activeSpaceId ?? undefined,
          includeBacklog: false,
          doneWindowDays: DEFAULT_DONE_WINDOW_DAYS,
        }),
        client.listThreads({ spaceId: activeSpaceId ?? undefined, limit: 200 }).catch(() => ({ threads: [] })),
      ]);
      if (fetchSeqRef.current !== reqSeq || activeScopeKeyRef.current !== reqScopeKey) return;
      setFetched({ scopeKey: reqScopeKey, board, threads: threadList.threads ?? [] });
    } finally {
      if (fetchSeqRef.current === reqSeq && activeScopeKeyRef.current === reqScopeKey) {
        setLoadingScopeKey(null);
      }
    }
  }, [activeSpaceId, client, scopeKey]);

  useEffect(() => {
    fetchBoard().catch(() => undefined);
    return () => {
      fetchSeqRef.current += 1;
    };
  }, [boardRevision, fetchBoard, state?.issues]);

  const scopedFetch = fetched && fetched.scopeKey === scopeKey ? fetched : null;
  const boardRes = scopedFetch?.board ?? null;
  const threads = scopedFetch?.threads ?? EMPTY_THREADS;
  const loading = loadingScopeKey === scopeKey && !scopedFetch;

  const projectedBoard = useMemo(() => {
    if (boardRes) {
      return {
        spaceId: boardRes.spaceId,
        doneWindowDays: boardRes.doneWindowDays,
        needsYou: boardRes.needsYou,
        columns: boardRes.columns,
        olderDone: [],
        olderDoneCount: boardRes.olderDoneCount,
        canceled: [],
        canceledCount: boardRes.canceledCount,
      };
    }
    return projectIssuesBoard(threads, {
      spaceId: activeSpaceId ?? undefined,
      includeBacklog: false,
      doneWindowDays: DEFAULT_DONE_WINDOW_DAYS,
    });
  }, [activeSpaceId, boardRes, threads]);

  const counts = useMemo(() => computePr5BoardCounts(projectedBoard), [projectedBoard]);

  useEffect(() => {
    if (!scopedFetch) return;
    setBoardCounts(`${activeUrl}:${activeSpaceId}`, {
      needsCount: counts.needsYouCount,
      openCount: counts.openTotal,
    });
  }, [activeSpaceId, activeUrl, counts.needsYouCount, counts.openTotal, scopedFetch, setBoardCounts]);

  const metaIndex = useMemo(
    () => buildWorkItemMetaIndex({ threads, issues: state?.issues, rooms: state?.rooms }),
    [state?.issues, state?.rooms, threads],
  );

  const cardsByStage = useMemo(() => {
    const mapStage = (items: typeof projectedBoard.columns.todo) =>
      items.map((item) => {
        const meta = metaIndex.byThreadId.get(item.threadId) ?? metaIndex.byKey.get(item.key.toLowerCase());
        return projectPr5BoardCard(item, meta);
      });
    return {
      todo: mapStage(projectedBoard.columns.todo),
      working: mapStage(projectedBoard.columns.working),
      in_review: mapStage(projectedBoard.columns.inReview),
      done: mapStage(projectedBoard.columns.done),
    };
  }, [metaIndex, projectedBoard]);

  const selectedThreadId = panel?.kind === "issue" ? panel.threadId : null;

  return (
    <div data-testid="issues-board-view" className="relative flex min-h-0 flex-1 overflow-hidden bg-[var(--eh-bg)]">
      <div className="min-h-0 flex-1 overflow-auto">
        {loading && !boardRes && threads.length === 0 ? (
          <div className="p-6 text-body text-[var(--iss-faint)]">Loading board…</div>
        ) : (
          <div className="iss-board-grid">
            {PR5_BOARD_STAGES.map((stage) => {
              const cards = cardsByStage[stage];
              return (
                <section key={stage} data-testid={`issues-column-${stage}`} aria-label={PR5_STAGE_LABELS[stage]}>
                  <header className="iss-col-header">
                    <span>{PR5_STAGE_LABELS[stage]}</span>
                    <span data-testid={`issues-column-count-${stage}`} className="iss-col-count">
                      {cards.length}
                    </span>
                  </header>
                  {cards.length === 0 ? (
                    <p data-testid={`issues-column-empty-${stage}`} className="iss-empty-stage">
                      {PR5_EMPTY_STAGE_COPY[stage]}
                    </p>
                  ) : (
                    cards.map((card) => (
                      <IssueBoardCard
                        key={card.threadId}
                        card={card}
                        selected={selectedThreadId === card.threadId}
                        onSelect={openIssuePanel}
                      />
                    ))
                  )}
                  {stage === "done" && (
                    <button type="button" data-testid="issues-find-older-btn" onClick={openOlderIssuesPanel} className="iss-older-link">
                      <Icon name="search" className="h-4 w-4" />
                      Find older or cancelled
                    </button>
                  )}
                </section>
              );
            })}
          </div>
        )}
      </div>

      {panel?.kind === "issue" && (
        <IssueDetailPanel
          threadId={panel.threadId}
          hostRoomId={roomId}
          onSelectThread={openIssuePanel}
          onClose={closeIssuesPanel}
          onMutated={() => {
            bumpBoardRevision();
            store
              .getState()
              .refreshRoomState()
              .catch(() => undefined);
          }}
        />
      )}

      {panel?.kind === "older" && <OlderIssuesPanel spaceId={activeSpaceId} onSelectThread={openIssuePanel} onClose={closeIssuesPanel} />}

      <ReportIssueDialog
        open={reportDialogOpen}
        spaceId={activeSpaceId}
        channelId={roomId}
        onClose={() => setReportDialogOpen(false)}
        onReported={() => {
          bumpBoardRevision();
          store
            .getState()
            .refreshRoomState()
            .catch(() => undefined);
        }}
      />
    </div>
  );
}
