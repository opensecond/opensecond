import { useEffect, useMemo, useRef, useState } from "react";
import type { KeyboardEvent as ReactKeyboardEvent, PointerEvent as ReactPointerEvent, ReactNode } from "react";
import { createPortal } from "react-dom";
import type { TaskArtifact } from "@/api/types.ts";
import { Button, Icon, SegmentedControl, cn, useToast } from "@/design-system/index.ts";
import { useWorkspace } from "@/state/WorkspaceContext.tsx";
import { inferFileMimeType } from "@/features/fileViewer/fileViewerUtils.ts";
import { formatRelativeTime, usePhase3Client } from "@/features/phase3Data.ts";
import {
  type FramePair,
  type ResultFrame,
  type ResultRound,
  compareRounds,
  groupResultRounds,
  pairRounds,
  roundCount,
  roundState,
} from "./resultRounds.ts";
import { mediaKind } from "./threadHelpers.ts";

/** A server file as a local object URL, fetched with the session's credentials (an https or data address loads as itself). */
export function useArtifactBlob(src: string | null, name: string): string | null {
  const client = usePhase3Client();
  const [url, setUrl] = useState<string | null>(null);
  useEffect(() => {
    setUrl(null);
    if (!src) return undefined;
    if (!client || typeof client.fetchBytes !== "function" || /^(https?|data|blob):/.test(src)) {
      setUrl(src);
      return undefined;
    }
    const ctrl = new AbortController();
    let made: string | null = null;
    client
      .fetchBytes(src, ctrl.signal)
      .then((buf) => {
        if (ctrl.signal.aborted) return;
        made = URL.createObjectURL(new Blob([buf], { type: inferFileMimeType(name || src) }));
        setUrl(made);
      })
      .catch(() => undefined);
    return () => {
      ctrl.abort();
      if (made) URL.revokeObjectURL(made);
    };
  }, [client, name, src]);
  return url;
}

/** One picture or video, as large as its frame allows: a video plays inline with its own controls. */
function MediaView({ item, className }: { item: TaskArtifact; className: string }) {
  const video = mediaKind(item) === "video";
  const src = useArtifactBlob(item.url, item.name);
  // A video's poster is a server file too, so it loads with the session like the video itself.
  const poster = useArtifactBlob(video ? (item.thumb ?? null) : null, `${item.name}.png`);
  if (video) {
    return (
      <video
        key={item.id}
        data-testid="media-video"
        controls
        playsInline
        preload="metadata"
        src={src ?? undefined}
        poster={poster ?? undefined}
        aria-label={item.caption || item.name}
        className={className}
      />
    );
  }
  return src ? (
    <img data-testid="media-image" src={src} alt={item.caption || item.name} className={className} />
  ) : (
    <Icon name="image-plus" className="h-6 w-6 text-[var(--eh-text-faint)]" aria-hidden="true" />
  );
}

