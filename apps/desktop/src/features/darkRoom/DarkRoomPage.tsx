import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { DarkMessage, DarkRoom } from "@/api/types.ts";
import {
  ActivityLoader,
  tokensToCssVars,
  useTheme,
  Button,
  Dialog,
  Markdown,
  Textarea,
  cn,
  useToast,
  Icon,
} from "@/design-system/index.ts";
import { CHAT_PROSE } from "@/features/chat/agent/agentSurfaces.ts";
import { PREVIEW_DARK_ROOM } from "@/features/phase4PreviewData.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";

function isDarkMine(msg: DarkMessage): boolean {
  if (typeof msg.mine === "boolean") return msg.mine;
  return msg.role === "user";
}

const EMPTY_DARK_ROOM: DarkRoom = {
  model: "",
  where: null,
  busy: false,
  chat: [],
};

/** Off-the-record always-dark room with SSE streaming and distraction-free Zen mode toggle. */
export function DarkRoomPage() {
  const store = useWorkspaceStoreApi();
  const { pushToast } = useToast();
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const isPreview = connectionMode === "preview";

  const [room, setRoom] = useState<DarkRoom>(() => (isPreview ? PREVIEW_DARK_ROOM : EMPTY_DARK_ROOM));
  const [draft, setDraft] = useState("");
  const [writing, setWriting] = useState<string | null>(null);
  const [thinking, setThinking] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [zenMode, setZenMode] = useState(false);
  const [clearConfirmOpen, setClearConfirmOpen] = useState(false);
  const [copiedId, setCopiedId] = useState<number | null>(null);
  const endRef = useRef<HTMLDivElement | null>(null);
  // The preview's simulated reply lands on a timer; leaving the page cancels it, so it never updates an unmounted page.
  const replyTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  useEffect(
    () => () => {
      if (replyTimer.current) clearTimeout(replyTimer.current);
    },
    [],
  );

  // Always dark: over Light it scopes the dark palette with the person's layout options.
  const theme = useTheme();
  const darkVars = useMemo(() => {
    if (theme.scheme === "dark") return undefined;
    const { density, radius, contrast, chatStyle } = theme;
    return tokensToCssVars("dark", { density, radius, contrast, chatStyle });
  }, [theme]);

  const loadDarkRoom = useCallback(async () => {
    const client = store.getState().getClient();
    if (!client || isPreview) {
      setRoom(isPreview ? PREVIEW_DARK_ROOM : EMPTY_DARK_ROOM);
      return;
    }
    try {
      const next = await client.getDarkRoom();
      setRoom(next);
      setError(null);
    } catch (err) {
      setError(err instanceof Error ? err.message : "Couldn't load Dark room");
    }
  }, [isPreview, store]);

  useEffect(() => {
    loadDarkRoom().catch(() => undefined);
  }, [loadDarkRoom]);

  useEffect(() => {
    endRef.current?.scrollIntoView?.({ block: "end" });
  }, [room.chat.length, writing]);

  useEffect(() => {
    if (!zenMode) return undefined;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        setZenMode(false);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [zenMode]);

  // The "Copied" mark clears on a timer that leaving the page cancels too.
  useEffect(() => {
    if (copiedId === null) return undefined;
    const timer = setTimeout(() => setCopiedId(null), 1500);
    return () => clearTimeout(timer);
  }, [copiedId]);

  const send = async () => {
    const clean = draft.trim();
    if (!clean || room.busy || writing !== null) return;
    setDraft("");
    setError(null);

    const optimisticUser: DarkMessage = {
      id: Date.now(),
      mine: true,
      role: "user",
      text: clean,
      at: new Date().toISOString(),
    };
    setRoom((prev) => ({ ...prev, busy: true, chat: [...prev.chat, optimisticUser] }));

    const client = store.getState().getClient();
    if (!client || connectionMode === "preview") {
      setThinking(true);
      setWriting("");
      const simulated = `Off-the-record note on "${clean}": kept isolated from long-term memory, tools, and Recall.`;
      replyTimer.current = setTimeout(() => {
        setThinking(false);
        setWriting(null);
        setRoom((prev) => ({
          ...prev,
          busy: false,
          chat: [...prev.chat, { id: Date.now() + 1, mine: false, role: "assistant", text: simulated, at: new Date().toISOString() }],
        }));
      }, 120);
      return;
    }

    setWriting("");
    try {
      await client.streamDarkMessage(clean, {
        onEvent: (evt) => {
          if (evt.thinking) setThinking(true);
          if (evt.delta) {
            setThinking(false);
            setWriting((prev) => (prev ?? "") + evt.delta);
          }
          if (evt.done) {
            setThinking(false);
            setWriting(null);
            setRoom((prev) => ({
              ...prev,
              busy: false,
              chat: [...prev.chat, evt.done!],
            }));
          }
          if (evt.error) {
            setError(evt.error);
          }
        },
      });
    } catch (err) {
      setError(err instanceof Error ? err.message : "The connection dropped; the answer stays on server when finished.");
    } finally {
      setThinking(false);
      setWriting(null);
      setRoom((prev) => ({ ...prev, busy: false }));
      loadDarkRoom().catch(() => undefined);
    }
  };

  const confirmClear = async () => {
    const client = store.getState().getClient();
    if (client && connectionMode !== "preview") {
      await client.clearDarkRoom();
    }
    setRoom((prev) => ({ ...prev, chat: [] }));
    setClearConfirmOpen(false);
    pushToast({ title: "Cleared Dark room history", tone: "info" });
  };

  const containerClass = zenMode
    ? "fixed inset-0 z-40 flex flex-col bg-[var(--eh-bg)] text-[var(--eh-text)]"
    : "flex min-h-0 flex-1 flex-col overflow-hidden bg-[var(--eh-bg)] text-[var(--eh-text)]";

  return (
    <div style={darkVars} data-scheme="dark" data-testid="dark-room-page" data-zen={zenMode ? "true" : "false"} className={containerClass}>
      {/* Header */}
      <div className="flex h-12 shrink-0 items-center justify-between border-b border-[var(--eh-border-subtle)] px-5">
        <div className="flex items-center gap-2">
          <Icon name="lock" className="h-4 w-4 text-[var(--eh-text)]" />
          <span className="text-body font-semibold">Dark</span>
          <span className="text-caption text-[var(--eh-text-muted)]">
            · Off the record{room.model?.trim() ? ` · ${room.model.trim()}` : ""}
          </span>
        </div>
        {/* Zen covers the window header: only the buttons opt out of its drag region, so the window still moves. */}
        <div className="eh-no-drag flex items-center gap-2">
          <Button
            size="sm"
            variant="ghost"
            aria-label={zenMode ? "Exit Zen mode" : "Enter Zen mode"}
            iconLeft={zenMode ? <Icon name="minimize" className="h-3.5 w-3.5" /> : <Icon name="maximize" className="h-3.5 w-3.5" />}
            onClick={() => setZenMode((v) => !v)}
          >
            {zenMode ? "Exit Zen" : "Zen mode"}
          </Button>
          <Button
            size="sm"
            variant="ghost"
            disabled={room.chat.length === 0 || room.busy}
            iconLeft={<Icon name="trash" className="h-3.5 w-3.5" />}
            onClick={() => setClearConfirmOpen(true)}
          >
            Clear history
          </Button>
        </div>
      </div>

      {/* Transcript */}
      <div className="flex-1 overflow-y-auto px-5 py-6">
        <div className="mx-auto flex w-full max-w-column flex-col gap-4">
          {room.chat.length === 0 && writing === null ? (
            <div className="flex flex-col items-center gap-3 py-16 text-center">
              <div className="flex h-12 w-12 items-center justify-center rounded-full border border-[var(--eh-border)] bg-[var(--eh-surface-raised)]">
                <Icon name="lock" className="h-5 w-5 text-[var(--eh-text)]" />
              </div>
              <h2 className="text-section-title font-semibold text-[var(--eh-text)]">Off the record</h2>
              <p className="max-w-[460px] text-list leading-relaxed text-[var(--eh-text-muted)]">
                OpenSecond can’t see this room, and the model here has none of your data or tools. What you write goes to{" "}
                {room.where?.trim() || room.model?.trim() || "the private model"} and stays only until you clear it.
              </p>
            </div>
          ) : (
            room.chat.map((msg) => {
              const mine = isDarkMine(msg);
              return (
                <div key={msg.id} className={cn("group flex flex-col gap-1", mine ? "items-end" : "items-start")}>
                  {mine ? (
                    <div className="max-w-[70%] rounded-[var(--eh-radius-bubble)] border border-[var(--eh-bubble-mine-edge)] bg-[var(--eh-bubble-mine)] px-[16px] py-[10px] text-chat whitespace-pre-wrap break-words text-[var(--eh-text)]">
                      {msg.text}
                    </div>
                  ) : (
                    <div className="flex w-full items-start justify-between gap-2">
                      <div className={cn("min-w-0 flex-1 text-[var(--eh-text)]", CHAT_PROSE)}>
                        <Markdown source={msg.text} />
                      </div>
                      <Button
                        size="sm"
                        variant="ghost"
                        aria-label="Copy response"
                        className="opacity-0 transition-opacity group-hover:opacity-100"
                        iconLeft={
                          copiedId === msg.id ? (
                            <Icon name="check" className="h-3.5 w-3.5 text-[var(--eh-success)]" />
                          ) : (
                            <Icon name="copy" className="h-3.5 w-3.5" />
                          )
                        }
                        onClick={() => {
                          navigator.clipboard?.writeText(msg.text).catch(() => undefined);
                          setCopiedId(msg.id);
                        }}
                      />
                    </div>
                  )}
                </div>
              );
            })
          )}

          {writing !== null && (
            <div className="text-body leading-relaxed text-[var(--eh-text)]">
              {thinking || !writing ? (
                <ActivityLoader size="md" label="Thinking…" data-testid="dark-room-activity-loader" />
              ) : (
                <Markdown source={writing} />
              )}
            </div>
          )}

          {error && (
            <div className="rounded-[var(--eh-radius-md)] bg-[var(--eh-warn-soft)] px-3 py-2 text-caption text-[var(--eh-warn-text)]">
              {error}
            </div>
          )}
          <div ref={endRef} />
        </div>
      </div>

      {/* Composer */}
      <div className="shrink-0 px-5 pb-5 pt-2">
        <div className="mx-auto flex w-full max-w-column items-end gap-2 rounded-[var(--eh-radius-composer)] border border-[var(--eh-border)] bg-[var(--eh-bg)] py-2 pr-2 pl-3">
          <Textarea
            rows={1}
            maxRows={8}
            autoFocus
            value={draft}
            onChange={(e) => setDraft(e.target.value)}
            onSubmitEnter={() => {
              send().catch(() => undefined);
            }}
            placeholder="Message off the record…"
            className="[&_textarea]:border-0 [&_textarea]:bg-transparent [&_textarea]:focus:ring-0"
          />
          <Button
            size="md"
            variant="primary"
            disabled={!draft.trim() || room.busy || writing !== null}
            aria-label="Send off-the-record message"
            iconLeft={<Icon name="arrow-up" className="h-4 w-4" />}
            onClick={() => {
              send().catch(() => undefined);
            }}
          />
        </div>
      </div>

      <Dialog
        open={clearConfirmOpen}
        onOpenChange={setClearConfirmOpen}
        size="sm"
        style={darkVars}
        title="Clear the Dark room?"
        description="Everything said here is deleted from the server. This cannot be undone."
        footer={
          <>
            <Button size="sm" variant="ghost" onClick={() => setClearConfirmOpen(false)}>
              Cancel
            </Button>
            <Button
              size="sm"
              variant="danger"
              onClick={() => {
                confirmClear().catch(() => undefined);
              }}
            >
              Clear history
            </Button>
          </>
        }
      >
        <p className="text-list text-[var(--eh-text-muted)]">The active model selection remains unchanged.</p>
      </Dialog>
    </div>
  );
}
