import { useEffect, useState } from "react";
import type { BranchTaskReply, ChatMsg } from "@/api/types.ts";
import { Button, Dialog, Input, Switch, Textarea, useToast, Icon } from "@/design-system/index.ts";
import { usePhase3Client } from "@/features/phase3Data.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { openThreadInPane } from "./sidebar/openThread.ts";
import { deriveBranchTaskTitle } from "./messageExtraActions.ts";

export interface BranchTaskDialogProps {
  message: ChatMsg | null;
  onClose: () => void;
  onBranched?: (reply: BranchTaskReply) => void;
}

/** Modal dialog branching any room message into a tracked task and anchored thread. */
export function BranchTaskDialog({ message, onClose, onBranched }: BranchTaskDialogProps) {
  const store = useWorkspaceStoreApi();
  const phaseClient = usePhase3Client();
  const { pushToast } = useToast();
  const connectionMode = useWorkspace((s) => s.connectionMode);

  const [title, setTitle] = useState("");
  const [brief, setBrief] = useState("");
  const [startImmediately, setStartImmediately] = useState(true);
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!message) return;
    setTitle(deriveBranchTaskTitle(message.text));
    setBrief("");
    setStartImmediately(true);
    setSubmitting(false);
    setError(null);
  }, [message]);

  const handleSubmit = async () => {
    if (!message || submitting) return;
    const cleanTitle = title.trim();
    if (!cleanTitle) {
      setError("Give the thread a title.");
      return;
    }
    const cleanBrief = brief.trim();
    setSubmitting(true);
    setError(null);

    try {
      const client = store.getState().getClient() ?? phaseClient;
      if (!client || connectionMode === "preview") {
        const activeRoom = store.getState().activeRoom;
        const previewTaskId = Math.max(900, message.id + 100);
        const previewReply: BranchTaskReply = {
          ok: true,
          task: previewTaskId,
          key: `TASK-${previewTaskId}`,
          room: activeRoom,
          parent: activeRoom,
          anchor: message.id,
          thread: {
            room: activeRoom,
            task: previewTaskId,
            key: `TASK-${previewTaskId}`,
            title: cleanTitle,
            status: startImmediately ? "working" : "todo",
            replies: 0,
          },
        };
        const appendThread = (msgs: ChatMsg[]) =>
          msgs.map((m) => (m.id === message.id ? { ...m, threads: [...(m.threads ?? []), previewReply.thread] } : m));
        store.setState((prev) => {
          const roomMsgs = prev.roomMessages[activeRoom];
          return {
            roomMessages: roomMsgs ? { ...prev.roomMessages, [activeRoom]: appendThread(roomMsgs) } : prev.roomMessages,
            state: prev.state?.chat ? { ...prev.state, chat: appendThread(prev.state.chat) } : prev.state,
          };
        });
        pushToast({ title: `Branched task: ${cleanTitle}`, tone: "success" });
        onBranched?.(previewReply);
        onClose();
        return;
      }

      const reply = await client.branchMessage(message.id, {
        title: cleanTitle,
        ...(cleanBrief ? { brief: cleanBrief } : {}),
        start: startImmediately,
      });
      await store.getState().refreshRoomState();
      openThreadInPane(store, { kind: "task", taskId: reply.task });
      pushToast({ title: `Branched ${reply.key}: ${cleanTitle}`, tone: "success" });
      onBranched?.(reply);
      onClose();
    } catch (err) {
      setError(err instanceof Error ? `Couldn't branch thread: ${err.message}` : "Couldn't branch thread.");
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <Dialog
      open={Boolean(message)}
      onOpenChange={(open) => {
        if (!open && !submitting) onClose();
      }}
      title={
        <span className="inline-flex items-center gap-2">
          <Icon name="git-branch" className="h-4 w-4 text-[var(--eh-text)]" aria-hidden="true" />
          <span>Branch as thread</span>
        </span>
      }
      description="Creates a tracked thread anchored to this message and inherits the channel's model and execution target."
      footer={
        <>
          <Button variant="ghost" disabled={submitting} onClick={onClose}>
            Cancel
          </Button>
          <Button
            variant="primary"
            loading={submitting}
            data-testid="branch-task-submit"
            onClick={() => {
              handleSubmit().catch(() => undefined);
            }}
          >
            {startImmediately ? "Branch & Start" : "Branch Thread"}
          </Button>
        </>
      }
    >
      <div className="flex flex-col gap-3" data-testid="branch-task-dialog">
        <Input
          label="Thread title"
          value={title}
          onChange={(e) => setTitle(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter" && !e.shiftKey) {
              e.preventDefault();
              handleSubmit().catch(() => undefined);
            }
          }}
          placeholder="Thread title"
        />

        <Textarea
          label="Extra instructions (optional)"
          value={brief}
          onChange={(e) => setBrief(e.target.value)}
          rows={3}
          maxRows={6}
          placeholder="Add context or acceptance criteria…"
        />

        <Switch
          checked={startImmediately}
          onCheckedChange={setStartImmediately}
          label="Start working right away"
          description="Launches an immediate run in the branched thread."
        />

        {error && (
          <div
            data-testid="branch-task-error"
            className="rounded-[var(--eh-radius-md)] bg-[var(--eh-danger-soft)] px-3 py-2 text-caption text-[var(--eh-danger-text)]"
          >
            {error}
          </div>
        )}
      </div>
    </Dialog>
  );
}