/** Every picture and video fullscreen: ← and → step through them, Esc closes. */
function Lightbox({
  items,
  round,
  index,
  onIndex,
  onOpen,
  onClose,
}: {
  items: readonly (TaskArtifact & { caption?: string })[];
  round: number;
  index: number;
  onIndex: (i: number) => void;
  onOpen: (item: TaskArtifact) => void;
  onClose: () => void;
}) {
  const item = items[index]!;
  const step = (by: number) => onIndex((index + by + items.length) % items.length);
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
      else if (e.key === "ArrowRight") step(1);
      else if (e.key === "ArrowLeft") step(-1);
      else return;
      e.preventDefault();
      e.stopPropagation();
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  });
  const preview = useWorkspace((s) => s.connectionMode) === "preview";
  const { pushToast } = useToast();
  const later = (title: string) => pushToast({ tone: "info", title, description: "This comes with the server work." });
  const pill =
    "inline-flex h-8 items-center gap-2 rounded-[8px] border border-white/20 px-3 text-caption font-medium text-white transition-colors hover:border-white/40";
  return createPortal(
    <div
      role="dialog"
      aria-modal="true"
      aria-label={`${item.caption || item.name}, ${index + 1} of ${items.length}`}
      data-testid="media-lightbox"
      className="eh-no-drag fixed inset-0 z-50 flex flex-col bg-black text-white"
    >
      <div className="flex shrink-0 items-center gap-2 px-6 py-3.5">
        <span className="min-w-0 truncate text-caption font-semibold">{item.caption || item.name}</span>
        <span data-testid="media-counter" className="ml-2 shrink-0 text-caption text-white/60 tabular-nums">
          Round {round} · {index + 1} of {items.length}
        </span>
        <span className="flex-1" />
        {preview && (
          <button type="button" data-testid="media-comment" className={pill} onClick={() => later("Comment on this screen")}>
            Comment on this screen
          </button>
        )}
        <button type="button" className={pill} onClick={() => onOpen(item)}>
          Download
        </button>
        {preview && (
          <button
            type="button"
            data-testid="media-keep-round"
            className="inline-flex h-8 items-center rounded-[8px] bg-white px-3 text-caption font-semibold text-black hover:bg-white/90"
            onClick={() => later(`Keep Round ${round}`)}
          >
            Keep Round {round}
          </button>
        )}
        <button type="button" aria-label="Close" className={pill} onClick={onClose}>
          Close
          <kbd className="rounded-[4px] border border-white/25 px-1 font-sans text-micro text-white/70">esc</kbd>
        </button>
      </div>
      <div className="relative flex min-h-0 flex-1 items-center justify-center px-20">
        <MediaView key={item.id} item={item} className="max-h-full max-w-full rounded-[8px] object-contain" />
        {items.length > 1 && (
          <>
            <button
              type="button"
              aria-label="Previous"
              onClick={() => step(-1)}
              className="absolute left-6 grid h-10 w-10 place-items-center rounded-full border border-white/25 hover:border-white/50"
            >
              <Icon name="chevron-left" className="h-4 w-4" aria-hidden="true" />
            </button>
            <button
              type="button"
              aria-label="Next"
              onClick={() => step(1)}
              className="absolute right-6 grid h-10 w-10 place-items-center rounded-full border border-white/25 hover:border-white/50"
            >
              <Icon name="chevron-right" className="h-4 w-4" aria-hidden="true" />
            </button>
          </>
        )}
      </div>
      {items.length > 1 && (
        <div role="group" aria-label="Frames" className="relative z-10 -mt-2 flex shrink-0 justify-center gap-2.5 px-6 pb-5">
          {items.map((it, i) => (
            <LightboxThumb key={it.id} item={it} active={i === index} onSelect={() => onIndex(i)} />
          ))}
        </div>
      )}
    </div>,
    document.body,
  );
}

function LightboxThumb({ item, active, onSelect }: { item: TaskArtifact & { caption?: string }; active: boolean; onSelect: () => void }) {
  const src = useArtifactBlob(item.thumb ?? item.url, item.name);
  return (
    <button
      type="button"
      aria-pressed={active}
      aria-label={`Show ${item.caption ?? item.name}`}
      onClick={onSelect}
      className="flex w-[110px] flex-col items-center gap-1.5"
    >
      <span
        className={cn(
          "h-[68px] w-[110px] overflow-hidden rounded-[6px] border-2",
          active ? "border-white" : "border-white/15 hover:border-white/35",
        )}
      >
        {src ? <img src={src} alt="" className="h-full w-full object-cover" /> : null}
      </span>
      <span className={cn("truncate text-micro leading-tight", active ? "text-white" : "text-white/60")}>{item.caption ?? item.name}</span>
    </button>
  );
}

/** One frame of the shown round in the grid: the picture with its number and title under it; a click opens it full size. */
function GridTile({ frame, first, isNew, onOpen }: { frame: ResultFrame; first: boolean; isNew: string | null; onOpen: () => void }) {
  const item = frame.art;
  const video = mediaKind(item) === "video";
  const src = useArtifactBlob(video ? (item.thumb ?? null) : (item.thumb ?? item.url), item.name);
  return (
    <button
      type="button"
      data-testid={`media-thumb-${item.id}`}
      aria-label={`Open ${frame.no} ${frame.title} full size`}
      onClick={onOpen}
      className="group/tile flex min-w-0 flex-col gap-2 text-left"
    >
      <span className="relative flex aspect-[16/10] w-full items-center justify-center overflow-hidden rounded-[6px] border border-[var(--eh-border)] bg-[var(--eh-inset-bg)] group-hover/tile:border-[var(--eh-border-heavy)]">
        {src ? <img src={src} alt="" className="h-full w-full object-cover" /> : null}
        {video && (
          <span
            data-testid="media-play-badge"
            className="absolute inset-0 m-auto inline-flex h-8 w-8 items-center justify-center rounded-full bg-black/70 text-white"
          >
            <Icon name="play" className="h-3.5 w-3.5" aria-hidden="true" />
          </span>
        )}
        {isNew && (
          <span
            data-testid="media-new-badge"
            className="absolute top-2 left-2 rounded-full bg-[var(--eh-cta)] px-2 py-0.5 text-micro font-semibold text-[var(--eh-cta-fg)]"
          >
            {isNew}
          </span>
        )}
        <span
          aria-hidden="true"
          className={cn(
            "absolute top-2 right-2 grid h-[26px] w-[26px] place-items-center rounded-[6px] border border-[var(--eh-border)] bg-[var(--eh-bg)] text-[var(--eh-text)] transition-opacity",
            first ? "opacity-100" : "opacity-0 group-hover/tile:opacity-100",
          )}
        >
          <Icon name="maximize" className="h-3 w-3" />
        </span>
      </span>
      <span className="truncate text-caption text-[var(--eh-text-muted)]">
        {frame.no} {frame.title}
      </span>
    </button>
  );
}

