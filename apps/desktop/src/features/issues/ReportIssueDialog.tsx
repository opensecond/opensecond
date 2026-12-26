// License: PolyForm-Noncommercial-1.0.0

import { useState } from "react";
import { Button, Dialog, Input, useToast } from "@/design-system/index.ts";
import { useWorkspace } from "@/state/WorkspaceContext.tsx";

export interface ReportIssueDialogProps {
  open: boolean;
  spaceId: number | null;
  channelId: number;
  onClose: () => void;
  onReported: (threadId?: number | null) => void;
}

interface PendingDuplicate {
  key: string;
  title: string;
  taskId: number;
}

/**
 * Dialog triggered by `"Report something"` in the Mac `# issues` Board header.
 * Tracks the report through `client.trackIssue` and handles `"Same thing"` / `"It is new"` matches.
 */
export function ReportIssueDialog({ open, spaceId, channelId, onClose, onReported }: ReportIssueDialogProps) {
  const client = useWorkspace((s) => s.getClient());
  const { pushToast } = useToast();
  const [text, setText] = useState("");
  const [busy, setBusy] = useState(false);
  const [dup, setDup] = useState<PendingDuplicate | null>(null);

  const resetAndClose = () => {
    setText("");
    setDup(null);
    onClose();
  };

  const submitReport = async (opts: { forceNew?: boolean; mergeIntoTaskId?: number } = {}) => {
    const clean = text.trim();
    if (!clean || !client?.trackIssue) return;
    setBusy(true);
    try {
      const reply = await client.trackIssue({
        text: clean,
        spaceId: spaceId ?? undefined,
        channelId,
        forceNew: opts.forceNew,
        mergeIntoTaskId: opts.mergeIntoTaskId,
      });
      if (reply.duplicateFound && reply.duplicate) {
        setDup({
          taskId: reply.duplicate.id,
          key: reply.duplicate.key,
          title: reply.duplicate.title,
        });
        return;
      }
      pushToast({ title: reply.merged ? `Linked to ${reply.key ?? "issue"}` : "Reported to # issues", tone: "success" });
      onReported(reply.room ?? null);
      resetAndClose();
    } catch (err) {
      pushToast({
        title: "Could not report issue",
        description: err instanceof Error ? err.message : "Error",
        tone: "danger",
      });
    } finally {
      setBusy(false);
    }
  };

  return (
    <Dialog
      open={open}
      onOpenChange={(next) => {
        if (!next) resetAndClose();
      }}
      title={dup ? `Matches ${dup.key}` : "Report something"}
      description={dup ? "This looks like an issue we already have." : "Describe what broke or needs doing. It starts on the board."}
      footer={
        dup ? (
          <div className="flex justify-end gap-2">
            <Button
              size="sm"
              variant="secondary"
              disabled={busy}
              onClick={() => {
                submitReport({ forceNew: true }).catch(() => undefined);
              }}
            >
              It is new
            </Button>
            <Button
              size="sm"
              variant="primary"
              disabled={busy}
              onClick={() => {
                submitReport({ mergeIntoTaskId: dup.taskId }).catch(() => undefined);
              }}
            >
              Same thing
            </Button>
          </div>
        ) : (
          <div className="flex justify-end gap-2">
            <Button size="sm" variant="ghost" onClick={resetAndClose}>
              Cancel
            </Button>
            <Button
              size="sm"
              variant="primary"
              loading={busy}
              disabled={!text.trim()}
              onClick={() => {
                submitReport().catch(() => undefined);
              }}
            >
              Report
            </Button>
          </div>
        )
      }
    >
      {dup ? (
        <div className="rounded-[12px] border border-[var(--eh-border)] bg-[var(--eh-surface-raised)] px-3.5 py-3 text-body font-medium text-[var(--eh-text)]">
          {dup.title}
        </div>
      ) : (
        <Input
          data-testid="report-issue-input"
          value={text}
          onChange={(e) => setText(e.target.value)}
          placeholder="e.g. Saved cards fail at checkout"
          onKeyDown={(e) => {
            if (e.key === "Enter" && text.trim()) {
              e.preventDefault();
              submitReport().catch(() => undefined);
            }
          }}
          autoFocus
        />
      )}
    </Dialog>
  );
}
