import { useState } from "react";
import type { ChatMsg, TaskProposal } from "@/api/types.ts";
import type { DesktopRoute } from "@/app/routes.ts";
import { Button, Card, CardDescription, CardTitle, useToast } from "@/design-system/index.ts";
import { useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { openThreadInPane } from "./sidebar/openThread.ts";

export interface ProposalCardsProps {
  message: ChatMsg;
  roomId: number;
  onNavigate?: (route: DesktopRoute) => void;
}

/** A dev preview's answer to Start or Not now, after a beat (`?demo=proposals`). */
function previewSettle(p: TaskProposal, action: "start" | "dismiss"): Promise<TaskProposal> {
  return new Promise((done) =>
    setTimeout(
      () => done(action === "start" ? { ...p, state: "started", taskKey: `E-${900 + p.id}`, threadRoom: 2 } : { ...p, state: "dismissed" }),
      600,
    ),
  );
}

/** The tasks the assistant proposed under an answer: Not now / Start, then Started · View thread or a muted Skipped line. */
export function ProposalCards({ message, roomId }: ProposalCardsProps) {
  const store = useWorkspaceStoreApi();
  const { pushToast } = useToast();
  const [busy, setBusy] = useState<string | null>(null);

  const settle = (p: TaskProposal, action: "start" | "dismiss") => {
    setBusy(action + p.id);
    const s = store.getState();
    (import.meta.env.DEV && s.connectionMode === "preview"
      ? previewSettle(p, action)
      : Promise.resolve(s.getClient()).then(async (client) => (await client!.settleProposal(roomId, p.id, action)).proposal)
    )
      .then((next) =>
        store.setState((prev) => ({
          roomMessages: {
            ...prev.roomMessages,
            [roomId]: (prev.roomMessages[roomId] ?? []).map((m) =>
              m.id === message.id ? { ...m, proposals: m.proposals?.map((q) => (q.id === next.id ? next : q)) } : m,
            ),
          },
        })),
      )
      .finally(() => setBusy(null))
      .catch(() => pushToast({ title: "Couldn't reach the server", tone: "danger" }));
  };

  return (
    <div className="flex max-w-[520px] flex-col gap-2">
      {message.proposals?.map((p) =>
        p.state === "dismissed" ? (
          <p key={p.id} className="truncate text-caption text-[var(--eh-text-faint)]">
            Skipped · {p.title}
          </p>
        ) : (
          <Card key={p.id} className="flex flex-col gap-0.5 px-3.5 py-2.5">
            <span className="text-micro font-medium uppercase tracking-wide text-[var(--eh-text-faint)]">
              Proposed {p.kind === "routine" ? "routine" : "thread"}
            </span>
            <CardTitle className="truncate">{p.title}</CardTitle>
            <CardDescription className="truncate">{p.scope ?? p.summary}</CardDescription>
            {p.state === "started" ? (
              <Button
                variant="link"
                size="sm"
                className="self-start"
                onClick={() =>
                  openThreadInPane(
                    store,
                    p.taskId != null
                      ? { kind: "task", taskId: p.taskId, roomId }
                      : p.threadRoom != null
                        ? { kind: "threadRoom", threadRoomId: p.threadRoom, hostRoomId: roomId }
                        : { kind: "thread", roomId, threadId: `room:${roomId}` },
                  )
                }
              >
                Started · View thread →
              </Button>
            ) : (
              <div className="flex justify-end gap-1.5 pt-1">
                <Button variant="ghost" size="sm" disabled={busy !== null} onClick={() => settle(p, "dismiss")}>
                  Not now
                </Button>
                <Button size="sm" loading={busy === `start${p.id}`} onClick={() => settle(p, "start")}>
                  Start
                </Button>
              </div>
            )}
          </Card>
        ),
      )}
    </div>
  );
}