/** The round switcher: a quiet pill, and a list of every round with its first frame, size, date and state. */
function RoundPicker({ rounds, shown, onPick }: { rounds: readonly ResultRound[]; shown: ResultRound; onPick: (n: number) => void }) {
  const [open, setOpen] = useState(false);
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!open) return undefined;
    const close = (e: MouseEvent | KeyboardEvent) => {
      if (e instanceof KeyboardEvent ? e.key === "Escape" : !ref.current?.contains(e.target as Node)) setOpen(false);
    };
    window.addEventListener("mousedown", close);
    window.addEventListener("keydown", close);
    return () => {
      window.removeEventListener("mousedown", close);
      window.removeEventListener("keydown", close);
    };
  }, [open]);
  return (
    <div ref={ref} className="relative">
      <button
        type="button"
        data-testid="media-round-switcher"
        aria-label={`Round ${shown.n}, ${roundState(shown)}. Switch round`}
        aria-expanded={open}
        aria-haspopup="menu"
        onClick={() => setOpen(!open)}
        className="inline-flex h-[30px] items-center gap-1.5 rounded-[8px] border border-[var(--eh-border)] px-2.5 text-caption font-medium whitespace-nowrap text-[var(--eh-text)] hover:border-[var(--eh-border-heavy)]"
      >
        Round {shown.n}
        <span className="font-normal text-[var(--eh-text-faint)]">{roundState(shown)}</span>
        <svg viewBox="0 0 10 10" className="h-2 w-2 text-[var(--eh-text-muted)]" fill="currentColor" aria-hidden="true">
          <path d="M1 3h8L5 8z" />
        </svg>
      </button>
      {open && (
        <div
          role="menu"
          aria-label="Result rounds"
          className="absolute top-[calc(100%+6px)] left-0 z-20 w-[380px] rounded-[12px] border border-[var(--eh-border)] bg-[var(--eh-surface-popover)] p-1.5 shadow-[var(--eh-shadow-md)]"
        >
          <div className="px-2.5 pt-1.5 pb-2 text-micro font-semibold tracking-[0.06em] text-[var(--eh-text-faint)] uppercase">
            Result rounds
          </div>
          {[...rounds].reverse().map((r) => (
            <button
              key={r.n}
              type="button"
              role="menuitemradio"
              aria-checked={r.n === shown.n}
              onClick={() => {
                onPick(r.n);
                setOpen(false);
              }}
              className={cn(
                "flex min-h-[49px] w-full items-center gap-3 rounded-[8px] px-2.5 py-1.5 text-left hover:bg-[var(--eh-hover)]",
                r.n === shown.n && "bg-[var(--eh-hover)]",
              )}
            >
              <Icon name="check" className={cn("h-3.5 w-3.5 shrink-0", r.n !== shown.n && "opacity-0")} aria-hidden="true" />
              <RoundThumb round={r} />
              <span className="min-w-0 flex-1">
                <span className="block truncate text-caption font-medium text-[var(--eh-text)]">{roundName(r)}</span>
                <span className="block truncate text-micro text-[var(--eh-text-faint)]">
                  {r.frames.length} {r.frames.length === 1 ? "screen" : "screens"} · {roundDay(r.at)}
                </span>
              </span>
              <span className="shrink-0 text-micro text-[var(--eh-text-faint)]">{roundState(r)}</span>
            </button>
          ))}
        </div>
      )}
    </div>
  );
}

