import { useEffect, useState, type WheelEvent } from "react";
import { createPortal } from "react-dom";
import { Icon, cn } from "@/design-system/index.ts";
import { clampZoom } from "@/features/fileViewer/fileViewerUtils.ts";

export interface PreviewableComposerImage {
  id: string;
  name: string;
  src: string;
  uploading?: boolean;
  error?: string;
}

export interface ComposerImageLightboxProps {
  images: readonly PreviewableComposerImage[];
  activeId: string | null;
  onSelect: (id: string) => void;
  onClose: () => void;
  onRemove: (id: string) => void;
}

const DOUBLE_CLICK_ZOOM = 2.5;

/**
 * Full-screen preview lightbox for draft composer image attachments.
 * Intentionally never revokes `src` so closing the preview keeps the composer thumbnail intact.
 */
export function ComposerImageLightbox({ images, activeId, onSelect, onClose, onRemove }: ComposerImageLightboxProps) {
  const index = activeId ? images.findIndex((img) => img.id === activeId) : -1;
  const current = index >= 0 ? images[index]! : null;
  const count = images.length;

  const [zoom, setZoom] = useState(1);
  const [pan, setPan] = useState<{ x: number; y: number }>({ x: 0, y: 0 });
  const [draggingPan, setDraggingPan] = useState<{ startX: number; startY: number; origX: number; origY: number } | null>(null);

  const currentId = current?.id ?? null;

  useEffect(() => {
    setZoom(1);
    setPan({ x: 0, y: 0 });
    setDraggingPan(null);
  }, [currentId]);

  useEffect(() => {
    if (!current || index < 0) return undefined;
    const step = (delta: number) => {
      if (count <= 1) return;
      const next = images[(index + delta + count) % count];
      if (next) onSelect(next.id);
    };
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        onClose();
      } else if (e.key === "ArrowLeft" && count > 1) {
        e.preventDefault();
        step(-1);
      } else if (e.key === "ArrowRight" && count > 1) {
        e.preventDefault();
        step(1);
      } else if (e.key === "+" || e.key === "=") {
        e.preventDefault();
        setZoom((z) => clampZoom(z * 1.25));
      } else if (e.key === "-") {
        e.preventDefault();
        setZoom((z) => {
          const next = clampZoom(z * 0.8);
          if (next <= 1) setPan({ x: 0, y: 0 });
          return next;
        });
      } else if (e.key === "0") {
        e.preventDefault();
        setZoom(1);
        setPan({ x: 0, y: 0 });
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [count, current, images, index, onClose, onSelect]);

  if (!current || typeof document === "undefined") return null;

  const step = (delta: number) => {
    if (count <= 1) return;
    const next = images[(index + delta + count) % count];
    if (next) onSelect(next.id);
  };

  const resetView = () => {
    setZoom(1);
    setPan({ x: 0, y: 0 });
  };

  const handleWheel = (e: WheelEvent<HTMLDivElement>) => {
    if (e.deltaY === 0) return;
    e.preventDefault();
    const factor = e.deltaY < 0 ? 1.15 : 0.87;
    setZoom((z) => {
      const next = clampZoom(z * factor);
      if (next <= 1) setPan({ x: 0, y: 0 });
      return next;
    });
  };

  const pill =
    "inline-flex h-8 shrink-0 items-center gap-1.5 rounded-[8px] border border-white/20 px-2.5 text-caption font-medium text-white transition-colors hover:border-white/40";
  const iconPill =
    "inline-flex h-8 w-8 shrink-0 items-center justify-center rounded-[8px] border border-white/20 text-white transition-colors hover:border-white/40";

  return createPortal(
    <div
      role="dialog"
      aria-modal="true"
      aria-label={`Image preview: ${current.name}`}
      data-testid="composer-image-lightbox"
      className="eh-no-drag fixed inset-0 z-50 flex flex-col bg-black text-white"
    >
      <div className="flex shrink-0 items-center gap-2 px-6 py-3.5">
        <span className="min-w-0 truncate text-caption font-semibold">{current.name}</span>
        {count > 1 && (
          <span data-testid="composer-lightbox-counter" className="shrink-0 text-caption text-white/60 tabular-nums">
            {index + 1} of {count}
          </span>
        )}
        {current.uploading && (
          <span className="shrink-0 rounded-full border border-white/20 px-2 py-0.5 text-micro text-white/70">Uploading…</span>
        )}
        {!current.uploading && current.error && (
          <span className="max-w-[240px] shrink-0 truncate rounded-full border border-[var(--eh-danger)] bg-[var(--eh-danger-soft)] px-2 py-0.5 text-micro font-medium text-[var(--eh-danger-text)]">
            {current.error}
          </span>
        )}
        <span className="flex-1" />

        <div className="flex shrink-0 items-center gap-1">
          <button
            type="button"
            aria-label="Zoom out"
            className={iconPill}
            onClick={() =>
              setZoom((z) => {
                const next = clampZoom(z * 0.8);
                if (next <= 1) setPan({ x: 0, y: 0 });
                return next;
              })
            }
          >
            <Icon name="zoom-out" className="h-3.5 w-3.5" aria-hidden="true" />
          </button>
          <button type="button" aria-label="Reset zoom" className={cn(pill, "tabular-nums")} onClick={resetView}>
            {Math.round(zoom * 100)}%
          </button>
          <button type="button" aria-label="Zoom in" className={iconPill} onClick={() => setZoom((z) => clampZoom(z * 1.25))}>
            <Icon name="zoom-in" className="h-3.5 w-3.5" aria-hidden="true" />
          </button>
        </div>

        <button
          type="button"
          data-testid="composer-lightbox-remove"
          aria-label={`Remove attachment ${current.name}`}
          onClick={() => onRemove(current.id)}
          className="inline-flex h-8 shrink-0 items-center gap-1.5 rounded-[8px] border border-[var(--eh-danger)] bg-[var(--eh-danger-soft)] px-3 text-caption font-medium text-[var(--eh-danger-text)] transition-opacity hover:opacity-90"
        >
          <Icon name="trash" className="h-3.5 w-3.5" aria-hidden="true" />
          Remove attachment
        </button>

        <button type="button" data-testid="composer-lightbox-close" aria-label="Close" className={pill} onClick={onClose}>
          Close
          <kbd className="rounded-[4px] border border-white/25 px-1 font-sans text-micro text-white/70">esc</kbd>
        </button>
      </div>

      <div
        data-testid="composer-lightbox-stage"
        onClick={(e) => {
          if (e.target === e.currentTarget && !draggingPan) onClose();
        }}
        onDoubleClick={() => {
          setZoom((z) => (z > 1.2 ? 1 : DOUBLE_CLICK_ZOOM));
          setPan({ x: 0, y: 0 });
        }}
        onWheel={handleWheel}
        onPointerDown={(e) => {
          if (zoom <= 1 || e.target === e.currentTarget) return;
          setDraggingPan({ startX: e.clientX, startY: e.clientY, origX: pan.x, origY: pan.y });
        }}
        onPointerMove={(e) => {
          if (!draggingPan) return;
          setPan({ x: draggingPan.origX + (e.clientX - draggingPan.startX), y: draggingPan.origY + (e.clientY - draggingPan.startY) });
        }}
        onPointerUp={() => setDraggingPan(null)}
        onPointerCancel={() => setDraggingPan(null)}
        className={cn(
          "relative flex min-h-0 flex-1 items-center justify-center overflow-hidden px-20 py-4 select-none",
          zoom > 1 ? "cursor-grab active:cursor-grabbing" : "cursor-zoom-in",
        )}
      >
        <img
          src={current.src}
          alt={current.name}
          draggable={false}
          style={{
            transform: `translate(${pan.x}px, ${pan.y}px) scale(${zoom})`,
            transition: draggingPan ? "none" : "transform 150ms ease-out",
          }}
          className="max-h-full max-w-full rounded-[8px] object-contain"
        />
        {count > 1 && (
          <>
            <button
              type="button"
              aria-label="Previous"
              onClick={() => step(-1)}
              className="absolute left-6 grid h-10 w-10 place-items-center rounded-full border border-white/25 bg-black text-white transition-colors hover:border-white/50"
            >
              <Icon name="chevron-left" className="h-4 w-4" aria-hidden="true" />
            </button>
            <button
              type="button"
              aria-label="Next"
              onClick={() => step(1)}
              className="absolute right-6 grid h-10 w-10 place-items-center rounded-full border border-white/25 bg-black text-white transition-colors hover:border-white/50"
            >
              <Icon name="chevron-right" className="h-4 w-4" aria-hidden="true" />
            </button>
          </>
        )}
      </div>

      {count > 1 && (
        <div
          role="group"
          aria-label="Attached images"
          className="relative z-10 flex shrink-0 justify-center gap-2 overflow-x-auto px-6 pb-5"
        >
          {images.map((img) => {
            const active = img.id === current.id;
            return (
              <button
                key={img.id}
                type="button"
                aria-pressed={active}
                aria-label={`Show ${img.name}`}
                onClick={() => onSelect(img.id)}
                className={cn(
                  "h-12 w-12 shrink-0 overflow-hidden rounded-[8px] border-2",
                  active ? "border-white" : "border-white/15 hover:border-white/35",
                )}
              >
                <img src={img.src} alt="" draggable={false} className="h-full w-full object-cover" />
              </button>
            );
          })}
        </div>
      )}
    </div>,
    document.body,
  );
}
