import { computeSliceLayout } from "@opensecond/client-sync/chatMotions";
import { useEffect, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import type { ChatFile } from "@/api/types.ts";
import { Icon, cn } from "@/design-system/index.ts";

export interface PhotoSlicesStripProps {
  images: readonly ChatFile[];
  uploading?: boolean;
  maxVisible?: number;
  renderImage: (file: ChatFile, opts: { className: string; uploading?: boolean }) => ReactNode;
}

const NAV = "absolute grid h-10 w-10 place-items-center rounded-full border border-white/25 bg-black text-white hover:border-white/50";
const CTRL =
  "inline-flex h-8 shrink-0 items-center gap-1 rounded-[8px] border border-white/20 px-2.5 text-caption text-white hover:border-white/40";

/** Expandable multi-photo Slices strip (#22) with keyboard-navigable lightbox. */
export function PhotoSlicesStrip({ images, uploading = false, maxVisible = 6, renderImage }: PhotoSlicesStripProps) {
  const [active, setActive] = useState<number | null>(null);
  const [openIdx, setOpenIdx] = useState<number | null>(null);
  const total = images.length;
  const layout = computeSliceLayout(total, active, maxVisible);
  const visible = images.slice(0, layout.visibleCount);
  const current = openIdx !== null ? (images[openIdx] ?? null) : null;
  const step = (d: number) => total > 1 && setOpenIdx((i) => (i === null ? null : (i + d + total) % total));

  useEffect(() => {
    if (openIdx === null) return undefined;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        setOpenIdx(null);
      } else if (total > 1 && (e.key === "ArrowLeft" || e.key === "ArrowRight")) {
        e.preventDefault();
        setOpenIdx((i) => (i === null ? null : (i + (e.key === "ArrowRight" ? 1 : -1) + total) % total));
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [total, openIdx]);

  return (
    <>
      <div
        data-testid="photo-slices-strip"
        role="group"
        aria-label={`${total} photos`}
        onMouseLeave={() => setActive(null)}
        className="flex h-[180px] w-full max-w-[420px] gap-1.5 overflow-hidden rounded-[12px]"
      >
        {visible.map((file, idx) => {
          const overflow = idx === layout.visibleCount - 1 && layout.overflowCount > 0;
          const isActive = active === idx;
          return (
            <button
              key={`s-${file.url}-${idx}`}
              type="button"
              data-testid={`photo-slice-${idx}`}
              data-active={isActive ? "true" : "false"}
              aria-label={overflow ? `View ${file.name} and ${layout.overflowCount} more` : `View ${file.name}`}
              style={{ flexGrow: layout.weights[idx] ?? 1, flexBasis: 0 }}
              onMouseEnter={() => setActive(idx)}
              onFocus={() => setActive(idx)}
              onClick={() => (active !== idx && visible.length > 1 ? setActive(idx) : setOpenIdx(idx))}
              className={cn(
                "relative h-full min-w-0 overflow-hidden rounded-[10px] border bg-black/5 transition-[flex-grow] duration-200",
                isActive ? "border-[var(--eh-border)]" : "border-[var(--eh-border-subtle)]",
              )}
            >
              {renderImage(file, { className: "h-full w-full object-cover", uploading })}
              {overflow && (
                <span
                  data-testid="photo-slices-overflow"
                  className="pointer-events-none absolute inset-0 flex items-center justify-center bg-[var(--eh-overlay)] text-section-title font-semibold text-white"
                >
                  +{layout.overflowCount}
                </span>
              )}
            </button>
          );
        })}
      </div>

      {current &&
        openIdx !== null &&
        typeof document !== "undefined" &&
        createPortal(
          <div
            role="dialog"
            aria-modal="true"
            aria-label={`Photo preview: ${current.name}`}
            data-testid="photo-slices-lightbox"
            className="eh-no-drag fixed inset-0 z-50 flex flex-col bg-black text-white"
          >
            <div className="flex shrink-0 items-center gap-2 px-6 py-3">
              <span className="min-w-0 truncate text-caption font-semibold">{current.name}</span>
              <span data-testid="photo-slices-counter" className="text-caption text-white/70 tabular-nums">
                {openIdx + 1} / {total}
              </span>
              <span className="flex-1" />
              <button type="button" aria-label="Close photo viewer" onClick={() => setOpenIdx(null)} className={CTRL}>
                <Icon name="x" className="h-3.5 w-3.5" aria-hidden="true" />
                Close
              </button>
            </div>
            <div
              data-testid="photo-slices-stage"
              onClick={(e) => e.target === e.currentTarget && setOpenIdx(null)}
              className="relative flex min-h-0 flex-1 items-center justify-center px-20 py-4 select-none"
            >
              {renderImage(current, { className: "max-h-full max-w-full rounded-[8px] object-contain", uploading: false })}
              {total > 1 && (
                <>
                  <button type="button" aria-label="Previous photo" onClick={() => step(-1)} className={cn(NAV, "left-6")}>
                    <Icon name="chevron-left" className="h-4 w-4" aria-hidden="true" />
                  </button>
                  <button type="button" aria-label="Next photo" onClick={() => step(1)} className={cn(NAV, "right-6")}>
                    <Icon name="chevron-right" className="h-4 w-4" aria-hidden="true" />
                  </button>
                </>
              )}
            </div>
          </div>,
          document.body,
        )}
    </>
  );
}