function RoundThumb({ round }: { round: ResultRound }) {
  const art = round.frames[0]?.art;
  const src = useArtifactBlob(art ? (art.thumb ?? art.url) : null, art?.name ?? "");
  return (
    <span className="h-[34px] w-14 shrink-0 overflow-hidden rounded-[4px] border border-[var(--eh-border)] bg-[var(--eh-inset-bg)]">
      {src ? <img src={src} alt="" className="h-full w-full object-cover" /> : null}
    </span>
  );
}

/** "Round 2", with its name when it has one: "Round 2 · Grouped pill". */
function roundName(round: ResultRound): string {
  return round.label ? `Round ${round.n} · ${round.label}` : `Round ${round.n}`;
}

/** A frame's title without its theme: "Grouped working · Dark" → "Grouped working". */
function shortTitle(frame: ResultFrame): string {
  return frame.title.replace(/ · .*$/, "");
}

/**
 * Where two pictures differ most, as a CSS transform origin ("46% 57%"): both are drawn small, cell by cell, and the
 * centre of the cells that changed is the point to zoom on. Centre when they can't be read or nothing changed.
 */
function useChangeFocus(before: string | null, after: string | null, on: boolean): string {
  const [origin, setOrigin] = useState("50% 50%");
  useEffect(() => {
    if (!on || !before || !after) return undefined;
    let live = true;
    const load = (src: string) =>
      new Promise<HTMLImageElement>((resolve, reject) => {
        const img = new Image();
        img.onload = () => resolve(img);
        img.onerror = reject;
        img.src = src;
      });
    Promise.all([load(before), load(after)])
      .then(([a, b]) => {
        const w = 48;
        const h = 30;
        const read = (img: HTMLImageElement) => {
          const canvas = document.createElement("canvas");
          canvas.width = w;
          canvas.height = h;
          const ctx = canvas.getContext("2d");
          if (!ctx) return null;
          ctx.drawImage(img, 0, 0, w, h);
          return ctx.getImageData(0, 0, w, h).data;
        };
        const pa = read(a);
        const pb = read(b);
        if (!live || !pa || !pb) return;
        let sx = 0;
        let sy = 0;
        let weight = 0;
        for (let y = 0; y < h; y++) {
          for (let x = 0; x < w; x++) {
            const i = (y * w + x) * 4;
            const d = Math.abs(pa[i]! - pb[i]!) + Math.abs(pa[i + 1]! - pb[i + 1]!) + Math.abs(pa[i + 2]! - pb[i + 2]!);
            if (d > 48) {
              sx += x * d;
              sy += y * d;
              weight += d;
            }
          }
        }
        if (weight > 0) setOrigin(`${Math.round(((sx / weight + 0.5) / w) * 100)}% ${Math.round(((sy / weight + 0.5) / h) * 100)}%`);
      })
      .catch(() => undefined);
    return () => {
      live = false;
    };
  }, [after, before, on]);
  return origin;
}

const WIPE_TAG =
  "pointer-events-none absolute top-2.5 whitespace-nowrap rounded-full bg-black/75 px-2.5 py-0.5 text-micro font-semibold text-white backdrop-blur-sm";

