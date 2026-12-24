import { useEffect, useMemo, useState } from "react";
import type { ComputePreviewResponse, Issue, RoomRow } from "@/api/types.ts";
import { Badge, Button, Dialog, DialogBody, Icon, Select, Textarea, useToast } from "@/design-system/index.ts";
import { fireAndForget, usePhase3Client } from "@/features/phase3Data.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { defaultHandoffRoom, handoffMessage, handoffRooms } from "./personalTasks.ts";

const EMPTY_ROOMS: readonly RoomRow[] = [];

export interface HandoffDialogProps {
  /** The personal task to hand over; null keeps the dialog closed. */
  task: Pick<Issue, "id" | "key" | "title" | "body" | "pid" | "spaceId" | "channelId"> | null;
  onClose: () => void;
  /** Called once the task belongs to the assistant (before the app moves to its room). */
  onHandedOff?: (taskId: number, roomId: number) => void;
}

/**
 * The one-way bridge from the person's list to the assistant: pick a Room (the task's project room by default) and an
 * optional note. The task becomes the assistant's, the room gets the hand-off as a message, and the app opens the room.
 */
export function HandoffDialog({ task, onClose, onHandedOff }: HandoffDialogProps) {
  const store = useWorkspaceStoreApi();
  const client = usePhase3Client();
  const { pushToast } = useToast();
  const rooms = useWorkspace((s) => s.state?.rooms ?? EMPTY_ROOMS);
  const spaces = useWorkspace((s) => s.spaces);
  const activeSpaceId = useWorkspace((s) => s.activeSpaceId);
  const emberName = useWorkspace((s) => s.state?.emberName?.name?.trim() || "Ember");
  const isPreview = useWorkspace((s) => s.connectionMode === "preview");

  const choices = useMemo(() => handoffRooms(rooms), [rooms]);
  const spaceNameById = useMemo(() => new Map(spaces.map((s) => [s.id, s.name])), [spaces]);
  const [roomId, setRoomId] = useState<string>("1");
  const [note, setNote] = useState("");
  const [sending, setSending] = useState(false);
  const [computePreview, setComputePreview] = useState<ComputePreviewResponse | null>(null);

  useEffect(() => {
    if (!task) return;
    const preferred =
      task.channelId != null && choices.some((r) => r.id === task.channelId) ? task.channelId : defaultHandoffRoom(task, rooms);
    setRoomId(String(preferred));
    setNote("");
  }, [choices, rooms, task]);

  const targetRoomId = Number.parseInt(roomId, 10) || 1;
  const targetRoom = choices.find((r) => r.id === targetRoomId);
  const targetSpaceId = targetRoom?.space ?? task?.spaceId ?? activeSpaceId;

  useEffect(() => {
    if (!task || !client || isPreview) {
      setComputePreview(null);
      return undefined;
    }
    const ctrl = new AbortController();
    client
      .previewCompute({ spaceId: targetSpaceId, actor: { kind: "team_lead", agentId: "main" } }, ctrl.signal)
      .then((res) => {
        if (!ctrl.signal.aborted && res?.selected && res?.directive) setComputePreview(res);
      })
      .catch(() => {
        if (!ctrl.signal.aborted) setComputePreview(null);
      });
    return () => ctrl.abort();
  }, [client, isPreview, targetSpaceId, task]);

  const handOff = async () => {
    if (!task) return;
    const target = Number.parseInt(roomId, 10);
    const roomName = choices.find((r) => r.id === target)?.name ?? emberName;
    setSending(true);
    try {
      // Ownership first: if it fails, nothing was said in the room.
      if (client) {
        await client.applySettings({
          taskSet: {
            id: task.id,
            owner: "assistant",
            ...(targetSpaceId ? { spaceId: targetSpaceId } : {}),
            channelId: target,
          },
        });
      }
      await store.getState().sendPrompt(target, handoffMessage(task, note, emberName));
      onHandedOff?.(task.id, target);
      onClose();
      if (client) await store.getState().refreshRoomState();
      store.getState().selectRoom(target);
      pushToast({ tone: "success", title: `Handed off to ${emberName}`, description: `${task.title} · in ${roomName}` });
    } catch (err: unknown) {
      pushToast({
        tone: "danger",
        title: "Could not hand off",
        description: err instanceof Error ? err.message : "The task stays on your list.",
      });
    } finally {
      setSending(false);
    }
  };

  return (
    <Dialog
      open={task !== null}
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
      size="sm"
      title={`Hand off to ${emberName}`}
      description="It leaves your list and continues as a thread in the channel you pick."
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            Cancel
          </Button>
          <Button
            variant="primary"
            data-testid="handoff-confirm"
            loading={sending}
            iconLeft={<Icon name="send" className="h-3.5 w-3.5" aria-hidden="true" />}
            onClick={() => fireAndForget(handOff())}
          >
            Hand off
          </Button>
        </>
      }
    >
      <DialogBody>
        {task && (
          <div data-testid="handoff-dialog" className="flex flex-col gap-3.5">
            <div className="rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-inset-bg)] px-3 py-2.5">
              <div className="text-list font-medium text-[var(--eh-text)]">{task.title}</div>
            </div>
            <Select
              label="Channel"
              aria-label="Channel"
              value={roomId}
              onChange={setRoomId}
              options={choices.map((r) => {
                const sp = spaces.length > 1 && r.space ? spaceNameById.get(r.space) : undefined;
                const prefix = r.visibility === "public" ? "# " : "";
                return { value: String(r.id), label: sp ? `${prefix}${r.name} · ${sp}` : `${prefix}${r.name}` };
              })}
            />
            <Textarea
              label="Note (optional)"
              placeholder="Anything that helps: what done looks like, links, who to ask…"
              value={note}
              onChange={(e) => setNote(e.target.value)}
              autoGrow
              maxRows={6}
            />
            {computePreview && (
              <div
                data-testid="handoff-compute-preview"
                className="flex flex-wrap items-center justify-between gap-2 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] px-3 py-2 text-caption"
              >
                <span className="truncate text-[var(--eh-text)]">
                  Routes to {computePreview.selected.driver} · {computePreview.selected.model}
                </span>
                {computePreview.requiresCrossEngineHandoff && <Badge tone="warn">Lossless cross-engine handoff</Badge>}
              </div>
            )}
          </div>
        )}
      </DialogBody>
    </Dialog>
  );
}
