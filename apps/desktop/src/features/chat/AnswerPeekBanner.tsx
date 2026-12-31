import { createAnswerPeekEvent, type AnswerPeekEvent } from "@opensecond/client-sync/chatMotions";
import { useEffect, useRef, useState } from "react";
import { Icon } from "@/design-system/index.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";

const AUTO_DISMISS_MS = 5_000;

/** Floating top peek banner (#14) when a non-active room receives a non-mine reply. */
export function AnswerPeekBanner() {
  const store = useWorkspaceStoreApi();
  const rooms = useWorkspace((s) => s.state?.rooms);
  const route = useWorkspace((s) => s.route);
  const activeRoomId = route.kind === "room" ? route.roomId : null;
  const [peek, setPeek] = useState<AnswerPeekEvent | null>(null);
  const prevRef = useRef<Map<number, { id: number | null; text: string | null }> | null>(null);

  useEffect(() => {
    if (!rooms?.length) return;
    const prev = prevRef.current;
    const next = new Map<number, { id: number | null; text: string | null }>();
    let incoming: AnswerPeekEvent | null = null;
    for (const r of rooms) {
      const id = typeof r.lastId === "number" ? r.lastId : null;
      const text = r.last ?? null;
      next.set(r.id, { id, text });
      if (!prev || r.lastMine !== false || !text) continue;
      const old = prev.get(r.id);
      const changed = !old || (id !== null ? old.id !== id : old.text !== text);
      if (!changed) continue;
      const ev = createAnswerPeekEvent({ activeRoomId, incomingRoomId: r.id, roomTitle: r.name, preview: text, messageId: id });
      if (ev) incoming = ev;
    }
    prevRef.current = next;
    if (incoming) setPeek(incoming);
  }, [activeRoomId, rooms]);

  useEffect(() => {
    if (peek && activeRoomId === peek.roomId) setPeek(null);
  }, [activeRoomId, peek]);

  useEffect(() => {
    if (!peek) return undefined;
    const t = setTimeout(() => setPeek(null), AUTO_DISMISS_MS);
    return () => clearTimeout(t);
  }, [peek]);

  if (!peek) return null;
  return (
    <div
      data-testid="answer-peek-banner"
      role="status"
      aria-live="polite"
      className="eh-no-drag fixed top-3 left-1/2 z-40 flex max-w-[440px] -translate-x-1/2 items-center gap-2 rounded-full border border-[var(--eh-border)] bg-[var(--eh-surface-popover)] px-3 py-1.5 shadow-[var(--eh-shadow-md)]"
    >
      <button
        type="button"
        onClick={() => {
          store.getState().selectRoom(peek.roomId);
          setPeek(null);
        }}
        className="flex min-w-0 flex-1 items-center gap-2 text-left"
      >
        <span className="h-2 w-2 shrink-0 rounded-full bg-[var(--eh-sun)]" aria-hidden="true" />
        <span className="shrink-0 text-caption font-semibold text-[var(--eh-text)]">{peek.roomTitle}</span>
        <span className="min-w-0 truncate text-caption text-[var(--eh-text-muted)]">{peek.preview}</span>
      </button>
      <button
        type="button"
        aria-label="Dismiss reply preview"
        onClick={() => setPeek(null)}
        className="inline-flex h-6 w-6 shrink-0 items-center justify-center rounded-full text-[var(--eh-text-faint)] hover:bg-[var(--eh-hover)] hover:text-[var(--eh-text)]"
      >
        <Icon name="x" className="h-3.5 w-3.5" aria-hidden="true" />
      </button>
    </div>
  );
}