/** Before and after on one frame: the earlier round's picture over the later one, cut at a divider you drag (or move with ← →). */
function WipeCompare({ pair, before, after, zoom }: { pair: FramePair; before: ResultRound; after: ResultRound; zoom: boolean }) {
  const [wipe, setWipe] = useState(50);
  const frameRef = useRef<HTMLDivElement | null>(null);
  const dragging = useRef(false);
  const beforeSrc = useArtifactBlob(pair.before.art.url, pair.before.art.name);
  const afterSrc = useArtifactBlob(pair.after.art.url, pair.after.art.name);
  const origin = useChangeFocus(beforeSrc, afterSrc, zoom);
  const moveTo = (clientX: number) => {
    const box = frameRef.current?.getBoundingClientRect();
    if (!box || box.width <= 0) return;
    setWipe(Math.max(0, Math.min(100, ((clientX - box.left) / box.width) * 100)));
  };
  const onPointerDown = (e: ReactPointerEvent<HTMLDivElement>) => {
    dragging.current = true;
    e.currentTarget.setPointerCapture?.(e.pointerId);
    moveTo(e.clientX);
  };
  const onKeyDown = (e: ReactKeyboardEvent<HTMLSpanElement>) => {
    const by = e.shiftKey ? 10 : 4;
    if (e.key === "ArrowLeft") setWipe((w) => Math.max(0, w - by));
    else if (e.key === "ArrowRight") setWipe((w) => Math.min(100, w + by));
    else if (e.key === "Home") setWipe(0);
    else if (e.key === "End") setWipe(100);
    else return;
    e.preventDefault();
  };
  const img = cn(
    "absolute inset-0 h-full w-full object-contain motion-safe:transition-transform motion-safe:duration-500",
    zoom && "scale-[2.1]",
  );
  return (
    <div className="border-t border-[var(--eh-border-subtle)] bg-[var(--eh-inset-bg)]">
      <div
        ref={frameRef}
        data-testid="media-wipe"
        data-zoom={zoom}
        onPointerDown={onPointerDown}
        onPointerMove={(e) => dragging.current && moveTo(e.clientX)}
        onPointerUp={() => {
          dragging.current = false;
        }}
        onPointerCancel={() => {
          dragging.current = false;
        }}
        className="relative mx-auto aspect-[16/10] max-h-[440px] w-full cursor-ew-resize touch-none select-none overflow-hidden"
      >
        {afterSrc ? (
          <img src={afterSrc} alt={`Round ${after.n} · ${pair.after.title}`} className={img} style={{ transformOrigin: origin }} />
        ) : null}
        <div className="absolute inset-0" style={{ clipPath: `inset(0 ${100 - wipe}% 0 0)` }}>
          {beforeSrc ? (
            <img src={beforeSrc} alt={`Round ${before.n} · ${pair.before.title}`} className={img} style={{ transformOrigin: origin }} />
          ) : null}
        </div>
        <span
          aria-hidden="true"
          className="pointer-events-none absolute inset-y-0 w-0.5 -translate-x-1/2 bg-[var(--eh-text)] shadow-[0_0_0_1px_rgba(0,0,0,0.35)]"
          style={{ left: `${wipe}%` }}
        />
        <span
          role="slider"
          tabIndex={0}
          aria-label="Before and after divider"
          aria-valuemin={0}
          aria-valuemax={100}
          aria-valuenow={Math.round(wipe)}
          aria-valuetext={`${Math.round(wipe)}% Round ${before.n}`}
          data-testid="media-wipe-handle"
          onKeyDown={onKeyDown}
          className="absolute top-1/2 inline-flex h-[34px] w-[34px] -translate-x-1/2 -translate-y-1/2 items-center justify-center rounded-full bg-[var(--eh-text)] text-[var(--eh-bg)] shadow-[var(--eh-shadow-md)] focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--eh-focus-ring)]"
          style={{ left: `${wipe}%` }}
        >
          <Icon name="arrow-left-right" className="h-4 w-4" aria-hidden="true" />
        </span>
        <span data-testid="media-wipe-before" className={cn(WIPE_TAG, "left-2.5")}>
          Before · {roundName(before)}
        </span>
        <span data-testid="media-wipe-after" className={cn(WIPE_TAG, "right-2.5")}>
          After · {roundName(after)}
        </span>
      </div>
    </div>
  );
}

function SideFigure({ frame, round, zoom, origin }: { frame: ResultFrame; round: ResultRound; zoom: boolean; origin: string }) {
  const src = useArtifactBlob(frame.art.url, frame.art.name);
  return (
    <figure className="m-0 flex min-w-0 flex-col gap-1.5">
      <div className="relative aspect-[16/10] overflow-hidden rounded-[var(--eh-radius-md)] border border-[var(--eh-border)] bg-[var(--eh-inset-bg)]">
        {src ? (
          <img
            src={src}
            alt={`Round ${round.n} · ${frame.title}`}
            className={cn("h-full w-full object-contain motion-safe:transition-transform motion-safe:duration-500", zoom && "scale-[2.1]")}
            style={{ transformOrigin: origin }}
          />
        ) : null}
      </div>
      <figcaption className="flex min-w-0 items-center gap-1.5 whitespace-nowrap text-caption text-[var(--eh-text-muted)]">
        <RoundTag latest={round.latest}>Round {round.n}</RoundTag>
        <span className="truncate">
          {frame.no} {frame.title}
        </span>
      </figcaption>
    </figure>
  );
}

