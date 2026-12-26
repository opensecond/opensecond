// License: PolyForm-Noncommercial-1.0.0

import type { TrackIssueReply, TrackIssueRequest } from "@/api";

export interface DuplicateReportAction {
  text: string;
  style?: "default" | "cancel" | "destructive";
  onPress: () => void;
}

export interface SubmitBoardIssueReportParams {
  text: string;
  spaceId?: number;
  channelId: number;
  trackIssue: (request: TrackIssueRequest) => Promise<TrackIssueReply>;
  onSuccessRefresh: () => void;
  restoreDraft: (text: string) => void;
  promptDuplicate: (title: string, message: string, buttons: DuplicateReportAction[]) => void;
  showError: (title: string, message: string) => void;
}

function errorMessage(err: unknown): string {
  return err instanceof Error && err.message.trim() ? err.message : "Try again.";
}

/**
 * Submits a report from the Mobile `# issues` Board composer.
 * Handles duplicate matches (`Same thing` / `It is new` / `Cancel`) and restores the draft on error or cancel.
 */
export async function submitBoardIssueReport(params: SubmitBoardIssueReportParams): Promise<void> {
  const clean = params.text.trim();
  if (!clean) return;

  const followUp = (overrides: { forceNew?: boolean; mergeIntoTaskId?: number }) => {
    params
      .trackIssue({
        text: clean,
        spaceId: params.spaceId,
        channelId: params.channelId,
        ...overrides,
      })
      .then(() => {
        params.onSuccessRefresh();
      })
      .catch((err: unknown) => {
        params.restoreDraft(clean);
        params.showError("Could not report issue", errorMessage(err));
      });
  };

  try {
    const reply = await params.trackIssue({
      text: clean,
      spaceId: params.spaceId,
      channelId: params.channelId,
    });
    if (reply.duplicateFound && reply.duplicate) {
      const dup = reply.duplicate;
      params.promptDuplicate(`Matches ${dup.key}`, dup.title, [
        {
          text: "Cancel",
          style: "cancel",
          onPress: () => params.restoreDraft(clean),
        },
        {
          text: "It is new",
          onPress: () => followUp({ forceNew: true }),
        },
        {
          text: "Same thing",
          onPress: () => followUp({ mergeIntoTaskId: dup.id }),
        },
      ]);
      return;
    }
    params.onSuccessRefresh();
  } catch (err) {
    params.restoreDraft(clean);
    params.showError("Could not report issue", errorMessage(err));
  }
}
