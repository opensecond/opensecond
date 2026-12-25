import { useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import type { ChatMsg, TaskStatus } from "@/api/types.ts";
import { cn } from "@/design-system/index.ts";
import { IssueStatusGlyph } from "./IssueIcons.tsx";
import { RING_STATE_WORDS, type RingIssueState } from "./ringsModel.ts";

export interface TrackDuplicateView {
  id: number;
  key: string;
  title: string;
  status: TaskStatus;
  agentName?: string | null;
  isRunning?: boolean | null;
}

function glyphStateOf(status: TaskStatus, isRunning?: boolean | null): RingIssueState | "done" {
  if (status === "waiting") return "needs";
  if (status === "working") return isRunning === true ? "moving" : "paused";
  if (status === "done" || status === "canceled") return "done";
  return "waiting";
}

export interface TrackIssueDialogProps {
  message: ChatMsg;
  duplicate: TrackDuplicateView;
  anchorRect?: { top: number; left: number; right: number; bottom: number } | null;
  busy?: boolean;
  onSameThing: () => void;
  onIsNew: () => void;
  onClose: () => void;
}

/**
 * Duplicate-check dialog shown when tracking a chat message matches an existing open issue
 * (matches approved desktop prototype TDGZESJv1Y).
 */
export function TrackIssueDialog({ message, duplicate, anchorRect, busy = false, onSameThing, onIsNew, onClose }: TrackIssueDialogProps) {
  const ref = useRef<HTMLDivElement | null>(null);
  const primaryRef = useRef<HTMLButtonElement | null>(null);
  const [height, setHeight] = useState(170);

  useEffect(() => {
    primaryRef.current?.focus({ preventScroll: true });
    if (ref.current) setHeight(ref.current.offsetHeight || 170);
  }, [duplicate.id]);

  useEffect(() => {
    const onDown = (e: MouseEvent) => {
      if (ref.current?.contains(e.target as Node)) return;
      onClose();
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        onClose();
      }
    };
    document.addEventListener("mousedown", onDown, true);
    document.addEventListener("keydown", onKey, true);
    return () => {
      document.removeEventListener("mousedown", onDown, true);
      document.removeEventListener("keydown", onKey, true);
    };
  }, [onClose]);

  const width = 336;
  const vw = typeof window === "undefined" ? 1440 : window.innerWidth;
  const vh = typeof window === "undefined" ? 900 : window.innerHeight;
  const rawLeft = anchorRect ? (message.mine ? anchorRect.right - width : anchorRect.left) : Math.round((vw - width) / 2);
  const rawTop = anchorRect ? anchorRect.bottom + 8 : Math.round((vh - height) / 2);
  const left = Math.max(8, Math.min(rawLeft, vw - width - 8));
  const top = anchorRect && rawTop + height + 8 > vh ? Math.max(8, anchorRect.top - height - 8) : Math.max(8, rawTop);
  const gState = glyphStateOf(duplicate.status, duplicate.isRunning);

  const node = (
    <div
      ref={ref}
      role="dialog"
      aria-labelledby="track-issue-dup-title"
      data-testid="track-issue-duplicate-dialog"
      style={{ left, top, width }}
      className="eh-no-drag eh-ring-pop-enter fixed z-[75] rounded-[18px] border border-[var(--eh-border-heavy)] bg-[var(--eh-surface-popover)] p-3.5 text-[var(--eh-text)] shadow-[var(--eh-shadow-lg)]"
    >
      <h2 id="track-issue-dup-title" className="text-row font-semibold text-[var(--eh-text)]">
        Same as this one?
      </h2>
      <div className="mt-2.5 flex items-center gap-2.5 rounded-[12px] bg-[var(--eh-pressed)] px-3 py-2.5 text-meta text-[var(--eh-text-muted)]">
        <IssueStatusGlyph state={gState} />
        <span className="min-w-0 flex-1">
          <b className="block truncate text-tab font-semibold text-[var(--eh-text)]">{duplicate.title}</b>
          <span className="block truncate">
            {[duplicate.key, duplicate.agentName, RING_STATE_WORDS[gState]].filter(Boolean).join(" · ")}
          </span>
        </span>
      </div>
      <div role="group" aria-label="Duplicate resolution" className="mt-3 flex flex-wrap gap-2">
        <button
          ref={primaryRef}
          type="button"
          data-testid="track-dup-same"
          disabled={busy}
          onClick={onSameThing}
          className={cn(
            "inline-flex h-9 items-center rounded-full bg-[var(--eh-sun)] px-4 text-tab font-semibold text-[var(--eh-sun-ink)] hover:bg-[var(--eh-sun-hover)] focus-visible:outline-2 focus-visible:outline-[var(--eh-focus-ring)]",
            busy && "opacity-60",
          )}
        >
          Same thing
        </button>
        <button
          type="button"
          data-testid="track-dup-new"
          disabled={busy}
          onClick={onIsNew}
          className={cn(
            "inline-flex h-9 items-center rounded-full border border-[var(--eh-border)] px-4 text-tab font-semibold text-[var(--eh-text)] hover:border-[var(--eh-border-heavy)] hover:bg-[var(--eh-nav-hover)] focus-visible:outline-2 focus-visible:outline-[var(--eh-focus-ring)]",
            busy && "opacity-60",
          )}
        >
          It is new
        </button>
      </div>
    </div>
  );

  return typeof document === "undefined" ? node : createPortal(node, document.body);
}