function SideBySide({ pair, before, after, zoom }: { pair: FramePair; before: ResultRound; after: ResultRound; zoom: boolean }) {
  const beforeSrc = useArtifactBlob(pair.before.art.url, pair.before.art.name);
  const afterSrc = useArtifactBlob(pair.after.art.url, pair.after.art.name);
  const origin = useChangeFocus(beforeSrc, afterSrc, zoom);
  return (
    <div
      data-testid="media-side-by-side"
      className="grid grid-cols-2 gap-2.5 border-t border-[var(--eh-border-subtle)] bg-[var(--eh-inset-bg)] p-2.5"
    >
      <SideFigure frame={pair.before} round={before} zoom={zoom} origin={origin} />
      <SideFigure frame={pair.after} round={after} zoom={zoom} origin={origin} />
    </div>
  );
}

/** A round's state as a small tag: the latest filled, a superseded one outlined. */
export function RoundTag({ latest, children }: { latest: boolean; children?: ReactNode }) {
  return (
    <span
      data-testid={latest ? "round-tag-latest" : "round-tag-superseded"}
      className={cn(
        "inline-flex h-[18px] shrink-0 items-center gap-1 whitespace-nowrap rounded-full px-[7px] text-micro font-semibold tracking-[0.01em]",
        latest ? "bg-[var(--eh-text)] text-[var(--eh-bg)]" : "border border-[var(--eh-border-heavy)] text-[var(--eh-text-faint)]",
      )}
    >
      {latest && <span aria-hidden="true" className="h-[5px] w-[5px] rounded-full bg-[var(--eh-bg)]" />}
      {children ?? (latest ? "Latest" : "Superseded")}
    </span>
  );
}

/** A compare pair's thumbnail: the two rounds' frames side by side, halves of one tile. */
function PairThumb({ pair, active, onSelect }: { pair: FramePair; active: boolean; onSelect: () => void }) {
  const a = useArtifactBlob(pair.before.art.thumb ?? pair.before.art.url, pair.before.art.name);
  const b = useArtifactBlob(pair.after.art.thumb ?? pair.after.art.url, pair.after.art.name);
  return (
    <button
      type="button"
      data-testid={`media-pair-${pair.slot}`}
      aria-label={`Compare ${pair.after.no} ${pair.after.title}`}
      aria-pressed={active}
      onClick={onSelect}
      className="group/thumb flex w-[112px] shrink-0 flex-col gap-1 text-left"
    >
      <span
        className={cn(
          "grid h-[70px] w-[112px] grid-cols-2 gap-px overflow-hidden rounded-[var(--eh-radius-md)] border bg-[var(--eh-border)]",
          active
            ? "border-[var(--eh-text)] ring-[1.5px] ring-[var(--eh-text)]"
            : "border-[var(--eh-border)] group-hover/thumb:border-[var(--eh-border-heavy)]",
        )}
      >
        <span className="h-full overflow-hidden bg-[var(--eh-inset-bg)]">
          {a ? <img src={a} alt="" className="h-full w-full object-cover" /> : null}
        </span>
        <span className="h-full overflow-hidden bg-[var(--eh-inset-bg)]">
          {b ? <img src={b} alt="" className="h-full w-full object-cover" /> : null}
        </span>
      </span>
      <span className={cn("truncate text-micro leading-tight", active ? "text-[var(--eh-text)]" : "text-[var(--eh-text-muted)]")}>
        <b className="mr-1 font-semibold tabular-nums text-[var(--eh-text-faint)]">{pair.after.no}</b>
        {shortTitle(pair.after)}
      </span>
    </button>
  );
}

/** A frame only the later round has: shown in the pair strip, not comparable, tagged new. */
function NewThumb({ frame, round }: { frame: ResultFrame; round: ResultRound }) {
  const src = useArtifactBlob(frame.art.thumb ?? frame.art.url, frame.art.name);
  return (
    <div
      data-testid={`media-new-${frame.art.id}`}
      aria-label={`${frame.no} is new in Round ${round.n}`}
      className="flex w-[112px] shrink-0 flex-col gap-1 opacity-50"
    >
      <span className="relative h-[70px] w-[112px] overflow-hidden rounded-[var(--eh-radius-md)] border border-[var(--eh-border)] bg-[var(--eh-inset-bg)]">
        {src ? <img src={src} alt="" className="h-full w-full object-cover" /> : null}
        <span className="absolute bottom-1 right-1 rounded-full border border-[var(--eh-border)] bg-[var(--eh-bg)] px-1.5 text-micro font-semibold text-[var(--eh-text-muted)]">
          New
        </span>
      </span>
      <span className="truncate text-micro leading-tight text-[var(--eh-text-muted)]">
        <b className="mr-1 font-semibold tabular-nums text-[var(--eh-text-faint)]">{frame.no}</b>
        New in Round {round.n}
      </span>
    </div>
  );
}

