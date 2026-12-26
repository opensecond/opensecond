// License: PolyForm-Noncommercial-1.0.0

import { create } from "zustand";

export type IssuesRoomViewMode = "board" | "chat";

export type IssuesSidePanel = null | { kind: "issue"; threadId: number } | { kind: "older" };

export interface IssuesBoardSpaceCounts {
  needsCount: number;
  openCount: number;
}

interface IssuesBoardStoreState {
  viewByRoom: Record<number, IssuesRoomViewMode>;
  panel: IssuesSidePanel;
  reportDialogOpen: boolean;
  boardCountsBySpace: Record<string, IssuesBoardSpaceCounts>;
  boardRevision: number;
  setIssuesRoomView: (roomId: number, mode: IssuesRoomViewMode) => void;
  openIssuePanel: (threadId: number) => void;
  openOlderIssuesPanel: () => void;
  closeIssuesPanel: () => void;
  setReportDialogOpen: (open: boolean) => void;
  setBoardCounts: (spaceKey: string, counts: IssuesBoardSpaceCounts) => void;
  bumpBoardRevision: () => void;
}

/** Lightweight UI state for `# issues` Board/Chat toggle, side panels, and live header counts. */
export const useIssuesBoardStore = create<IssuesBoardStoreState>((set) => ({
  viewByRoom: {},
  panel: null,
  reportDialogOpen: false,
  boardCountsBySpace: {},
  boardRevision: 0,
  setIssuesRoomView: (roomId, mode) =>
    set((s) => ({
      viewByRoom: s.viewByRoom[roomId] === mode ? s.viewByRoom : { ...s.viewByRoom, [roomId]: mode },
      ...(mode === "chat" ? { panel: null } : {}),
    })),
  openIssuePanel: (threadId) => set({ panel: { kind: "issue", threadId } }),
  openOlderIssuesPanel: () => set({ panel: { kind: "older" } }),
  closeIssuesPanel: () => set({ panel: null }),
  setReportDialogOpen: (open) => set({ reportDialogOpen: open }),
  setBoardCounts: (spaceKey, counts) =>
    set((s) => {
      const prev = s.boardCountsBySpace[spaceKey];
      if (prev && prev.needsCount === counts.needsCount && prev.openCount === counts.openCount) return s;
      return { boardCountsBySpace: { ...s.boardCountsBySpace, [spaceKey]: counts } };
    }),
  bumpBoardRevision: () => set((s) => ({ boardRevision: s.boardRevision + 1 })),
}));

/** Returns the active view mode for an `# issues` room (defaults to `"board"`). */
export function useIssuesRoomView(roomId: number): IssuesRoomViewMode {
  return useIssuesBoardStore((s) => s.viewByRoom[roomId] ?? "board");
}
