import { HATCH_SUGGESTION_CHIPS, parseBotHatchedBlock, type BotHatchedBlockData } from "@opensecond/client-sync/mentionsAndActions";
import { useEffect, useState } from "react";
import type { AgentRow } from "@/api/types.ts";
import type { DesktopRoute } from "@/app/routes.ts";
import { Button, Dialog, Input, useToast } from "@/design-system/index.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { BotHatchedCard } from "./Phase3InlineBlocks.tsx";

interface HatchAgentResponse {
  agent: AgentRow;
  dmRoomId: number;
  block: Record<string, unknown>;
}

export interface HatchBotDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  roomId?: number | null;
  onNavigate?: (route: DesktopRoute) => void;
}

/** Zero-form bot creation dialog triggered from the `+ New bot` footer in the `@` mention list. */
export function HatchBotDialog({ open, onOpenChange, roomId, onNavigate }: HatchBotDialogProps) {
  const store = useWorkspaceStoreApi();
  const client = useWorkspace((s) => s.getClient());
  const spaceId = useWorkspace((s) => (roomId != null ? s.state?.rooms?.find((r) => r.id === roomId)?.space : undefined));
  const { pushToast } = useToast();

  const [prompt, setPrompt] = useState("");
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [hatched, setHatched] = useState<BotHatchedBlockData | null>(null);

  useEffect(() => {
    if (!open) return;
    setPrompt("");
    setSubmitting(false);
    setError(null);
    setHatched(null);
  }, [open]);

  const submit = async () => {
    const clean = prompt.trim();
    if (!clean || submitting) return;
    if (!client?.transport) {
      setError("Connect to a server to create a bot.");
      return;
    }
    setSubmitting(true);
    setError(null);
    try {
      const res = await client.transport.post<HatchAgentResponse>("agents/hatch", {
        prompt: clean,
        ...(typeof spaceId === "number" ? { spaceId } : {}),
        ...(typeof roomId === "number" && roomId > 0 ? { roomId } : {}),
      });
      const parsed = parseBotHatchedBlock({ kind: "bot_hatched", payload: res.block }) ?? {
        kind: "bot_hatched" as const,
        agentId: res.agent.id,
        name: res.agent.name,
        purpose: clean,
        dmRoomId: res.dmRoomId,
      };
      setHatched({ ...parsed, dmRoomId: parsed.dmRoomId ?? res.dmRoomId });
      store
        .getState()
        .refreshRoomState(roomId ?? undefined)
        .catch(() => undefined);
    } catch (err) {
      const message = err instanceof Error ? err.message : "Could not create bot.";
      setError(message);
      pushToast({ title: "Could not create bot", description: message, tone: "danger" });
    } finally {
      setSubmitting(false);
    }
  };

  const go = (route: DesktopRoute) => {
    onOpenChange(false);
    (onNavigate ?? store.getState().navigate)(route);
  };

  return (
    <Dialog
      open={open}
      onOpenChange={(next) => !submitting && onOpenChange(next)}
      title="New bot"
      description="What should your new bot do?"
      footer={
        hatched ? undefined : (
          <>
            <Button variant="ghost" disabled={submitting} onClick={() => onOpenChange(false)}>
              Cancel
            </Button>
            <Button
              variant="primary"
              loading={submitting}
              disabled={!prompt.trim()}
              data-testid="hatch-bot-submit"
              onClick={() => {
                submit().catch(() => undefined);
              }}
            >
              Create bot
            </Button>
          </>
        )
      }
    >
      {hatched ? (
        <BotHatchedCard payload={hatched} onNavigate={go} onLater={() => onOpenChange(false)} testIdPrefix="hatch-bot" />
      ) : (
        <div data-testid="hatch-bot-dialog" className="flex flex-col gap-3">
          <Input
            label="Prompt"
            data-testid="hatch-bot-input"
            value={prompt}
            onChange={(e) => setPrompt(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter" && !e.shiftKey) {
                e.preventDefault();
                submit().catch(() => undefined);
              }
            }}
            placeholder="Describe what this bot should handle…"
          />
          <div className="flex flex-wrap gap-1.5">
            {HATCH_SUGGESTION_CHIPS.map((chip) => (
              <button
                key={chip}
                type="button"
                data-testid="hatch-suggestion-chip"
                onClick={() => setPrompt(chip)}
                className="rounded-full border border-[var(--eh-border)] bg-[var(--eh-surface-raised)] px-2.5 py-1 text-left text-caption text-[var(--eh-text-muted)] hover:text-[var(--eh-text)]"
              >
                {chip}
              </button>
            ))}
          </div>
          {error && (
            <div
              data-testid="hatch-bot-error"
              className="rounded-[var(--eh-radius-md)] bg-[var(--eh-danger-soft)] px-3 py-2 text-caption text-[var(--eh-danger-text)]"
            >
              {error}
            </div>
          )}
        </div>
      )}
    </Dialog>
  );
}