type CompareMode = "wipe" | "side";

/**
 * The task's pictures and videos as result rounds (a lab notebook of tries): the latest round on a bounded stage with its
 * filmstrip, a quiet round switcher and Compare once there are two or more, and a fullscreen lightbox to step through a
 * round.
 */
export function MediaGallery({
  items,
  rounds: given,
  logCount = 0,
  onOpen,
  round: chosen,
  onRoundChange,
}: {
  items: readonly TaskArtifact[];
  /** The rounds, when the page grouped them already; else they are grouped from `items`. */
  rounds?: readonly ResultRound[];
  /** Run logs kept in Activity & logs, named beside the count so nothing looks missing. */
  logCount?: number;
  onOpen: (item: TaskArtifact) => void;
  /** The round shown (its number); none: the latest. Leave out to let the gallery keep its own. */
  round?: number | null;
  onRoundChange?: (round: number | null) => void;
}) {
  const rounds = useMemo(() => given ?? groupResultRounds(items), [given, items]);
  const [ownRound, setOwnRound] = useState<number | null>(null);
  const [index, setIndex] = useState(0);
  const [expanded, setExpanded] = useState(false);
  const [compare, setCompare] = useState(false);
  const [mode, setMode] = useState<CompareMode>("wipe");
  const [pairAt, setPairAt] = useState(0);
  const [zoom, setZoom] = useState(false);
  const selected = chosen !== undefined ? chosen : ownRound;
  // A round picked from outside (a round in the conversation) shows that round from its first frame.
  useEffect(() => {
    setIndex(0);
    setCompare(false);
  }, [chosen]);
  if (rounds.length === 0) return null;
  const latest = rounds[rounds.length - 1]!;
  const shown = rounds.find((r) => r.n === selected) ?? latest;
  const pick = (n: number | null) => {
    const next = n === latest.n ? null : n;
    if (chosen === undefined) setOwnRound(next);
    onRoundChange?.(next);
    setIndex(0);
    setCompare(false);
  };
  const frames = shown.frames;
  const at = Math.min(index, frames.length - 1);
  const many = rounds.length > 1;
  const prevRound = rounds[rounds.indexOf(shown) - 1] ?? null;
  const versus = compare ? compareRounds(rounds, shown.n) : null;
  const paired = versus ? pairRounds(versus.before, versus.after) : null;
  const pair = paired && paired.pairs.length > 0 ? paired.pairs[Math.min(pairAt, paired.pairs.length - 1)]! : null;
  const count = versus
    ? `Round ${versus.before.n} vs Round ${versus.after.n} · ${paired!.pairs.length} ${paired!.pairs.length === 1 ? "pair" : "pairs"}`
    : [roundCount(shown), logCount ? `${logCount} ${logCount === 1 ? "log" : "logs"} in Activity` : ""].filter(Boolean).join(" · ");
  const startCompare = () => {
    if (compare) {
      setCompare(false);
      return;
    }
    setPairAt(at);
    setCompare(true);
  };
  return (
    <section data-testid="task-media-gallery" data-round={shown.n} className="flex flex-col gap-2.5">
      <div className="relative flex min-h-[30px] items-center gap-2.5 text-list">
        <span className="text-[var(--eh-text-muted)]">Media</span>
        {many && <RoundPicker rounds={rounds} shown={shown} onPick={pick} />}
        <span data-testid="media-count" className="sr-only">
          {count}
        </span>
        {many && (
          <button
            type="button"
            aria-pressed={compare}
            data-testid="media-compare-toggle"
            onClick={startCompare}
            className="ml-auto text-caption whitespace-nowrap text-[var(--eh-text-muted)] hover:text-[var(--eh-text)] aria-pressed:text-[var(--eh-text)]"
          >
            {compare
              ? "Done comparing"
              : `Compare with Round ${compareRounds(rounds, shown.n)!.before.n === shown.n ? compareRounds(rounds, shown.n)!.after.n : compareRounds(rounds, shown.n)!.before.n}`}
          </button>
        )}
      </div>
      {versus && pair ? (
        <>
          <div
            data-testid="media-compare"
            className="overflow-hidden rounded-[var(--eh-radius-card)] border border-[var(--eh-border)] bg-[var(--eh-surface-raised)]"
          >
            <div className="flex flex-wrap items-center gap-2.5 px-3.5 py-2">
              <Icon name="columns" className="h-4 w-4 shrink-0 text-[var(--eh-text-muted)]" aria-hidden="true" />
              <div className="min-w-0 flex-1">
                <div data-testid="media-compare-title" className="truncate text-list font-semibold text-[var(--eh-text)]">
                  Round {versus.before.n} → Round {versus.after.n} · {pair.after.no} {pair.after.title}
                </div>
                <div className="truncate text-caption text-[var(--eh-text-faint)]">
                  Pair {Math.min(pairAt, paired!.pairs.length - 1) + 1} of {paired!.pairs.length}
                  {mode === "wipe" ? " · drag the divider, or use ← →" : ""}
                </div>
              </div>
              <SegmentedControl<CompareMode>
                size="sm"
                aria-label="Compare view"
                value={mode}
                onChange={setMode}
                options={[
                  { value: "wipe", label: "Wipe" },
                  { value: "side", label: "Side by side" },
                ]}
              />
              <Button
                size="sm"
                variant={zoom ? "secondary" : "ghost"}
                aria-pressed={zoom}
                data-testid="media-focus-change"
                iconLeft={<Icon name="zoom-in" className="h-3.5 w-3.5" aria-hidden="true" />}
                onClick={() => setZoom(!zoom)}
              >
                Focus change
              </Button>
            </div>
            {mode === "wipe" ? (
              <WipeCompare
                key={`${pair.before.art.id}-${pair.after.art.id}`}
                pair={pair}
                before={versus.before}
                after={versus.after}
                zoom={zoom}
              />
            ) : (
              <SideBySide pair={pair} before={versus.before} after={versus.after} zoom={zoom} />
            )}
          </div>
          <div data-testid="media-pairstrip" role="group" aria-label="Compare pairs" className="flex gap-2 overflow-x-auto pb-1">
            {paired!.pairs.map((p, i) => (
              <PairThumb key={p.slot} pair={p} active={i === Math.min(pairAt, paired!.pairs.length - 1)} onSelect={() => setPairAt(i)} />
            ))}
            {paired!.added.map((f) => (
              <NewThumb key={f.art.id} frame={f} round={versus.after} />
            ))}
          </div>
        </>
      ) : (
        <>
          {!shown.latest && (
            <div
              data-testid="media-superseded"
              role="status"
              className="flex items-center gap-2 rounded-[10px] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] px-3 py-1.5 text-caption text-[var(--eh-text-muted)]"
            >
              <span className="min-w-0 flex-1 truncate">
                Viewing superseded Round {shown.n}. Round {latest.n} replaced it.
              </span>
              <Button size="sm" variant="secondary" data-testid="media-back-to-latest" onClick={() => pick(null)}>
                Back to latest
              </Button>
            </div>
          )}
          <div
            data-testid="media-grid"
            role="group"
            aria-label={`Round ${shown.n} frames`}
            className="grid grid-cols-2 gap-x-3.5 gap-y-3 border-b border-[var(--eh-border-subtle)] pb-6"
          >
            {frames.map((f, i) => (
              <GridTile
                key={f.art.id}
                frame={f}
                first={i === 0}
                isNew={prevRound && !prevRound.frames[f.slot] ? `New in Round ${shown.n}` : null}
                onOpen={() => {
                  setIndex(i);
                  setExpanded(true);
                }}
              />
            ))}
          </div>
        </>
      )}
      {expanded && (
        <Lightbox
          items={frames.map((f) => ({ ...f.art, caption: `${f.no} ${f.title}` }))}
          round={shown.n}
          index={at}
          onIndex={setIndex}
          onOpen={onOpen}
          onClose={() => setExpanded(false)}
        />
      )}
    </section>
  );
}

/** "today 08:40", "yesterday", else "Dec 15": when a round was published. */
function roundDay(iso: string): string {
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return formatRelativeTime(iso);
  const days = Math.round((new Date().setHours(0, 0, 0, 0) - new Date(iso).setHours(0, 0, 0, 0)) / 86_400_000);
  if (days === 0) return `today ${d.toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" })}`;
  if (days === 1) return "yesterday";
  return d.toLocaleDateString("en-US", { month: "short", day: "numeric" });
}
