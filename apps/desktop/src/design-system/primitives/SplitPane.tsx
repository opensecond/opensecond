import { useCallback, useEffect, useRef, useState, type KeyboardEvent, type PointerEvent, type ReactNode } from "react";
import { cn } from "../utils/cn.ts";
import { clampFixedPaneWidth } from "./splitPaneMath.ts";

export interface SplitPaneProps {
  /** Which side holds the resizable pane (`left` for sidebar, `right` for report/detail panel). */
  side?: "left" | "right";
  widthPx: number;
  onWidthChange: (widthPx: number) => void;
  onResizeEnd?: (widthPx: number) => void;
  minPx?: number;
  maxPx?: number;
  defaultPx?: number;
  minOtherPx?: number;
  collapsed?: boolean;
  paneLabel?: string;
  pane: ReactNode;
  children: ReactNode;
  className?: string;
  paneClassName?: string;
  contentClassName?: string;
}

/** Resizable two-pane layout: a 1px hairline divider with a 12px hit area, pointer dragging, double-click reset, and keyboard sizing. */
export function SplitPane({
  side = "left",
  widthPx,
  onWidthChange,
  onResizeEnd,
  minPx = 190,
  maxPx = 420,
  defaultPx = 260,
  minOtherPx = 360,
  collapsed = false,
  paneLabel = "Resize panel",
  pane,
  children,
  className,
  paneClassName,
  contentClassName,
}: SplitPaneProps) {
  const containerRef = useRef<HTMLDivElement | null>(null);
  const [containerWidth, setContainerWidth] = useState<number>(1280);
  const [dragging, setDragging] = useState(false);
  const dragLatestRef = useRef(widthPx);

  useEffect(() => {
    const node = containerRef.current;
    if (!node || typeof ResizeObserver === "undefined") return undefined;
    const measure = () => {
      if (node.clientWidth > 0) setContainerWidth(node.clientWidth);
    };
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(node);
    return () => observer.disconnect();
  }, []);

  const clampWidth = useCallback(
    (raw: number) => clampFixedPaneWidth(raw, containerWidth, { minPx, maxPx, defaultPx, minOtherPx }),
    [containerWidth, minPx, maxPx, defaultPx, minOtherPx],
  );

  const clampedWidth = clampWidth(widthPx);
  dragLatestRef.current = clampedWidth;

  const computeFromPointer = (clientX: number): number => {
    const rect = containerRef.current?.getBoundingClientRect();
    if (!rect || rect.width <= 0) return clampedWidth;
    const raw = side === "left" ? clientX - rect.left : rect.right - clientX;
    return clampFixedPaneWidth(raw, rect.width, { minPx, maxPx, defaultPx, minOtherPx });
  };

  const handlePointerDown = (e: PointerEvent<HTMLDivElement>) => {
    if (e.button !== 0) return;
    e.preventDefault();
    e.currentTarget.setPointerCapture(e.pointerId);
    setDragging(true);
    const next = computeFromPointer(e.clientX);
    dragLatestRef.current = next;
    onWidthChange(next);
  };

  const handlePointerMove = (e: PointerEvent<HTMLDivElement>) => {
    if (!dragging) return;
    const next = computeFromPointer(e.clientX);
    dragLatestRef.current = next;
    onWidthChange(next);
  };

  const handlePointerUp = (e: PointerEvent<HTMLDivElement>) => {
    if (!dragging) return;
    if (e.currentTarget.hasPointerCapture?.(e.pointerId)) {
      e.currentTarget.releasePointerCapture(e.pointerId);
    }
    setDragging(false);
    onResizeEnd?.(dragLatestRef.current);
  };

  const handleKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    const step = e.shiftKey ? 48 : 16;
    const growKey = side === "left" ? "ArrowRight" : "ArrowLeft";
    const shrinkKey = side === "left" ? "ArrowLeft" : "ArrowRight";

    let next: number | null = null;
    if (e.key === growKey) next = clampWidth(clampedWidth + step);
    else if (e.key === shrinkKey) next = clampWidth(clampedWidth - step);
    else if (e.key === "Home") next = clampWidth(minPx);
    else if (e.key === "End") next = clampWidth(maxPx);

    if (next === null) return;
    e.preventDefault();
    onWidthChange(next);
    onResizeEnd?.(next);
  };

  const sash = (
    <div
      role="separator"
      tabIndex={0}
      aria-label={paneLabel}
      aria-orientation="vertical"
      aria-valuemin={minPx}
      aria-valuemax={maxPx}
      aria-valuenow={clampedWidth}
      onPointerDown={handlePointerDown}
      onPointerMove={handlePointerMove}
      onPointerUp={handlePointerUp}
      onPointerCancel={handlePointerUp}
      onDoubleClick={() => {
        const next = clampWidth(defaultPx);
        onWidthChange(next);
        onResizeEnd?.(next);
      }}
      onKeyDown={handleKeyDown}
      className={cn(
        "group relative z-20 -mx-[6px] flex w-[12px] shrink-0 cursor-col-resize select-none items-center justify-center",
        "focus-visible:outline-none",
      )}
    >
      <div
        className={cn(
          "h-full w-px transition-colors duration-150",
          dragging
            ? "bg-[var(--eh-border-heavy)]"
            : "bg-[var(--eh-border)] group-hover:bg-[var(--eh-border-heavy)] group-focus-visible:bg-[var(--eh-border-heavy)]",
        )}
      />
    </div>
  );

  const paneElement = !collapsed && (
    <aside style={{ width: `${clampedWidth}px` }} className={cn("flex h-full shrink-0 flex-col overflow-hidden", paneClassName)}>
      {pane}
    </aside>
  );

  const mainElement = (
    <div className={cn("flex min-w-0 flex-1 flex-col overflow-hidden", dragging && "select-none", contentClassName)}>{children}</div>
  );

  return (
    <div ref={containerRef} className={cn("flex h-full w-full min-w-0 overflow-hidden", className)}>
      {side === "left" ? (
        <>
          {paneElement}
          {!collapsed && sash}
          {mainElement}
        </>
      ) : (
        <>
          {mainElement}
          {!collapsed && sash}
          {paneElement}
        </>
      )}
    </div>
  );
}
